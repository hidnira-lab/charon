//! The whole service in this process, with the in memory gate (no administrator
//! rights), the real DPAPI store, a real named pipe and a real client.
//! There is no `xray.exe` in the program folder, so a connect fails at once,
//! the way it would on a broken install.

use super::*;
use crate::pipe::win::current_user_sid;
use crate::wfp::{MemoryEngine, WfpGate};
use charon_core::driver::{Gate, Store as DriverStore};
use charon_core::ipc;
use charon_core::machine::Saved;
use charon_core::proto::{
    Command, Config, Empty, Envelope, Event as UiEvent, FailureReason, Hello, HelloAck, Phase,
    Protocol, Reality, Response, Settings, Status, command::Kind as Cmd, envelope::Payload, event,
    response,
};
use std::fs::{File, OpenOptions};
use std::ops::Deref;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;

fn unique(what: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "charon-v3-{what}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )
}

struct Folders {
    root: PathBuf,
    data: PathBuf,
    program: PathBuf,
    pipe: String,
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Two folders and a pipe name, gone when the last copy is dropped.
#[derive(Clone)]
struct Site(Arc<Folders>);

impl Deref for Site {
    type Target = Folders;
    fn deref(&self) -> &Folders {
        &self.0
    }
}

impl Site {
    fn new() -> Self {
        let root = std::env::temp_dir().join(unique("site"));
        let (data, program) = (root.join("data"), root.join("program"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&program).unwrap();
        Self(Arc::new(Folders {
            root,
            data,
            program,
            pipe: format!(r"\\.\pipe\{}", unique("pipe")),
        }))
    }

    fn options(&self) -> Options {
        Options {
            data_dir: Some(self.data.clone()),
            program_dir: Some(self.program.clone()),
            pipe_name: Some(self.pipe.clone()),
            installing_user_sid: Some(current_user_sid().unwrap()),
            ..Default::default()
        }
    }

    fn start(&self) -> Running {
        start(self.options(), MemoryEngine::default()).unwrap()
    }
}

/// Runs a test body on its own thread: a service that stops answering fails the
/// test after `secs` instead of hanging the whole run.
fn within(secs: u64, body: impl FnOnce(Site) + Send + 'static) {
    let site = Site::new();
    let (tx, rx) = mpsc::channel();
    let t = std::thread::spawn(move || {
        body(site);
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        // Finished, or panicked and dropped `tx`: join shows the panic.
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => t.join().unwrap(),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("no answer within {secs} s"),
    }
}

struct Client {
    f: File,
    next: u64,
}

impl Client {
    fn hello(site: &Site) -> (Self, HelloAck) {
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&site.pipe)
            .unwrap();
        ipc::write(
            &mut f,
            &Envelope {
                protocol_version: 1,
                request_id: 1,
                payload: Some(Payload::Hello(Hello {
                    min_protocol_version: 1,
                    max_protocol_version: 1,
                    ..Default::default()
                })),
            },
        )
        .unwrap();
        let ack = loop {
            if let Some(Payload::HelloAck(a)) = ipc::read(&mut f).unwrap().payload {
                break a;
            }
        };
        (Self { f, next: 2 }, ack)
    }

    /// Sends a command and gives its answer; events that arrive first are skipped.
    fn call(&mut self, kind: Cmd) -> Response {
        let id = self.next;
        self.next += 1;
        ipc::write(
            &mut self.f,
            &Envelope {
                protocol_version: 1,
                request_id: id,
                payload: Some(Payload::Command(Command { kind: Some(kind) })),
            },
        )
        .unwrap();
        loop {
            let env = ipc::read(&mut self.f).unwrap();
            if let (Some(Payload::Response(r)), true) = (env.payload, env.request_id == id) {
                return r;
            }
        }
    }

    /// Reads events until a status satisfies `done`.
    fn until(&mut self, done: impl Fn(&Status) -> bool) {
        loop {
            let env = ipc::read(&mut self.f).unwrap();
            if let Some(Payload::Event(UiEvent {
                kind: Some(event::Kind::StatusChanged(s)),
            })) = env.payload
                && done(&s)
            {
                return;
            }
        }
    }
}

fn is_ack(r: &Response) -> bool {
    matches!(r.kind, Some(response::Kind::Ack(_)))
}

/// Documentation addresses only.
fn config(version: u64) -> Config {
    Config {
        version,
        chosen_server_id: "SRV-01".into(),
        servers: vec![charon_core::proto::Server {
            id: "SRV-01".into(),
            protocol: Protocol::VlessReality as i32,
            address: "192.0.2.10".into(),
            port: 443,
            uuid: "00000000-0000-0000-0000-000000000001".into(),
            reality: Some(Reality {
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

#[test]
fn a_client_says_hello_and_the_service_tells_who_it_is() {
    within(20, |site| {
        let run = site.start();
        let (mut ui, ack) = Client::hello(&site);
        assert_eq!(ack.service_version, env!("CARGO_PKG_VERSION"));
        // No xray.exe in the program folder: the pinned version is the fallback.
        assert_eq!(ack.xray_version, PINNED_XRAY_VERSION);
        assert_eq!(ack.status.unwrap().phase(), Phase::Idle);
        let got = ui.call(Cmd::GetConfig(Empty {}));
        assert!(
            matches!(got.kind, Some(response::Kind::Config(_))),
            "{got:?}"
        );
        drop(ui);
        run.stop();
    });
}

#[test]
fn a_saved_config_survives_a_restart_through_the_real_dpapi_store() {
    within(30, |site| {
        let run = site.start();
        let (mut ui, _) = Client::hello(&site);
        assert!(is_ack(&ui.call(Cmd::SetConfig(config(1)))));
        drop(ui);
        run.stop();

        // A new service on the same data folder: the config is there.
        let run = site.start();
        let (mut ui, ack) = Client::hello(&site);
        assert_eq!(ack.config_version, 1);
        let got = ui.call(Cmd::GetConfig(Empty {}));
        let Some(response::Kind::Config(cfg)) = got.kind else {
            panic!("{got:?}");
        };
        assert_eq!(cfg.servers[0].id, "SRV-01");
        assert_eq!(cfg.servers[0].uuid, "00000000-0000-0000-0000-000000000001");
        drop(ui);
        run.stop();
    });
}

#[test]
fn the_config_is_not_on_disk_in_the_clear() {
    within(20, |site| {
        let run = site.start();
        let (mut ui, _) = Client::hello(&site);
        assert!(is_ack(&ui.call(Cmd::SetConfig(config(1)))));
        drop(ui);
        run.stop();

        let mut seen = 0;
        for entry in std::fs::read_dir(&site.data).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            seen += 1;
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("00000000-0000-0000-0000-000000000001"));
            assert!(!text.contains("192.0.2.10"));
        }
        assert!(seen > 0, "the config was not saved at all");
    });
}

#[test]
fn a_connect_on_a_broken_install_ends_with_the_reason_and_no_filter_left() {
    within(30, |site| {
        let engine = MemoryEngine::default();
        let run = start(site.options(), engine.clone()).unwrap();
        let (mut ui, _) = Client::hello(&site);
        assert!(is_ack(&ui.call(Cmd::SetConfig(config(1)))));
        assert!(is_ack(&ui.call(Cmd::Connect(Empty {}))));
        // Xray cannot be started, so the first connect ends in Idle with the
        // reason, not in a retry loop.
        ui.until(|st| {
            st.phase() == Phase::Idle && st.last_failure() == FailureReason::FailureAdapterFailed
        });
        drop(ui);
        run.stop();
        assert!(
            engine.specs().is_empty(),
            "a failed first connect must not hold traffic"
        );
    });
}

#[test]
fn a_second_service_on_the_same_pipe_is_refused_and_the_first_keeps_working() {
    within(20, |site| {
        let first = site.start();
        let err = start(site.options(), MemoryEngine::default())
            .err()
            .expect("the pipe name is taken");
        assert!(err.contains("listen on"), "{err}");
        let (mut ui, _) = Client::hello(&site);
        let got = ui.call(Cmd::GetConfig(Empty {}));
        assert!(
            matches!(got.kind, Some(response::Kind::Config(_))),
            "{got:?}"
        );
        drop(ui);
        first.stop();
    });
}

#[test]
fn stopping_frees_the_pipe_name_for_the_next_start() {
    within(20, |site| {
        site.start().stop();
        site.start().stop();
    });
}

/// Held filters left by an earlier run, as a crash or a reboot leaves them.
fn leave_held_filters(engine: &MemoryEngine) {
    let cfg = config(1);
    let mut gate = WfpGate::new(engine.clone(), None);
    gate.set_lookup_ip(|h| h.parse().into_iter().collect());
    gate.hold(&cfg).unwrap();
    assert!(!engine.specs().is_empty());
}

#[test]
fn filters_of_a_session_that_did_not_end_connected_are_removed_at_start() {
    within(20, |site| {
        let engine = MemoryEngine::default();
        leave_held_filters(&engine);
        // Nothing saved: the last session was not connected.
        start(site.options(), engine.clone()).unwrap().stop();
        assert!(engine.specs().is_empty());
    });
}

/// The kill switch must outlive a crash or a reboot: when the last session WAS
/// connected, the filters stay until the user is back on the tunnel.
#[test]
fn filters_of_a_session_that_ended_connected_stay_through_a_restart() {
    within(20, |site| {
        let engine = MemoryEngine::default();
        leave_held_filters(&engine);
        Store::new(&site.data)
            .save_saved(&Saved {
                connected: true,
                active_server_id: "SRV-01".into(),
            })
            .unwrap();
        start(site.options(), engine.clone()).unwrap().stop();
        assert!(
            !engine.specs().is_empty(),
            "the kill switch was dropped at start"
        );
    });
}
