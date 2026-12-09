//! Runs the official Xray as a child process. The config is built in memory and
//! goes in over stdin, so a file with the keys in it never exists on disk.
//! Ported from `v2/platform/windows/supervisor`.
//!
//! What happens to Xray comes back as events through `on_event`, also when
//! starting fails at once. `on_event` is called from this module's threads, and
//! from the caller of [`Supervisor::stop`] when nothing was running; it must
//! only hand the event over (the service puts it on the driver's queue).

use crate::xraylog::{classify_failure, classify_line, parse_xray_version};
use charon_core::driver::TunnelRunner;
use charon_core::logbuf::Ring;
use charon_core::machine::{Event, Kind};
use charon_core::proto::{Config as CharonConfig, FailureReason, LogLevel, Server};
use charon_core::xrayconfig;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::TerminateProcess;

/// What `socks_addr` reports before any session started.
pub const DEFAULT_SOCKS_PORT: u16 = 10808;
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Only this much of Xray's output is kept to find out why it died.
const COLLECT_LIMIT: usize = 8192;

pub type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Config {
    pub xray_path: PathBuf,
    /// Empty means `run -c stdin:`.
    pub args: Vec<String>,
    pub build_opts: xrayconfig::Options,
    /// How long Xray must stay alive before it counts as started.
    pub startup_grace: Duration,
    pub core_logs: Option<Arc<Ring>>,
    pub access_logs: Option<Arc<Ring>>,
    pub now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub on_event: OnEvent,
}

impl Config {
    pub fn new(xray_path: impl Into<PathBuf>, on_event: OnEvent) -> Self {
        Self {
            xray_path: xray_path.into(),
            args: vec![],
            build_opts: xrayconfig::Options::default(),
            startup_grace: Duration::from_millis(150),
            core_logs: None,
            access_logs: None,
            now_ms: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64)
            }),
            on_event,
        }
    }
}

struct Inner {
    /// Which start the running process belongs to. A process of an older start
    /// that ends late says nothing.
    generation: u64,
    stopped: bool,
    /// The handle of the running process. It is only valid while this is `Some`:
    /// the thread that owns the process clears it before it lets the process go.
    running: Option<usize>,
    done: Option<Receiver<()>>,
}

#[derive(Clone)]
pub struct Supervisor {
    cfg: Arc<Config>,
    inner: Arc<Mutex<Inner>>,
    socks_port: Arc<AtomicU16>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A free loopback port. A fixed one collided with other proxy apps: when one
/// held it, Xray could not bind and the connect failed. The port is free when
/// picked; there is a short gap before Xray binds it.
fn pick_socks_port() -> u16 {
    TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
        .and_then(|l| l.local_addr())
        .map_or(DEFAULT_SOCKS_PORT, |a| a.port())
}

impl Supervisor {
    pub fn new(mut cfg: Config) -> Self {
        if cfg.args.is_empty() {
            cfg.args = ["run", "-c", "stdin:"].map(String::from).to_vec();
        }
        if cfg.startup_grace.is_zero() {
            cfg.startup_grace = Duration::from_millis(150);
        }
        Self {
            cfg: Arc::new(cfg),
            inner: Arc::new(Mutex::new(Inner {
                generation: 0,
                stopped: false,
                running: None,
                done: None,
            })),
            socks_port: Arc::new(AtomicU16::new(0)),
        }
    }

    /// Where the verification dials the SOCKS inbound of the current session.
    pub fn socks_addr(&self) -> SocketAddr {
        let port = match self.socks_port.load(Ordering::Relaxed) {
            0 => DEFAULT_SOCKS_PORT,
            p => p,
        };
        SocketAddr::from((Ipv4Addr::LOCALHOST, port))
    }

    fn emit(&self, kind: Kind, reason: FailureReason) {
        let mut ev = Event::new(kind);
        ev.reason = reason;
        (self.cfg.on_event)(ev);
    }

    fn log(&self, level: LogLevel, text: &str) {
        if let Some(r) = &self.cfg.core_logs {
            r.append(level as i32, text, (self.cfg.now_ms)());
        }
    }

    fn spawn(&self, raw_config: String) -> io::Result<Child> {
        let mut cmd = Command::new(&self.cfg.xray_path);
        cmd.args(&self.cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        if let Some(dir) = self
            .cfg
            .xray_path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
        {
            cmd.current_dir(dir);
        }
        let mut child = cmd.spawn()?;
        // Written on its own thread: if Xray never reads, nothing here waits.
        if let Some(mut stdin) = child.stdin.take() {
            thread::spawn(move || {
                let _ = stdin.write_all(raw_config.as_bytes());
            });
        }
        Ok(child)
    }

    fn start_session(&self, server: &Server, cfg: &CharonConfig) {
        // A port in the options is an override (tests); otherwise every start
        // gets its own free one.
        let mut opts = self.cfg.build_opts.clone();
        if opts.socks_port == 0 {
            opts.socks_port = pick_socks_port();
        }
        self.socks_port.store(opts.socks_port, Ordering::Relaxed);
        let raw = match xrayconfig::build(server, cfg, &opts) {
            Ok(raw) => raw,
            Err(e) => {
                self.log(LogLevel::Warn, &format!("supervisor: config rejected: {e}"));
                self.emit(Kind::XrayExited, FailureReason::FailureConfigRejected);
                return;
            }
        };

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let mut g = lock(&self.inner);
        Self::kill_locked(&mut g);
        g.generation += 1;
        let my_gen = g.generation;
        g.stopped = false;

        let mut child = match self.spawn(raw) {
            Ok(c) => c,
            Err(e) => {
                drop(g);
                self.log(
                    LogLevel::Warn,
                    &format!("supervisor: cannot start Xray: {e}"),
                );
                self.emit(Kind::XrayExited, FailureReason::FailureAdapterFailed);
                return;
            }
        };
        let handle = child.as_raw_handle() as usize;
        g.running = Some(handle);
        g.done = Some(done_rx);
        drop(g);

        if let Err(e) = tie_to_service(handle as HANDLE) {
            // Xray still runs, it just is not guaranteed to die with the service.
            self.log(
                LogLevel::Warn,
                &format!("supervisor: could not tie Xray to the service: {e}"),
            );
        }

        let collected = Arc::new(Mutex::new(String::new()));
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|stream| {
            let (cfg, collected) = (self.cfg.clone(), collected.clone());
            thread::spawn(move || read_lines(stream, &cfg, &collected))
        })
        .collect();

        let me = self.clone();
        thread::spawn(move || {
            let status = child.wait();
            // Let go of the handle before the process object goes away.
            let was_stopped = {
                let mut g = lock(&me.inner);
                if g.generation != my_gen {
                    drop(g);
                    drop(done_tx);
                    return;
                }
                g.running = None;
                g.stopped
            };
            for r in readers {
                let _ = r.join();
            }
            drop(done_tx);
            if was_stopped {
                me.emit(Kind::XrayStopped, FailureReason::FailureUnspecified);
                return;
            }
            let output = lock(&collected).clone();
            let reason = classify_failure(&output);
            me.log(
                LogLevel::Warn,
                &format!(
                    "supervisor: xray exited on its own ({}), counted as {}",
                    status.map_or_else(|e| e.to_string(), |s| s.to_string()),
                    reason.as_str_name()
                ),
            );
            me.emit(Kind::XrayExited, reason);
        });

        // Started means it stayed alive through the grace time.
        let me = self.clone();
        thread::spawn(move || {
            thread::sleep(me.cfg.startup_grace);
            let alive = {
                let g = lock(&me.inner);
                g.generation == my_gen && !g.stopped && g.running.is_some()
            };
            if alive {
                me.emit(Kind::XrayStarted, FailureReason::FailureUnspecified);
            }
        });
    }

    /// Ends the running process, if any, and waits up to 3 seconds for it.
    fn stop_session(&self) {
        let done = {
            let mut g = lock(&self.inner);
            g.stopped = true;
            let Some(h) = g.running else {
                drop(g);
                self.emit(Kind::XrayStopped, FailureReason::FailureUnspecified);
                return;
            };
            // SAFETY: `running` is only `Some` while the process object lives.
            unsafe { TerminateProcess(h as HANDLE, 1) };
            g.done.take()
        };
        if let Some(rx) = done {
            // The sender is dropped when the process has ended.
            if let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_secs(3)) {
                self.log(
                    LogLevel::Warn,
                    "supervisor: Xray did not end within 3 seconds",
                );
            }
        }
    }

    fn kill_locked(g: &mut Inner) {
        if let Some(h) = g.running.take() {
            g.stopped = true;
            // SAFETY: `running` was `Some`, so the process object is alive; taking
            // it makes the owning thread see a newer generation and stay quiet.
            unsafe { TerminateProcess(h as HANDLE, 1) };
        }
    }
}

impl TunnelRunner for Supervisor {
    fn start(&mut self, server: &Server, cfg: &CharonConfig) {
        self.start_session(server, cfg);
    }

    fn stop(&mut self) {
        self.stop_session();
    }
}

/// Asks the binary itself (`xray version`), so the version the service reports is
/// the one that runs, also after a core update and a restart. `None` when it
/// cannot be read within 5 seconds.
pub fn xray_version(xray_path: &std::path::Path) -> Option<String> {
    let mut child = Command::new(xray_path)
        .arg("version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut text = String::new();
        let _ = out.read_to_string(&mut text);
        text
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
        }
    }
    parse_xray_version(&reader.join().ok()?)
}

fn read_lines(stream: impl Read, cfg: &Config, collected: &Mutex<String>) {
    let mut reader = BufReader::new(stream);
    let mut buf = vec![];
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end_matches(['\r', '\n']);
        {
            let mut c = lock(collected);
            if c.len() < COLLECT_LIMIT {
                c.push_str(line);
                c.push('\n');
            }
        }
        let (level, access) = classify_line(line);
        let ring = if access {
            &cfg.access_logs
        } else {
            &cfg.core_logs
        };
        if let Some(r) = ring {
            r.append(level as i32, line, (cfg.now_ms)());
        }
    }
}

/// A job object that Windows empties by ending its processes when the last
/// handle to it closes.
struct Job(HANDLE);

// SAFETY: a handle is only an identifier.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    fn kill_on_close() -> io::Result<Self> {
        // SAFETY: plain calls; every result is checked.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of_val(&info) as u32,
            ) == 0
            {
                let e = io::Error::last_os_error();
                CloseHandle(job);
                return Err(e);
            }
            Ok(Self(job))
        }
    }

    fn assign(&self, process: HANDLE) -> io::Result<()> {
        // SAFETY: both handles are valid; the result is checked.
        if unsafe { AssignProcessToJobObject(self.0, process) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Puts the Xray child into a job object that only this process holds. When the
/// service ends for any reason, a crash included, Windows closes the handle and
/// ends Xray, so it can never outlive the service and block the next start with
/// a port that is still in use.
pub(crate) fn tie_to_service(process: HANDLE) -> Result<(), String> {
    static JOB: std::sync::OnceLock<Result<Job, String>> = std::sync::OnceLock::new();
    JOB.get_or_init(|| Job::kill_on_close().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Clone::clone)?
        .assign(process)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
