use super::*;
use charon_core::logbuf::Ring;
use charon_core::proto::{Config as CharonConfig, LogSource, Protocol, Reality, Server, Settings};
use std::sync::mpsc::Receiver;
use std::time::Instant;

const WAIT: Duration = Duration::from_secs(5);

/// The fake Xray: this test binary again, running only this test. Its mode comes
/// as the argument after the test name (`mode=...`). It does nothing in a normal
/// test run.
#[test]
fn helper_process() {
    let args: Vec<String> = std::env::args().collect();
    let Some(mode) = args.iter().find_map(|a| a.strip_prefix("mode=")) else {
        return;
    };
    let arg = |key: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(key))
            .map(str::to_string)
    };
    if let Some(p) = arg("pid=") {
        std::fs::write(p, std::process::id().to_string()).unwrap();
    }
    match mode {
        "run_and_wait" => {
            println!("[Info] Xray started on 192.0.2.10");
            println!("from 192.0.2.7:5000 accepted tcp:example.com:443");
            thread::sleep(Duration::from_secs(10));
        }
        "dump_config" => {
            let mut raw = String::new();
            std::io::stdin().read_to_string(&mut raw).unwrap();
            std::fs::write(arg("out=").unwrap(), raw).unwrap();
            thread::sleep(Duration::from_secs(10));
        }
        "crash_port_in_use" => {
            eprintln!(
                "[Error] failed to listen: Only one usage of each socket address is normally permitted"
            );
            std::process::exit(1);
        }
        "crash_wintun" => {
            eprintln!("[Error] failed to create wintun adapter");
            std::process::exit(1);
        }
        "crash_secret" => {
            eprintln!("[Error] dial 192.0.2.10 failed");
            std::process::exit(1);
        }
        _ => std::process::exit(0),
    }
}

fn sample() -> (Server, CharonConfig) {
    let server = Server {
        id: "SRV-01".into(),
        protocol: Protocol::VlessReality as i32,
        address: "192.0.2.10".into(),
        port: 443,
        uuid: "00000000-0000-0000-0000-000000000001".into(),
        flow: "xtls-rprx-vision".into(),
        reality: Some(Reality {
            // 32 zero bytes: a valid x25519 key to real Xray, and obviously not a secret.
            public_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into(),
            short_id: "0102".into(),
            server_name: "example.com".into(),
            fingerprint: "chrome".into(),
        }),
        transport: "tcp".into(),
        ..Default::default()
    };
    let cfg = CharonConfig {
        version: 1,
        chosen_server_id: "SRV-01".into(),
        servers: vec![server.clone()],
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            allow_local_network: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    (server, cfg)
}

struct Rig {
    sup: Supervisor,
    events: Receiver<Event>,
    core: Arc<Ring>,
    access: Arc<Ring>,
}

fn rig(mode: &[&str], grace: Duration) -> Rig {
    let (tx, events) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut cfg = Config::new(
        std::env::current_exe().unwrap(),
        Arc::new(move |ev| {
            let _ = tx.lock().unwrap().send(ev);
        }),
    );
    cfg.args = [
        "--exact",
        "supervisor::tests::helper_process",
        "--nocapture",
    ]
    .into_iter()
    .chain(mode.iter().copied())
    .map(String::from)
    .collect();
    cfg.startup_grace = grace;
    let core = Arc::new(Ring::new(LogSource::CharonCore));
    let access = Arc::new(Ring::new(LogSource::XrayAccess));
    let (_, c) = sample();
    core.update_config_secrets(&c, &[]);
    cfg.core_logs = Some(core.clone());
    cfg.access_logs = Some(access.clone());
    Rig {
        sup: Supervisor::new(cfg),
        events,
        core,
        access,
    }
}

impl Rig {
    fn next(&self) -> Event {
        self.events.recv_timeout(WAIT).expect("no event in time")
    }

    fn no_more_events(&self) {
        self.quiet_for(Duration::from_millis(400));
    }

    fn quiet_for(&self, d: Duration) {
        assert!(
            self.events.recv_timeout(d).is_err(),
            "an event nobody expected"
        );
    }

    fn start(&mut self) {
        let (server, cfg) = sample();
        TunnelRunner::start(&mut self.sup, &server, &cfg);
    }

    fn stop(&mut self) {
        TunnelRunner::stop(&mut self.sup);
    }
}

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while t.elapsed() < WAIT {
        if ok() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn xray_counts_as_started_after_the_grace_time_and_stop_ends_it() {
    let mut r = rig(&["mode=run_and_wait"], Duration::from_millis(100));
    r.start();
    assert!(matches!(r.next().kind, Kind::XrayStarted));
    r.stop();
    assert!(matches!(r.next().kind, Kind::XrayStopped));
    r.no_more_events();
}

#[test]
fn what_xray_prints_goes_to_the_right_log_with_the_secrets_removed() {
    let mut r = rig(&["mode=run_and_wait"], Duration::from_millis(50));
    r.start();
    wait_for("the core log line", || !r.core.lines(0).is_empty());
    wait_for("the access log line", || !r.access.lines(0).is_empty());
    r.stop();
    let core = r.core.lines(0);
    assert!(
        core.iter()
            .any(|l| l.text.contains("Xray started on [SRV-01]")),
        "{core:?}"
    );
    assert!(
        core.iter().all(|l| !l.text.contains("192.0.2.10")),
        "address leaked"
    );
    assert!(
        r.access
            .lines(0)
            .iter()
            .any(|l| l.text.contains("accepted tcp:example.com"))
    );
}

#[test]
fn xray_that_dies_on_its_own_is_told_apart_by_what_it_said() {
    for (mode, want) in [
        ("mode=crash_port_in_use", FailureReason::FailurePortInUse),
        ("mode=crash_wintun", FailureReason::FailureAdapterFailed),
        ("mode=crash_secret", FailureReason::FailureXrayExited),
        ("mode=exit_quietly", FailureReason::FailureXrayExited),
    ] {
        let mut r = rig(&[mode], Duration::from_secs(5));
        r.start();
        let ev = r.next();
        assert!(matches!(ev.kind, Kind::XrayExited), "{mode}: {:?}", ev.kind);
        assert_eq!(ev.reason, want, "{mode}");
        let warn = r
            .core
            .lines(0)
            .into_iter()
            .find(|l| l.text.contains("exited on its own"));
        let warn = warn.unwrap_or_else(|| panic!("{mode}: no warning logged"));
        assert!(warn.text.contains(want.as_str_name()), "{}", warn.text);
        assert!(!warn.text.contains("192.0.2.10"));
    }
}

#[test]
fn the_config_goes_in_over_stdin_with_a_free_socks_port_that_socks_addr_reports() {
    let dir = std::env::temp_dir().join(format!("charon-sup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("config.json");
    let _ = std::fs::remove_file(&out);
    // Another app holds the old fixed port.
    let _hold = TcpListener::bind("127.0.0.1:10808");

    let mut r = rig(
        &["mode=dump_config", &format!("out={}", out.display())],
        Duration::from_millis(50),
    );
    assert_eq!(
        r.sup.socks_addr().port(),
        DEFAULT_SOCKS_PORT,
        "before any start"
    );
    r.start();
    wait_for("the config", || {
        std::fs::read(&out).is_ok_and(|b| !b.is_empty())
    });
    r.stop();

    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    let port = json["inbounds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["tag"] == "socks-in")
        .map(|i| i["port"].as_u64().unwrap())
        .expect("no socks-in inbound");
    assert!(port != 0 && port != 10808, "port {port}");
    assert_eq!(
        r.sup.socks_addr(),
        SocketAddr::from(([127, 0, 0, 1], port as u16))
    );
    assert_eq!(json["outbounds"][0]["tag"], "proxy");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn starting_again_replaces_the_process_without_a_word_about_the_old_one() {
    let pidfile = std::env::temp_dir().join(format!("charon-sup-restart-{}", std::process::id()));
    let _ = std::fs::remove_file(&pidfile);
    let mut r = rig(
        &["mode=run_and_wait", &format!("pid={}", pidfile.display())],
        Duration::from_millis(100),
    );
    r.start();
    assert!(matches!(r.next().kind, Kind::XrayStarted));
    wait_for("the pid", || {
        std::fs::read_to_string(&pidfile).is_ok_and(|s| !s.is_empty())
    });
    let old: u32 = std::fs::read_to_string(&pidfile).unwrap().parse().unwrap();
    assert!(process_alive(old));

    r.start();
    assert!(
        matches!(r.next().kind, Kind::XrayStarted),
        "the new one starts"
    );
    wait_for("the old process to end", || !process_alive(old));
    r.no_more_events(); // nothing for the old process: not stopped, not exited
    r.stop();
    assert!(matches!(r.next().kind, Kind::XrayStopped));
    r.no_more_events();
    let _ = std::fs::remove_file(&pidfile);
}

/// The wait is longer than the grace time, so a "started" that should not
/// come would have come by then.
#[test]
fn xray_that_dies_before_the_grace_time_is_never_reported_started() {
    let mut r = rig(&["mode=exit_quietly"], Duration::from_secs(2));
    r.start();
    assert!(matches!(r.next().kind, Kind::XrayExited));
    r.quiet_for(Duration::from_millis(2500));
}

/// All of Xray's last words are read before the reason is worked out, however
/// soon after printing it exits.
#[test]
fn the_reason_never_depends_on_how_fast_the_output_is_read() {
    for i in 0..20 {
        let mut r = rig(&["mode=crash_port_in_use"], Duration::from_secs(5));
        r.start();
        let ev = r.next();
        assert!(
            matches!(ev.kind, Kind::XrayExited),
            "run {i}: {:?}",
            ev.kind
        );
        assert_eq!(ev.reason, FailureReason::FailurePortInUse, "run {i}");
    }
}

#[test]
fn stop_with_nothing_running_still_says_stopped() {
    let mut r = rig(&["mode=run_and_wait"], Duration::from_millis(50));
    r.stop();
    assert!(matches!(r.next().kind, Kind::XrayStopped));
}

#[test]
fn stop_ends_the_real_process_before_it_returns() {
    let pidfile = std::env::temp_dir().join(format!("charon-sup-pid-{}", std::process::id()));
    let _ = std::fs::remove_file(&pidfile);
    let mut r = rig(
        &["mode=run_and_wait", &format!("pid={}", pidfile.display())],
        Duration::from_millis(50),
    );
    r.start();
    wait_for("the pid", || {
        std::fs::read_to_string(&pidfile).is_ok_and(|s| !s.is_empty())
    });
    let pid: u32 = std::fs::read_to_string(&pidfile).unwrap().parse().unwrap();
    assert!(process_alive(pid));
    r.stop();
    assert!(!process_alive(pid), "the process outlived stop()");
    let _ = std::fs::remove_file(&pidfile);
}

fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    // SAFETY: plain calls; the handle is closed.
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let alive = WaitForSingleObject(h, 0) != 0;
        CloseHandle(h);
        alive
    }
}

#[test]
fn a_config_xray_could_not_use_is_refused_before_any_process_starts() {
    let mut r = rig(&["mode=run_and_wait"], Duration::from_millis(50));
    let (_, cfg) = sample();
    TunnelRunner::start(&mut r.sup, &Server::default(), &cfg);
    let ev = r.next();
    assert!(matches!(ev.kind, Kind::XrayExited));
    assert_eq!(ev.reason, FailureReason::FailureConfigRejected);
    r.no_more_events();
}

#[test]
fn a_missing_xray_is_an_adapter_failure_event_not_a_crash() {
    let (tx, events) = mpsc::channel();
    let tx = Mutex::new(tx);
    let cfg = Config::new(
        r"C:\charon-no-such-dir\xray.exe",
        Arc::new(move |ev| {
            let _ = tx.lock().unwrap().send(ev);
        }),
    );
    let mut sup = Supervisor::new(cfg);
    let (server, c) = sample();
    TunnelRunner::start(&mut sup, &server, &c);
    let ev = events.recv_timeout(WAIT).unwrap();
    assert!(matches!(ev.kind, Kind::XrayExited));
    assert_eq!(ev.reason, FailureReason::FailureAdapterFailed);
}

/// Closing the job, which is what Windows does when the service process dies,
/// must end the child.
#[test]
fn the_child_dies_when_the_job_is_closed() {
    let mut child = Command::new("ping")
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .unwrap();
    let job = Job::kill_on_close().unwrap();
    job.assign(child.as_raw_handle() as HANDLE).unwrap();
    thread::sleep(Duration::from_millis(300));
    assert!(
        child.try_wait().unwrap().is_none(),
        "ended before the job closed"
    );

    drop(job);
    let t = Instant::now();
    while t.elapsed() < WAIT {
        if child.try_wait().unwrap().is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    panic!("the child survived the job being closed");
}

#[test]
fn the_version_of_a_program_that_is_not_xray_is_none() {
    // `ping version` is an error exit, `where` prints no banner.
    assert_eq!(
        xray_version(std::path::Path::new(r"C:\charon-no-such-dir\xray.exe")),
        None
    );
    assert_eq!(xray_version(std::path::Path::new("where.exe")), None);
}

/// The real Xray, with only the SOCKS inbound (no adapter, no routes, no admin).
/// Run with `--ignored` and CHARON_XRAY_EXE set to a real xray.exe.
#[test]
#[ignore]
fn real_xray_takes_the_config_from_stdin_listens_on_socks_and_dies_on_stop() {
    let exe = std::path::PathBuf::from(std::env::var("CHARON_XRAY_EXE").unwrap());
    let version = xray_version(&exe).expect("xray version");
    eprintln!("real Xray {version}");

    let (tx, events) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut cfg = Config::new(
        exe,
        Arc::new(move |ev| {
            let _ = tx.lock().unwrap().send(ev);
        }),
    );
    cfg.build_opts.no_tun = true;
    cfg.startup_grace = Duration::from_millis(500);
    let core = Arc::new(Ring::new(LogSource::CharonCore));
    cfg.core_logs = Some(core.clone());
    let mut sup = Supervisor::new(cfg);
    let (server, c) = sample();
    TunnelRunner::start(&mut sup, &server, &c);

    let ev = events.recv_timeout(WAIT).unwrap();
    assert!(
        matches!(ev.kind, Kind::XrayStarted),
        "{:?} {:?}",
        ev.kind,
        core.lines(0)
    );
    let addr = sup.socks_addr();
    wait_for("the SOCKS port", || {
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
    });

    TunnelRunner::stop(&mut sup);
    assert!(matches!(
        events.recv_timeout(WAIT).unwrap().kind,
        Kind::XrayStopped
    ));
    assert!(
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err(),
        "the SOCKS port is still open after stop"
    );
}
