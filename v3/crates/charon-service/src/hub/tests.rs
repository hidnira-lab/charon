use super::*;
use crate::clock::TimerClock;
use crate::pipe::{Options, Rings};
use crate::stats::Reader;
use crate::store::{Cipher, Store};
use crate::wfp::{Kind as FilterKind, MemoryEngine, WfpGate};
use charon_core::driver::{Deps, TunnelRunner};
use charon_core::proto::{Gate as GateState, Protocol, Reality, Server as ProtoServer, Settings};
use jiff::tz::TimeZone;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize};

/// The files stay readable in a test, so a failure can be looked at.
struct Plain;

impl Cipher for Plain {
    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        Ok(plain.to_vec())
    }
    fn decrypt(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        Ok(sealed.to_vec())
    }
}

/// Stands in for the Xray supervisor: it reports back the way the real one does,
/// as an event, also when starting fails at once.
struct FakeTunnel {
    control: Control,
    calls: Arc<Mutex<Vec<&'static str>>>,
    starts: Arc<AtomicBool>,
}

impl TunnelRunner for FakeTunnel {
    fn start(&mut self, _: &ProtoServer, _: &Config) {
        self.calls.lock().unwrap().push("start");
        if self.starts.load(Ordering::SeqCst) {
            self.control.event(Event::new(Kind::XrayStarted));
        } else {
            self.control.event(Event {
                reason: FailureReason::FailureAdapterFailed,
                ..Event::new(Kind::XrayExited)
            });
        }
    }
    fn stop(&mut self) {
        self.calls.lock().unwrap().push("stop");
        self.control.event(Event::new(Kind::XrayStopped));
    }
}

/// Answers a verification at once, or never.
struct FakeVerifier {
    control: Control,
    answers: Arc<AtomicBool>,
    asked: Arc<AtomicU32>,
}

impl DriverVerifier for FakeVerifier {
    fn start(&mut self, ticket: u64, server: &ProtoServer, _: &Config) {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.answers.load(Ordering::SeqCst) {
            self.control.verify_done(
                ticket,
                Ok(Verified {
                    egress: server.address.parse().unwrap(),
                    latency_ms: 42,
                }),
            );
        }
    }
}

fn tun_snapshot(present: bool) -> Option<Snapshot> {
    Some(Snapshot {
        tun_present: present,
        sig: "wifi".into(),
    })
}

struct Rig {
    control: Control,
    engine: MemoryEngine,
    calls: Arc<Mutex<Vec<&'static str>>>,
    core_log: Arc<Ring>,
    starts: Arc<AtomicBool>,
    answers: Arc<AtomicBool>,
    verifications: Arc<AtomicU32>,
    snapshot: Arc<Mutex<Option<Snapshot>>>,
    refreshes: Arc<AtomicU32>,
    refresh_error: Arc<Mutex<Option<String>>>,
    latency_ms: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
    dir: PathBuf,
}

static RIGS: AtomicUsize = AtomicUsize::new(0);

impl Rig {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "charon-hub-test-{}-{}",
            std::process::id(),
            RIGS.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (control, inbox) = Control::channel("0.0.0-test", "26.0.0");
        let engine = MemoryEngine::default();
        let calls = Arc::new(Mutex::new(vec![]));
        let core_log = Arc::new(Ring::new(charon_core::proto::LogSource::CharonCore));
        let access_log = Arc::new(Ring::new(charon_core::proto::LogSource::XrayAccess));
        let starts = Arc::new(AtomicBool::new(true));
        let answers = Arc::new(AtomicBool::new(true));
        let verifications = Arc::new(AtomicU32::new(0));
        let snapshot = Arc::new(Mutex::new(tun_snapshot(true)));
        let refreshes = Arc::new(AtomicU32::new(0));
        let refresh_error: Arc<Mutex<Option<String>>> = Arc::default();
        let latency_ms = Arc::new(AtomicU32::new(0));

        let (snap, refs, rerr, lat) = (
            snapshot.clone(),
            refreshes.clone(),
            refresh_error.clone(),
            latency_ms.clone(),
        );
        let parts = Parts {
            control: control.clone(),
            inbox,
            core_log: core_log.clone(),
            access_log,
            platform: Platform {
                refresh_tun: Box::new(move || {
                    refs.fetch_add(1, Ordering::SeqCst);
                    match rerr.lock().unwrap().clone() {
                        Some(e) => Err(e),
                        None => Ok(()),
                    }
                }),
                snapshot: Box::new(move || snap.lock().unwrap().clone()),
                measure_latency: Arc::new(move |_| lat.load(Ordering::SeqCst)),
            },
        };

        let build = {
            let (control, engine, calls, core_log) = (
                control.clone(),
                engine.clone(),
                calls.clone(),
                core_log.clone(),
            );
            let (starts, answers, dir) = (starts.clone(), answers.clone(), dir.clone());
            let asked = verifications.clone();
            move || {
                let gate = WfpGate::new(engine, None);
                // Names resolve to themselves when they are addresses: no resolver.
                gate.set_lookup_ip(|h| h.parse().into_iter().collect());
                let server = Server::new(
                    Arc::new(control.clone()),
                    Rings::default(),
                    Options::default(),
                );
                let timers = control.clone();
                Driver::new(
                    Deps {
                        gate: Box::new(gate),
                        tunnel: Box::new(FakeTunnel {
                            control: control.clone(),
                            calls,
                            starts,
                        }),
                        verifier: Box::new(FakeVerifier {
                            control: control.clone(),
                            answers,
                            asked,
                        }),
                        stats: Box::new(Reader::new(|| Ok((0, 0)))),
                        store: Box::new(Store::with_cipher(dir, Box::new(Plain))),
                        clock: Box::new(TimerClock::new(move |t| timers.timer(t))),
                        notifier: Box::new(PipeNotifier {
                            server,
                            core_log,
                            updates: control.updates().clone(),
                        }),
                    },
                    TimeZone::UTC,
                    false,
                )
            }
        };
        let thread = Some(spawn_loop(parts, build).unwrap());
        Self {
            control,
            engine,
            calls,
            core_log,
            starts,
            answers,
            verifications,
            snapshot,
            refreshes,
            refresh_error,
            latency_ms,
            thread,
            dir,
        }
    }

    fn status(&self) -> Status {
        self.control.hello().status
    }

    fn cmd(&self, kind: Cmd) -> Response {
        self.control.command(Command { kind: Some(kind) })
    }

    /// Everything sent before this call has been handled when it returns.
    fn settle(&self) {
        self.control.hello();
    }

    fn wait(&self, what: &str, done: impl Fn(&Status) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if done(&self.status()) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}, status: {:?}", self.status());
    }

    fn connect(&self) {
        assert_eq!(self.cmd(Cmd::SetConfig(config(1))), ack());
        assert_eq!(self.cmd(Cmd::Connect(Empty {})), ack());
        self.wait("Up", |s| s.phase() == Phase::Up);
    }

    fn filters(&self, kind: FilterKind) -> usize {
        self.engine
            .specs()
            .iter()
            .filter(|s| s.kind == kind)
            .count()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.control.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Documentation addresses only.
fn config(version: u64) -> Config {
    Config {
        version,
        chosen_server_id: "SRV-01".into(),
        servers: vec![ProtoServer {
            id: "SRV-01".into(),
            protocol: Protocol::VlessReality as i32,
            address: "192.0.2.10".into(),
            port: 443,
            uuid: "00000000-0000-0000-0000-000000000001".into(),
            reality: Some(Reality {
                // 32 bytes of zeros as base64url: the shape of a real key.
                public_key: "A".repeat(43),
                short_id: "0102".into(),
                server_name: "example.com".into(),
                fingerprint: "chrome".into(),
            }),
            ..Default::default()
        }],
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn error_of(r: &Response) -> Option<&Error> {
    match &r.kind {
        Some(response::Kind::Error(e)) => Some(e),
        _ => None,
    }
}

#[test]
fn hello_reports_the_versions_and_an_idle_status() {
    let rig = Rig::new();
    let hello = rig.control.hello();
    assert_eq!(hello.service_version, "0.0.0-test");
    assert_eq!(hello.xray_version, "26.0.0");
    assert_eq!(hello.status.phase(), Phase::Idle);
    assert_eq!(hello.config_version, hello.status.config_version);
    // A core update changes what the next hello says.
    rig.control.set_xray_version("26.1.0");
    assert_eq!(rig.control.hello().xray_version, "26.1.0");
}

#[test]
fn a_saved_config_comes_back_and_its_secrets_leave_the_log() {
    let rig = Rig::new();
    assert_eq!(rig.cmd(Cmd::SetConfig(config(1))), ack());
    let got = rig.cmd(Cmd::GetConfig(Empty {}));
    let Some(response::Kind::Config(cfg)) = got.kind else {
        panic!("{got:?}");
    };
    assert_eq!(cfg.servers[0].uuid, "00000000-0000-0000-0000-000000000001");
    assert_eq!(rig.status().config_version, 1);
    // The redaction table follows the config the moment it is saved.
    let line = rig
        .core_log
        .append(LogLevel::Info as i32, "dialing 192.0.2.10 now", 1);
    assert_eq!(line.text, "dialing [SRV-01] now");
}

#[test]
fn a_bad_config_is_refused_with_the_fields_and_nothing_is_saved() {
    let rig = Rig::new();
    let mut bad = config(1);
    bad.servers[0].uuid = "not-a-uuid".into();
    let r = rig.cmd(Cmd::SetConfig(bad));
    let e = error_of(&r).expect("an error");
    assert_eq!(e.code(), ErrorCode::ErrorConfigRejected);
    assert!(e.fields.iter().any(|f| f.path.ends_with(".uuid")), "{e:?}");
    assert_eq!(rig.status().config_version, 0);
}

#[test]
fn connect_goes_up_through_xray_and_the_verification_and_disconnect_ends_it() {
    let rig = Rig::new();
    rig.connect();
    let s = rig.status();
    assert_eq!(s.gate(), GateState::Armed);
    assert_eq!(s.active_server_id, "SRV-01");
    assert_eq!(s.egress_address, "192.0.2.10");
    assert_eq!(rig.filters(FilterKind::BlockAll), 2);
    assert_eq!(rig.filters(FilterKind::ServerIp), 1);

    assert_eq!(rig.cmd(Cmd::Disconnect(Empty {})), ack());
    rig.wait("Idle", |s| s.phase() == Phase::Idle);
    assert_eq!(rig.status().gate(), GateState::Disarmed);
    assert!(
        rig.engine.specs().is_empty(),
        "a manual disconnect holds nothing"
    );
    assert_eq!(*rig.calls.lock().unwrap(), ["start", "stop"]);
}

#[test]
fn xray_that_cannot_start_fails_the_first_connect_and_leaves_no_filter() {
    let rig = Rig::new();
    rig.starts.store(false, Ordering::SeqCst);
    assert_eq!(rig.cmd(Cmd::SetConfig(config(1))), ack());
    assert_eq!(rig.cmd(Cmd::Connect(Empty {})), ack());
    rig.wait("the failure", |s| {
        s.phase() == Phase::Idle && s.last_failure() == FailureReason::FailureAdapterFailed
    });
    assert_eq!(rig.status().gate(), GateState::Disarmed);
    assert!(rig.engine.specs().is_empty());
}

#[test]
fn a_command_that_is_not_allowed_now_is_told_so() {
    let rig = Rig::new();
    assert_eq!(rig.cmd(Cmd::SetConfig(config(1))), ack());
    let r = rig.cmd(Cmd::Disconnect(Empty {}));
    assert_eq!(
        error_of(&r).unwrap().code(),
        ErrorCode::ErrorNotAllowedInState
    );
}

#[test]
fn the_update_commands_are_unsupported_until_the_agent_exists() {
    let rig = Rig::new();
    for kind in [Cmd::CheckUpdate(Empty {}), Cmd::RollbackCore(Empty {})] {
        let r = rig.cmd(kind);
        assert_eq!(error_of(&r).unwrap().code(), ErrorCode::ErrorUnsupported);
    }
}

/// Answers every update command with an ack, and counts the idle calls.
#[derive(Default)]
struct FakeUpdates {
    idle: AtomicU32,
    asked: AtomicU32,
}

impl UpdateApi for FakeUpdates {
    fn handle(&self, cmd: &Cmd) -> Option<Response> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        matches!(cmd, Cmd::CheckUpdate(_)).then(ack)
    }
    fn on_tunnel_idle(&self) {
        self.idle.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn update_commands_go_to_the_agent_and_not_through_the_driver() {
    let rig = Rig::new();
    let api = Arc::new(FakeUpdates::default());
    rig.control.updates().set(api.clone());
    assert_eq!(rig.cmd(Cmd::CheckUpdate(Empty {})), ack());
    assert_eq!(api.asked.load(Ordering::SeqCst), 1);
    // The agent says it is not an update command: the answer is a plain ack.
    assert_eq!(rig.cmd(Cmd::RollbackCore(Empty {})), ack());
}

#[test]
fn the_agent_is_told_when_the_tunnel_becomes_idle_and_only_then() {
    let rig = Rig::new();
    let api = Arc::new(FakeUpdates::default());
    rig.control.updates().set(api.clone());
    assert!(rig.control.updates().is_idle());
    rig.connect();
    assert!(rig.control.updates().is_up());
    assert_eq!(api.idle.load(Ordering::SeqCst), 0, "connecting is not idle");
    assert_eq!(rig.cmd(Cmd::Disconnect(Empty {})), ack());
    rig.wait("Idle", |s| s.phase() == Phase::Idle);
    let end = Instant::now() + Duration::from_secs(5);
    while api.idle.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(api.idle.load(Ordering::SeqCst), 1);
    assert!(rig.control.updates().is_idle());
}

#[test]
fn the_diagnostics_have_no_secret_in_them() {
    let rig = Rig::new();
    rig.connect();
    let r = rig.cmd(Cmd::ExportDiagnostics(
        charon_core::proto::ExportDiagnostics {},
    ));
    let Some(response::Kind::Diagnostics(raw)) = r.kind else {
        panic!("{r:?}");
    };
    let text = String::from_utf8(raw).unwrap();
    for secret in [
        "192.0.2.10",
        "00000000-0000-0000-0000-000000000001",
        "example.com",
    ] {
        assert!(!text.contains(secret), "{secret} leaked:\n{text}");
    }
    assert!(text.contains("PHASE_UP"));
    assert!(text.contains("0.0.0-test"));
}

#[test]
fn a_timer_that_fires_ends_a_verification_that_never_answered() {
    let rig = Rig::new();
    rig.answers.store(false, Ordering::SeqCst);
    assert_eq!(rig.cmd(Cmd::SetConfig(config(1))), ack());
    assert_eq!(rig.cmd(Cmd::Connect(Empty {})), ack());
    rig.wait("Verifying", |s| s.phase() == Phase::Verifying);
    // What the clock does after 15 seconds.
    rig.control.timer(Timer::Verify);
    rig.wait("the attempt to end", |s| s.phase() == Phase::Idle);
    assert_ne!(
        rig.status().last_failure(),
        FailureReason::FailureUnspecified
    );
    assert!(rig.engine.specs().is_empty());
}

#[test]
fn a_lost_adapter_while_up_is_handled_as_xray_dying_and_the_kill_switch_holds() {
    let rig = Rig::new();
    rig.connect();
    *rig.snapshot.lock().unwrap() = tun_snapshot(false);
    rig.control.send(Msg::NetworkTick);
    rig.wait("the session to leave Up", |s| s.phase() != Phase::Up);
    let s = rig.status();
    assert_eq!(s.phase(), Phase::Retrying, "{s:?}");
    assert_eq!(s.gate(), GateState::Held);
    assert_eq!(
        rig.filters(FilterKind::BlockAll),
        2,
        "traffic stays blocked"
    );
}

#[test]
fn the_gate_is_asked_to_permit_the_adapter_while_up_and_a_failure_is_logged_once() {
    let rig = Rig::new();
    rig.connect();
    for _ in 0..3 {
        rig.control.send(Msg::NetworkTick);
    }
    rig.settle();
    assert_eq!(rig.refreshes.load(Ordering::SeqCst), 3);

    *rig.refresh_error.lock().unwrap() = Some("boom".into());
    for _ in 0..4 {
        rig.control.send(Msg::NetworkTick);
    }
    rig.settle();
    let said = rig
        .core_log
        .lines(0)
        .iter()
        .filter(|l| l.text.contains("permitting the TUN adapter failed: boom"))
        .count();
    assert_eq!(said, 1, "the same error is not repeated every two seconds");
}

#[test]
fn the_gate_is_left_alone_when_the_tunnel_is_not_up() {
    let rig = Rig::new();
    rig.control.send(Msg::NetworkTick);
    rig.settle();
    assert_eq!(rig.refreshes.load(Ordering::SeqCst), 0);
}

#[test]
fn another_adapter_changing_while_up_makes_a_short_verification_not_a_failover() {
    let rig = Rig::new();
    rig.connect();
    assert_eq!(rig.verifications.load(Ordering::SeqCst), 1);
    rig.control.send(Msg::NetworkTick); // the first look
    rig.settle(); // it must be taken before the network changes
    *rig.snapshot.lock().unwrap() = Some(Snapshot {
        tun_present: true,
        sig: "cable".into(),
    });
    rig.control.send(Msg::NetworkTick);
    let again = || rig.verifications.load(Ordering::SeqCst) == 2;
    let end = Instant::now() + Duration::from_secs(5);
    while !again() && Instant::now() < end {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(again(), "no verification followed the network change");
    rig.wait("Up again", |s| s.phase() == Phase::Up);
    let s = rig.status();
    assert_eq!(s.active_server_id, "SRV-01");
    assert_eq!(s.gate(), GateState::Armed);
    // Xray was not restarted for it.
    assert_eq!(*rig.calls.lock().unwrap(), ["start"]);
}

#[test]
fn the_tickers_bring_the_measured_latency_to_home() {
    let rig = Rig::new();
    rig.connect();
    rig.latency_ms.store(77, Ordering::SeqCst);
    spawn_tickers(rig.control.clone(), Duration::from_millis(10));
    rig.wait("the measured latency", |s| s.latency_ms == 77);
    // And again: one slow measurement must not stop all the ones after it.
    rig.latency_ms.store(88, Ordering::SeqCst);
    rig.wait("the next measured latency", |s| s.latency_ms == 88);
}

#[test]
fn nothing_is_measured_when_the_tunnel_is_not_up() {
    let rig = Rig::new();
    rig.latency_ms.store(99, Ordering::SeqCst);
    rig.control.send(Msg::LatencyTick);
    rig.settle();
    assert_eq!(rig.status().latency_ms, 0);
    // And after a session ended, Home does not keep the number of the last one.
    rig.connect();
    assert_eq!(rig.cmd(Cmd::Disconnect(Empty {})), ack());
    rig.wait("Idle", |s| s.phase() == Phase::Idle);
    rig.control.send(Msg::LatencyTick);
    rig.settle();
    assert_eq!(rig.status().latency_ms, 0);
}

#[test]
fn after_stop_the_thread_ends_and_clients_are_told_the_service_is_not_answering() {
    let mut rig = Rig::new();
    rig.control.stop();
    rig.thread.take().unwrap().join().unwrap();
    let r = rig.cmd(Cmd::GetConfig(Empty {}));
    assert_eq!(error_of(&r).unwrap().code(), ErrorCode::ErrorInternal);
    // And hello gives an empty status instead of hanging.
    assert_eq!(rig.control.hello().status.phase(), Phase::Unspecified);
}

#[test]
fn a_driver_that_cannot_be_built_is_the_error_of_the_start() {
    let (control, inbox) = Control::channel("v", "x");
    let parts = Parts {
        control,
        inbox,
        core_log: Arc::new(Ring::new(charon_core::proto::LogSource::CharonCore)),
        access_log: Arc::new(Ring::new(charon_core::proto::LogSource::XrayAccess)),
        platform: Platform {
            refresh_tun: Box::new(|| Ok(())),
            snapshot: Box::new(|| None),
            measure_latency: Arc::new(|_| 0),
        },
    };
    let err = spawn_loop(parts, || Err("the config is unreadable".into())).unwrap_err();
    assert_eq!(err, "the config is unreadable");
}
