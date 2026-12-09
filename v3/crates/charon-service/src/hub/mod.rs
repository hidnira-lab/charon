//! The thread that owns the driver, and everything that talks to it. Ported from
//! the wiring in `v2/platform/windows/service/service_windows.go` and the command
//! switch of `v2/platform/windows/pipe/server.go`.
//!
//! The driver has no lock and is not `Send` (its traits are not), so ONE thread
//! builds it and runs it. Everything else, the supervisor, the clock, the
//! verifier, the pipe clients, the power events, the tickers, reaches it as a
//! message through a [`Control`]. That is what serializes the effects of two
//! events: they can never interleave.

use crate::pipe::{Handler, HelloInfo, Server};
use crate::watch::{NetWatch, Observed, Snapshot};
use charon_core::diag;
use charon_core::driver::{Driver, LatencyProbe, Notifier, Verifier as DriverVerifier};
use charon_core::logbuf::Ring;
use charon_core::machine::{Event, Kind, Timer, VERIFY_TIMEOUT_MS};
use charon_core::proto::{
    Command, Config, ConfigResult, Empty, Error, ErrorCode, FailureReason, LogLevel, Notice, Phase,
    Quota, Response, Server as ProtoServer, Status, Throughput, command::Kind as Cmd, response,
};
use charon_core::verify::{self, Verified};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a client waits for the driver thread before it is told the service
/// is not answering.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

enum Msg {
    Event(Event),
    Timer(Timer),
    VerifyDone {
        ticket: u64,
        result: Result<Verified, FailureReason>,
    },
    Latency {
        probe: LatencyProbe,
        ms: u32,
    },
    Hello(SyncSender<Status>),
    Command {
        cmd: Command,
        reply: SyncSender<Response>,
    },
    StatsTick,
    LatencyTick,
    NetworkTick,
    Stop,
}

/// What the update agent offers the pipe. It runs on the thread of the client that
/// asked, not on the driver thread: a check or a core swap takes seconds, and the
/// tunnel must not wait for it.
pub trait UpdateApi: Send + Sync {
    /// The answer to an update command, `None` for any other command.
    fn handle(&self, cmd: &Cmd) -> Option<Response>;
    /// The tunnel just became idle: apply what was queued.
    fn on_tunnel_idle(&self);
}

/// The update agent once it exists (it is built after the [`Control`], from
/// closures that use it), and the phase of the tunnel as the driver last
/// announced it, for the rules of the agent.
#[derive(Clone)]
pub struct Updates {
    api: Arc<OnceLock<Arc<dyn UpdateApi>>>,
    phase: Arc<AtomicI32>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            api: Arc::default(),
            phase: Arc::new(AtomicI32::new(Phase::Idle as i32)),
        }
    }
}

impl Updates {
    pub fn set(&self, api: Arc<dyn UpdateApi>) {
        let _ = self.api.set(api);
    }

    pub fn is_idle(&self) -> bool {
        self.phase.load(Ordering::SeqCst) == Phase::Idle as i32
    }

    pub fn is_up(&self) -> bool {
        self.phase.load(Ordering::SeqCst) == Phase::Up as i32
    }

    /// Called with each status the driver announces.
    fn phase_is(&self, phase: i32) {
        let before = self.phase.swap(phase, Ordering::SeqCst);
        if before != Phase::Idle as i32
            && phase == Phase::Idle as i32
            && let Some(api) = self.api.get()
        {
            let api = api.clone();
            // A core swap tries the new core for seconds: not on the driver thread.
            let _ = thread::Builder::new()
                .name("charon-update-idle".into())
                .spawn(move || api.on_tunnel_idle());
        }
    }
}

/// The receiving end, owned by the driver thread.
pub struct Inbox(Receiver<Msg>);

/// The way in to the driver thread. Cheap to clone. It is also the [`Handler`]
/// of the pipe server: a command from a client becomes a message and waits for
/// the answer.
#[derive(Clone)]
pub struct Control {
    tx: Sender<Msg>,
    service_version: Arc<str>,
    xray_version: Arc<Mutex<String>>,
    updates: Updates,
}

impl Control {
    pub fn channel(service_version: &str, xray_version: &str) -> (Self, Inbox) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                tx,
                service_version: service_version.into(),
                xray_version: Arc::new(Mutex::new(xray_version.to_owned())),
                updates: Updates::default(),
            },
            Inbox(rx),
        )
    }

    pub fn updates(&self) -> &Updates {
        &self.updates
    }

    /// False when the driver thread is gone.
    fn send(&self, msg: Msg) -> bool {
        self.tx.send(msg).is_ok()
    }

    /// Something happened to the tunnel or the machine.
    pub fn event(&self, event: Event) {
        self.send(Msg::Event(event));
    }

    pub fn timer(&self, timer: Timer) {
        self.send(Msg::Timer(timer));
    }

    pub fn verify_done(&self, ticket: u64, result: Result<Verified, FailureReason>) {
        self.send(Msg::VerifyDone { ticket, result });
    }

    /// Ends the driver thread after the messages already queued.
    pub fn stop(&self) {
        self.send(Msg::Stop);
    }

    /// The version the next HelloAck reports (a core update changes it).
    pub fn set_xray_version(&self, v: &str) {
        *self.xray_version.lock().unwrap_or_else(|e| e.into_inner()) = v.to_owned();
    }

    fn ask<T>(&self, make: impl FnOnce(SyncSender<T>) -> Msg) -> Option<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(make(tx)) {
            return None;
        }
        rx.recv_timeout(ANSWER_WITHIN).ok()
    }
}

fn error(code: ErrorCode, key: &str) -> Error {
    Error {
        code: code as i32,
        message_key: key.to_owned(),
        ..Default::default()
    }
}

fn answer(kind: response::Kind) -> Response {
    Response { kind: Some(kind) }
}

fn ack() -> Response {
    answer(response::Kind::Ack(Empty {}))
}

fn refuse(code: ErrorCode, key: &str) -> Response {
    answer(response::Kind::Error(error(code, key)))
}

impl Handler for Control {
    fn hello(&self) -> HelloInfo {
        let status = self.ask(Msg::Hello).unwrap_or_default();
        HelloInfo {
            service_version: self.service_version.to_string(),
            xray_version: self
                .xray_version
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            config_version: status.config_version,
            status,
        }
    }

    fn command(&self, cmd: Command) -> Response {
        if let Some(kind) = &cmd.kind
            && matches!(
                kind,
                Cmd::CheckUpdate(_)
                    | Cmd::ApplyUpdate(_)
                    | Cmd::RollbackCore(_)
                    | Cmd::UpdateFileChunk(_)
            )
        {
            return match self.updates.api.get() {
                Some(api) => api.handle(kind).unwrap_or_else(ack),
                None => refuse(ErrorCode::ErrorUnsupported, "error.unsupported"),
            };
        }
        self.ask(|reply| Msg::Command { cmd, reply })
            .unwrap_or_else(|| refuse(ErrorCode::ErrorInternal, "error.service.not_answering"))
    }
}

/// Runs the connect verification on its own thread, against the SOCKS inbound of
/// the session that is being verified. The port is chosen at each start of Xray,
/// so it is read when the check runs.
pub struct SessionVerifier {
    pub control: Control,
    pub socks: Arc<dyn Fn() -> SocketAddr + Send + Sync>,
    /// Asked after check 1 failed: does the server answer ping?
    pub ping: Option<verify::Ping>,
    pub egress_url: String,
    pub log: verify::Log,
}

impl DriverVerifier for SessionVerifier {
    fn start(&mut self, ticket: u64, server: &ProtoServer, cfg: &Config) {
        let (server, cfg) = (server.clone(), cfg.clone());
        let mut v = verify::Verifier::new((self.socks)());
        v.egress_url.clone_from(&self.egress_url);
        v.ping.clone_from(&self.ping);
        v.log = Some(self.log.clone());
        let control = self.control.clone();
        thread::Builder::new()
            .name("charon-verify".into())
            .spawn(move || {
                // The machine's own timer ends the attempt at the same moment; a
                // result that comes after is dropped by its ticket.
                let deadline = Instant::now() + Duration::from_millis(VERIFY_TIMEOUT_MS as u64);
                control.verify_done(ticket, v.verify(&server, &cfg, deadline));
            })
            .expect("spawn verify thread");
    }
}

/// Sends what the driver announces to the UI clients of the pipe, and the
/// platform errors it cannot tell anyone else to the core log.
pub struct PipeNotifier {
    pub server: Server,
    pub core_log: Arc<Ring>,
    pub updates: Updates,
}

impl Notifier for PipeNotifier {
    fn status(&mut self, status: &Status) {
        self.updates.phase_is(status.phase);
        self.server.status(status);
    }
    fn notice(&mut self, notice: &Notice) {
        self.server.notice(notice);
    }
    fn quota(&mut self, quota: &Quota) {
        self.server.quota(quota);
    }
    fn throughput(&mut self, throughput: &Throughput) {
        self.server.throughput(throughput);
    }
    fn config_result(&mut self, result: &ConfigResult) {
        self.server.config_result(result);
    }
    fn log(&mut self, line: &str) {
        self.core_log.append(LogLevel::Error as i32, line, now_ms());
    }
}

/// What only the platform can do for the loop.
pub struct Platform {
    /// Lets the gate permit the TUN adapter once Xray made it.
    pub refresh_tun: Box<dyn FnMut() -> Result<(), String> + Send>,
    /// The adapters now, `None` when they cannot be read.
    pub snapshot: Box<dyn FnMut() -> Option<Snapshot> + Send>,
    /// TCP connect time to the server in ms, 0 when it failed.
    pub measure_latency: Arc<dyn Fn(&ProtoServer) -> u32 + Send + Sync>,
}

pub struct Parts {
    pub control: Control,
    pub inbox: Inbox,
    pub core_log: Arc<Ring>,
    pub access_log: Arc<Ring>,
    pub platform: Platform,
}

/// Sends the statistics, network and latency ticks: one thread, one beat. The
/// statistics every `unit`, the network every two, the latency every five.
pub fn spawn_tickers(control: Control, unit: Duration) {
    thread::Builder::new()
        .name("charon-ticks".into())
        .spawn(move || {
            let mut n: u64 = 0;
            loop {
                thread::sleep(unit);
                n += 1;
                let mut alive = control.send(Msg::StatsTick);
                if n.is_multiple_of(2) {
                    alive &= control.send(Msg::NetworkTick);
                }
                if n.is_multiple_of(5) {
                    alive &= control.send(Msg::LatencyTick);
                }
                if !alive {
                    return;
                }
            }
        })
        .expect("spawn ticker thread");
}

struct Loop {
    driver: Driver,
    inbox: Inbox,
    control: Control,
    core_log: Arc<Ring>,
    access_log: Arc<Ring>,
    platform: Platform,
    watch: NetWatch,
    /// One latency measurement at a time.
    measuring: Arc<AtomicBool>,
    last_gate_error: String,
}

/// Builds the driver ON the new thread (see the module doc), waits until it is
/// built, and runs. An error from `build` is the error here.
pub fn spawn_loop(
    parts: Parts,
    build: impl FnOnce() -> Result<Driver, String> + Send + 'static,
) -> Result<JoinHandle<()>, String> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let handle = thread::Builder::new()
        .name("charon-driver".into())
        .spawn(move || {
            let driver = match build() {
                Ok(d) => d,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            Loop {
                driver,
                inbox: parts.inbox,
                control: parts.control,
                core_log: parts.core_log,
                access_log: parts.access_log,
                platform: parts.platform,
                watch: NetWatch::default(),
                measuring: Arc::new(AtomicBool::new(false)),
                last_gate_error: String::new(),
            }
            .run();
        })
        .map_err(|e| format!("spawn the driver thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(_) => Err("the driver thread ended before it was ready".into()),
    }
}

impl Loop {
    fn run(mut self) {
        self.update_secrets();
        while let Ok(msg) = self.inbox.0.recv() {
            if !self.step(msg) {
                return;
            }
        }
    }

    /// False to end the loop.
    fn step(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Event(e) => {
                self.driver.handle(e);
            }
            Msg::Timer(t) => self.driver.timer_fired(t),
            Msg::VerifyDone { ticket, result } => self.driver.verify_finished(ticket, result),
            Msg::Latency { probe, ms } => {
                self.measuring.store(false, Ordering::SeqCst);
                self.driver.latency_measured(&probe, ms);
            }
            Msg::Hello(reply) => {
                let _ = reply.send(self.driver.status());
            }
            Msg::Command { cmd, reply } => {
                let _ = reply.send(self.command(cmd));
            }
            Msg::StatsTick => self.driver.sample_stats(),
            Msg::LatencyTick => self.measure_latency(),
            Msg::NetworkTick => self.watch_network(),
            Msg::Stop => return false,
        }
        true
    }

    fn update_secrets(&self) {
        self.core_log
            .update_config_secrets(self.driver.config(), &[]);
        self.access_log
            .update_config_secrets(self.driver.config(), &[]);
    }

    fn log(&self, level: LogLevel, text: &str) {
        self.core_log.append(level as i32, text, now_ms());
    }

    fn command(&mut self, cmd: Command) -> Response {
        match &cmd.kind {
            Some(Cmd::GetConfig(_)) => answer(response::Kind::Config(self.driver.config().clone())),
            Some(Cmd::SetConfig(next)) => match self.driver.set_config(next.clone()) {
                Ok(_) => {
                    self.update_secrets();
                    ack()
                }
                Err(e) => answer(response::Kind::Error(e)),
            },
            Some(Cmd::ExportDiagnostics(_)) => self.diagnostics(),
            // The update commands are answered by `Control` itself, on the thread of
            // the client; one that reaches the loop has no agent to ask.
            Some(
                Cmd::CheckUpdate(_)
                | Cmd::ApplyUpdate(_)
                | Cmd::RollbackCore(_)
                | Cmd::UpdateFileChunk(_),
            ) => refuse(ErrorCode::ErrorUnsupported, "error.unsupported"),
            // The pipe server takes these itself; one that gets here is a no-op.
            Some(Cmd::Subscribe(_) | Cmd::Unsubscribe(_)) => ack(),
            _ => match self.driver.command(&cmd) {
                Ok(()) => ack(),
                Err(e) => answer(response::Kind::Error(e)),
            },
        }
    }

    fn diagnostics(&self) -> Response {
        let version = self
            .control
            .xray_version
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let lines = self.core_log.lines(LogLevel::Info as i32);
        let built = diag::build(&diag::Input {
            service_version: &self.control.service_version,
            xray_version: &version,
            now_ms: now_ms(),
            status: &self.driver.status(),
            config: self.driver.config(),
            core_logs: &lines,
        });
        match built {
            Ok(raw) => answer(response::Kind::Diagnostics(raw)),
            Err(_) => refuse(ErrorCode::ErrorInternal, "error.diagnostics.failed"),
        }
    }

    fn measure_latency(&mut self) {
        if self.measuring.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(probe) = self.driver.latency_probe() else {
            self.measuring.store(false, Ordering::SeqCst);
            return;
        };
        let (control, measure) = (self.control.clone(), self.platform.measure_latency.clone());
        let spawned = thread::Builder::new()
            .name("charon-latency".into())
            .spawn(move || {
                let ms = measure(&probe.server);
                control.send(Msg::Latency { probe, ms });
            });
        if spawned.is_err() {
            self.measuring.store(false, Ordering::SeqCst);
        }
    }

    /// Only a tunnel that is Up is watched (see [`NetWatch`]).
    fn watch_network(&mut self) {
        let up = self.driver.status().phase() == Phase::Up;
        let snap = if up { (self.platform.snapshot)() } else { None };
        let seen = self.watch.observe(up, snap.as_ref());
        if !up {
            return;
        }
        if seen == Observed::TunLost {
            self.driver.handle(Event::new(Kind::TunAdapterLost));
            return;
        }
        // Xray makes the adapter after the Armed set went in. The gate must
        // permit it, or the kill switch blocks everything routed into it.
        match (self.platform.refresh_tun)() {
            Ok(()) => self.last_gate_error.clear(),
            Err(e) if e != self.last_gate_error => {
                self.log(
                    LogLevel::Error,
                    &format!("gate: permitting the TUN adapter failed: {e}"),
                );
                self.last_gate_error = e;
            }
            Err(_) => {}
        }
        if seen == Observed::NetworkChanged {
            self.driver.handle(Event::new(Kind::NetworkChanged));
        }
    }
}

#[cfg(test)]
mod tests;
