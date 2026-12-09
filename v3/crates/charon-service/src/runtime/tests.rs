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
    ApplyUpdate, ApplyWhen, Command, Config, Empty, Envelope, ErrorCode, Event as UiEvent,
    FailureReason, Hello, HelloAck, Phase, Protocol, Reality, Response, Settings, Status,
    UpdateFileChunk, UpdateKind, UpdateStage, command::Kind as Cmd, envelope::Payload, event,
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
            // No test looks for updates on the internet.
            update_url: Some(String::new()),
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
        assert_eq!(ack.service_version, crate::VERSION);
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
            let path = entry.unwrap().path();
            // The staging and bin folders are the updater's.
            if path.is_dir() {
                continue;
            }
            let bytes = std::fs::read(path).unwrap();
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

// Updates, end to end: a release server on loopback, a manifest signed with a
// test key, the real pipe, the real agent. Only the key and the address differ
// from a real run.

/// Serves fixed files over plain HTTP on loopback; anything else is 404.
fn release_server(files: std::collections::HashMap<&'static str, Vec<u8>>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { return };
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = head
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches('/')
                .to_owned();
            let reply = match files.get(path.as_str()) {
                Some(body) => {
                    let mut r = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    r.extend_from_slice(body);
                    r
                }
                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            };
            let _ = s.write_all(&reply);
        }
    });
    format!("http://{addr}")
}

#[test]
fn a_release_is_found_a_core_file_is_checked_and_swapped_and_the_service_reports_the_new_version() {
    use charon_core::update::{Artifact, Manifest, encode_hex, pack_bundle, sha256_hex};
    use ring::signature::{Ed25519KeyPair, KeyPair};

    within(60, |site| {
        let key = Ed25519KeyPair::from_seed_unchecked(&[5; 32]).unwrap();
        let (old_core, new_core, installer) = (
            b"old core".to_vec(),
            b"new core 27".to_vec(),
            b"installer".to_vec(),
        );
        std::fs::write(site.program.join("xray.exe"), &old_core).unwrap();

        let art = |kind: &str, name: &str, data: &[u8]| Artifact {
            platform: crate::updater::PLATFORM_ID.into(),
            kind: kind.into(),
            name: name.into(),
            size: data.len() as i64,
            sha256: sha256_hex(data),
            url: String::new(),
        };
        let manifest = serde_json::to_vec_pretty(&Manifest {
            version: "99.0.0".into(),
            min_version: "0.1.0".into(),
            sequence: 7,
            commit: "0000000".into(),
            core_version: "27.0.0".into(),
            core_sha256: sha256_hex(&new_core),
            artifacts: vec![
                art("core", "xray-windows-amd64.exe", &new_core),
                art("app", "Charon-Setup.exe", &installer),
            ],
            ..Default::default()
        })
        .unwrap();
        let sig = format!("{}\n", encode_hex(key.sign(&manifest).as_ref())).into_bytes();

        let base = release_server(std::collections::HashMap::from([
            ("manifest.json", manifest.clone()),
            ("manifest.json.sig", sig.clone()),
        ]));
        let mut opts = site.options();
        opts.update_url = Some(base);
        opts.update_keys = vec![key.public_key().as_ref().to_vec()];
        let run = start(opts, MemoryEngine::default()).unwrap();
        let (mut ui, hello) = Client::hello(&site);
        assert_eq!(hello.xray_version, PINNED_XRAY_VERSION);

        // The check finds both.
        let got = ui.call(Cmd::CheckUpdate(Empty {}));
        let Some(response::Kind::UpdateState(app)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(
            (app.stage(), app.new_version.as_str()),
            (UpdateStage::UpdateAvailable, "99.0.0")
        );

        // The same core bytes in a bundle, as a manual file: staged, then swapped.
        let bundle = pack_bundle(&manifest, &sig, &new_core);
        let got = ui.call(Cmd::UpdateFileChunk(UpdateFileChunk {
            kind: UpdateKind::Core as i32,
            offset: 0,
            data: bundle,
            last: true,
        }));
        let Some(response::Kind::UpdateState(staged)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(staged.stage(), UpdateStage::UpdateReady);
        assert_eq!(
            std::fs::read(site.program.join("xray.exe")).unwrap(),
            old_core
        );

        let got = ui.call(Cmd::ApplyUpdate(ApplyUpdate {
            kind: UpdateKind::Core as i32,
            when: ApplyWhen::ApplyNow as i32,
        }));
        let Some(response::Kind::UpdateState(done)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(
            (done.stage(), done.current_version.as_str()),
            (UpdateStage::UpdateUpdated, "27.0.0")
        );
        assert_eq!(
            std::fs::read(site.program.join("xray.exe")).unwrap(),
            new_core
        );
        assert_eq!(
            std::fs::read(site.program.join("xray.prev.exe")).unwrap(),
            old_core
        );

        // The next Hello says which core runs now.
        drop(ui);
        let (_, hello) = Client::hello(&site);
        assert_eq!(hello.xray_version, "27.0.0");

        // And one tap puts the old core back.
        let (mut ui, _) = Client::hello(&site);
        let got = ui.call(Cmd::RollbackCore(Empty {}));
        let Some(response::Kind::UpdateState(back)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(back.stage(), UpdateStage::UpdateRolledBack);
        assert_eq!(
            std::fs::read(site.program.join("xray.exe")).unwrap(),
            old_core
        );
        drop(ui);
        run.stop();
    });
}

/// Runs the pipe probe of the end to end scripts (examples/pipeprobe.rs, built by
/// `cargo test` next to the tests) against this site's service.
fn probe(site: &Site, args: &[&str]) -> Vec<String> {
    let exe = std::env::current_exe()
        .unwrap()
        .parent()
        .and_then(|deps| deps.parent())
        .unwrap()
        .join("examples")
        .join("pipeprobe.exe");
    let out = std::process::Command::new(&exe)
        .args(args)
        .env("CHARON_PIPE", &site.pipe)
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_probe_of_the_scripts_reads_updates_logs_and_a_missing_rollback_from_the_real_service() {
    use charon_core::update::{Artifact, Manifest, encode_hex, sha256_hex};
    use ring::signature::{Ed25519KeyPair, KeyPair};

    within(60, |site| {
        let key = Ed25519KeyPair::from_seed_unchecked(&[6; 32]).unwrap();
        let core = b"core 27".to_vec();
        let art = |kind: &str, name: &str, data: &[u8]| Artifact {
            platform: crate::updater::PLATFORM_ID.into(),
            kind: kind.into(),
            name: name.into(),
            size: data.len() as i64,
            sha256: sha256_hex(data),
            url: String::new(),
        };
        let manifest = serde_json::to_vec_pretty(&Manifest {
            version: "99.0.0".into(),
            min_version: "0.1.0".into(),
            sequence: 3,
            commit: "0000000".into(),
            core_version: "27.0.0".into(),
            core_sha256: sha256_hex(&core),
            artifacts: vec![
                art("core", "xray-windows-amd64.exe", &core),
                art("app", "Charon-Setup.exe", b"installer"),
            ],
            ..Default::default()
        })
        .unwrap();
        let sig = format!("{}\n", encode_hex(key.sign(&manifest).as_ref())).into_bytes();
        let base = release_server(std::collections::HashMap::from([
            ("manifest.json", manifest),
            ("manifest.json.sig", sig),
        ]));
        let mut opts = site.options();
        opts.update_url = Some(base);
        opts.update_keys = vec![key.public_key().as_ref().to_vec()];
        let run = start(opts, MemoryEngine::default()).unwrap();

        // The update events reach a second connection of the probe, for both kinds.
        let lines = probe(&site, &["check-update"]);
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("CORE stage=UpdateAvailable") && l.contains("new=27.0.0")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("APP stage=UpdateAvailable") && l.contains("new=99.0.0")),
            "{lines:?}"
        );

        // The history of the service log comes with the subscription.
        let lines = probe(&site, &["logs", "20"]);
        assert!(lines.iter().any(|l| l.starts_with("LOG ")), "{lines:?}");

        // There is no previous core yet.
        let lines = probe(&site, &["rollback-core"]);
        assert_eq!(
            lines,
            ["E2E rollback ERROR error.update.no_previous_core"],
            "{lines:?}"
        );

        // A refused command does not make the probe wait for a status.
        let lines = probe(&site, &["disconnect"]);
        assert!(lines[0].starts_with("ERROR "), "{lines:?}");
        run.stop();
    });
}

#[test]
fn a_release_signed_by_nobody_we_trust_is_refused_over_the_pipe() {
    use charon_core::update::{Manifest, encode_hex};
    use ring::signature::Ed25519KeyPair;

    within(30, |site| {
        let stranger = Ed25519KeyPair::from_seed_unchecked(&[6; 32]).unwrap();
        let manifest = serde_json::to_vec(&Manifest {
            version: "99.0.0".into(),
            sequence: 7,
            core_version: "27.0.0".into(),
            core_sha256: "0".repeat(64),
            ..Default::default()
        })
        .unwrap();
        let sig = format!("{}\n", encode_hex(stranger.sign(&manifest).as_ref())).into_bytes();
        let base = release_server(std::collections::HashMap::from([
            ("manifest.json", manifest),
            ("manifest.json.sig", sig),
        ]));
        let mut opts = site.options();
        opts.update_url = Some(base); // the embedded release keys stay in charge
        let run = start(opts, MemoryEngine::default()).unwrap();
        let (mut ui, _) = Client::hello(&site);
        let got = ui.call(Cmd::CheckUpdate(Empty {}));
        let Some(response::Kind::Error(e)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(
            (e.code(), e.message_key.as_str()),
            (
                ErrorCode::ErrorUpdateSignatureInvalid,
                "error.update.signature_invalid"
            )
        );
        drop(ui);
        run.stop();
    });
}

#[test]
fn without_a_source_the_check_says_so_instead_of_trying_the_internet() {
    within(20, |site| {
        let run = site.start();
        let (mut ui, _) = Client::hello(&site);
        let got = ui.call(Cmd::CheckUpdate(Empty {}));
        let Some(response::Kind::UpdateState(st)) = got.kind else {
            panic!("{got:?}")
        };
        assert_eq!(
            (st.stage(), st.failure_key.as_str()),
            (UpdateStage::UpdateCannotCheck, "error.update.no_source")
        );
        drop(ui);
        run.stop();
    });
}
