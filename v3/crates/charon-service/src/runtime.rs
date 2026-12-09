//! Puts the real service together: the store, the gate, Xray, the pipe, the
//! clock, the verifier and the driver thread. Ported from `NewRuntime` and `Run`
//! in `v2/platform/windows/service/service_windows.go`.
//!
//! [`start`] gives a [`Running`] service, [`Running::stop`] ends it. Console mode,
//! the service control manager and the tests all use these two.

use crate::clock::TimerClock;
use crate::hub::{
    Control, Parts, PipeNotifier, Platform, SessionVerifier, now_ms, spawn_loop, spawn_tickers,
};
use crate::pipe::win::{self as pipewin, Stopper};
use crate::pipe::{Options as PipeOptions, Rings, Server};
use crate::stats::Reader;
use crate::store::Store;
use crate::supervisor::{self, Supervisor};
use crate::wfp::{Engine, WfpGate, luid_by_name};
use crate::{icmp, watch};
use charon_core::driver::{Deps, Driver, Store as _, TunnelRunner};
use charon_core::logbuf::Ring;
use charon_core::machine::{Event, Kind};
use charon_core::proto::{LogLevel, LogSource, Server as ProtoServer};
use charon_core::verify;
use charon_core::xrayconfig::DEFAULT_TUN_NAME;
use jiff::tz::TimeZone;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub const SERVICE_NAME: &str = "charon-service";
/// The Xray the installer ships, until the binary itself says otherwise.
pub const PINNED_XRAY_VERSION: &str = "26.10.31";

/// The beat of the tickers: statistics every beat, the network every two, the
/// latency of the active server every five.
const TICK: Duration = Duration::from_secs(1);
/// The TCP connect the latency number comes from gives up after this.
const LATENCY_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Default)]
pub struct Options {
    /// Defaults to `%ProgramData%\Charon`.
    pub data_dir: Option<PathBuf>,
    /// Defaults to `%ProgramFiles%\Charon`. The folder of `xray.exe`.
    pub program_dir: Option<PathBuf>,
    /// Defaults to `\\.\pipe\charon`.
    pub pipe_name: Option<String>,
    /// The user allowed to use the pipe. Else `owner.sid` in the data folder,
    /// else (a console run that is not LocalSystem) the user running the process.
    pub installing_user_sid: Option<String>,
    /// 0: a free port for each session (what a real run uses). A value pins it.
    pub socks_port: u16,
    pub egress_url: Option<String>,
}

fn env_dir(var: &str, fallback: &str, leaf: &str) -> PathBuf {
    let base = std::env::var(var).unwrap_or_else(|_| fallback.to_owned());
    PathBuf::from(base).join(leaf)
}

/// The user allowed to use the pipe.
fn owner_sid(opts: &Options, data_dir: &std::path::Path) -> String {
    if let Some(sid) = opts
        .installing_user_sid
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        return sid.to_owned();
    }
    if let Ok(raw) = std::fs::read_to_string(data_dir.join("owner.sid")) {
        return raw.trim().to_owned();
    }
    match pipewin::current_user_sid() {
        Ok(sid) if sid != "S-1-5-18" => sid,
        _ => String::new(),
    }
}

/// A started service. Dropping it does not stop it: call [`Running::stop`].
pub struct Running {
    control: Control,
    server: Server,
    stopper: Stopper,
    serve: Option<JoinHandle<()>>,
    driver: Option<JoinHandle<()>>,
    supervisor: Supervisor,
}

impl Running {
    pub fn control(&self) -> &Control {
        &self.control
    }

    /// Ends the driver, disconnects the clients, and stops Xray. The kill switch
    /// filters stay as they are: they are persistent on purpose.
    pub fn stop(mut self) {
        self.control.stop();
        if let Some(t) = self.driver.take() {
            let _ = t.join();
        }
        self.server.close();
        self.stopper.stop();
        if let Some(t) = self.serve.take() {
            let _ = t.join();
        }
        let mut sup = self.supervisor.clone();
        sup.stop();
    }
}

/// Builds and starts everything. An error here means the service cannot run (the
/// stored config cannot be read, the pipe name is taken).
pub fn start<E: Engine + 'static>(opts: Options, engine: E) -> Result<Running, String> {
    let data_dir = opts
        .data_dir
        .clone()
        .unwrap_or_else(|| env_dir("ProgramData", r"C:\ProgramData", "Charon"));
    let program_dir = opts
        .program_dir
        .clone()
        .unwrap_or_else(|| env_dir("ProgramFiles", r"C:\Program Files", "Charon"));
    let pipe_name = opts
        .pipe_name
        .clone()
        .unwrap_or_else(|| pipewin::DEFAULT_PIPE_NAME.to_owned());
    let egress_url = opts
        .egress_url
        .clone()
        .unwrap_or_else(|| verify::DEFAULT_EGRESS_URL.to_owned());

    let xray_path = program_dir.join("xray.exe");
    // A core update changes xray.exe while the service lives and across restarts,
    // so the version is what the binary says. The pinned one is the fallback.
    let xray_version =
        supervisor::xray_version(&xray_path).unwrap_or_else(|| PINNED_XRAY_VERSION.to_owned());
    let service_version = env!("CARGO_PKG_VERSION");

    let core_log = Arc::new(Ring::new(LogSource::CharonCore));
    let access_log = Arc::new(Ring::new(LogSource::XrayAccess));
    let log = |level: LogLevel, text: &str| {
        core_log.append(level as i32, text, now_ms());
    };

    // Boot: what the last session left behind decides what stays installed.
    let saved = Store::new(&data_dir)
        .load_saved()
        .map_err(|e| format!("load saved session: {e}"))?;
    let gate = WfpGate::new(engine, xray_path.to_str());
    gate.set_tun_lookup(DEFAULT_TUN_NAME, luid_by_name);
    if let Err(e) = gate.reconcile_on_boot(saved.connected) {
        // Not fatal: without administrator rights (a console run) WFP cannot be
        // opened. On a real install this line is the evidence.
        log(
            LogLevel::Error,
            &format!("gate: removing stale filters at start failed: {e}"),
        );
    }

    let (control, inbox) = Control::channel(service_version, &xray_version);
    let server = Server::new(
        Arc::new(control.clone()),
        Rings {
            core: Some(core_log.clone()),
            access: Some(access_log.clone()),
        },
        PipeOptions::default(),
    );

    let supervisor = {
        let c = control.clone();
        let mut cfg = supervisor::Config::new(&xray_path, Arc::new(move |ev| c.event(ev)));
        cfg.build_opts.socks_port = opts.socks_port;
        cfg.core_logs = Some(core_log.clone());
        cfg.access_logs = Some(access_log.clone());
        Supervisor::new(cfg)
    };

    let verifier = {
        let sup = supervisor.clone();
        let core = core_log.clone();
        SessionVerifier {
            control: control.clone(),
            socks: Arc::new(move || sup.socks_addr()),
            // After check 1 fails: does the server answer ping? The gate's permit
            // for the server address covers ICMP too, so this also works Armed.
            ping: Some(Arc::new(icmp::answers)),
            egress_url,
            log: Arc::new(move |m| {
                core.append(LogLevel::Warn as i32, m, now_ms());
            }),
        }
    };

    let platform = {
        let g = gate.clone();
        let latency = verify::Verifier::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        Platform {
            refresh_tun: Box::new(move || g.refresh_tun()),
            snapshot: Box::new(|| watch::win::snapshot(DEFAULT_TUN_NAME)),
            // The service dials the server directly: its address is routed outside
            // the tunnel, as in check 1 of the verification.
            measure_latency: Arc::new(move |s: &ProtoServer| latency.latency(s, LATENCY_TIMEOUT)),
        }
    };

    let build = {
        let (control, gate, supervisor, core_log, server) = (
            control.clone(),
            gate.clone(),
            supervisor.clone(),
            core_log.clone(),
            server.clone(),
        );
        let data_dir = data_dir.clone();
        move || {
            let timers = control.clone();
            Driver::new(
                Deps {
                    gate: Box::new(gate),
                    tunnel: Box::new(supervisor),
                    verifier: Box::new(verifier),
                    stats: Box::new(Reader::adapter(DEFAULT_TUN_NAME)),
                    store: Box::new(Store::new(data_dir)),
                    clock: Box::new(TimerClock::new(move |t| timers.timer(t))),
                    notifier: Box::new(PipeNotifier { server, core_log }),
                },
                TimeZone::system(),
                // Windows has no application rules: that path was dropped for good.
                false,
            )
        }
    };
    let driver = spawn_loop(
        Parts {
            control: control.clone(),
            inbox,
            core_log: core_log.clone(),
            access_log,
            platform,
        },
        build,
    )?;

    // Listen only when everything above worked.
    let sid = owner_sid(&opts, &data_dir);
    let listener = pipewin::Listener::bind(&pipe_name, &sid).map_err(|e| {
        control.stop();
        format!("listen on {pipe_name}: {e}")
    })?;
    let stopper = listener.stopper();
    let serve = {
        let (server, core) = (server.clone(), core_log.clone());
        thread::Builder::new()
            .name("charon-pipe".into())
            .spawn(move || {
                let refused = |why: &str| {
                    core.append(LogLevel::Warn as i32, why, now_ms());
                };
                if let Err(e) = pipewin::serve(listener, &server, &sid, refused) {
                    core.append(
                        LogLevel::Error as i32,
                        &format!("pipe stopped: {e}"),
                        now_ms(),
                    );
                }
            })
            .map_err(|e| format!("spawn the pipe thread: {e}"))?
    };

    log(
        LogLevel::Info,
        &format!("charon-service listening on {pipe_name}"),
    );
    control.event(Event::new(Kind::ServiceStarted));
    spawn_tickers(control.clone(), TICK);

    Ok(Running {
        control,
        server,
        stopper,
        serve: Some(serve),
        driver: Some(driver),
        supervisor,
    })
}

#[cfg(test)]
mod tests;
