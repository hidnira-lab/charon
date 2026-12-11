//! Developer tool for the administrator test of the WFP gate (R6). Installs
//! Charon's real persistent filters on THIS machine in a controlled way, proves
//! with real connections that they block and permit what they should, and removes
//! them again. Not shipped. Needs an elevated shell, and the other VPN closed.
//!
//!   cargo run -p charon-service --example wfpcheck -- check [--armed | --large]
//!   cargo run -p charon-service --example wfpcheck -- hold --persist
//!   cargo run -p charon-service --example wfpcheck -- list
//!   cargo run -p charon-service --example wfpcheck -- release
//!
//! `check` cuts the network for a few seconds and always releases at the end,
//! also after Ctrl+C or a failed step. A connection that WFP blocks fails at
//! once with "permission denied" (WSAEACCES); one that is only unreachable times
//! out. That difference is the proof, so no internet is needed.
//!
//! `--large` arms with 1000 direct ranges, the most a config may hold, and also
//! proves that the last of them is permitted.

#[cfg(not(windows))]
fn main() {
    eprintln!("wfpcheck runs on Windows only");
}

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(windows)]
mod app {
    use charon_core::driver::Gate;
    use charon_core::proto::{Config, Rule, RuleKind, Server, SplitTunnel};
    use charon_core::xrayconfig::MAX_RULES;
    use charon_service::wfp::{RealEngine, WfpGate};
    use std::io::ErrorKind;
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    /// Not permitted by any set below. TEST-NET-1 is never routed.
    const BLOCKED: &str = "192.0.2.1:443";
    /// The one server the sets permit. TEST-NET-3 is never routed either.
    const PERMITTED: &str = "203.0.113.1:443";

    /// The `i`th direct range of `--large`, in the benchmark network 198.18/15.
    fn direct(i: usize) -> String {
        format!("198.18.{}.{}", i / 256, i % 256)
    }

    static INTERRUPTED: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
        INTERRUPTED.store(true, Ordering::SeqCst);
        1 // handled: the run ends by itself and releases
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let flag = |f: &str| args.iter().any(|a| a == f);
        let gate = WfpGate::new(RealEngine, None);
        match args.first().map(String::as_str) {
            Some("list") => list(&gate),
            Some("release") => {
                must(release(&gate), "release");
                println!("released: every Charon filter, sublayer and provider is removed");
                list(&gate);
            }
            Some("hold") if flag("--persist") => {
                must(release(&gate), "clean start");
                must(install(&gate, false, false), "hold");
                println!(
                    "HELD and persistent: the network is cut except loopback, DHCP and {PERMITTED}."
                );
                println!("Reboot to test, then run `list`, and `release` to end it.");
                list(&gate);
            }
            Some("check") => check(&gate, flag("--armed"), flag("--large")),
            _ => {
                eprintln!(
                    "usage: wfpcheck check [--armed | --large] | hold --persist | list | release"
                );
                std::process::exit(2);
            }
        }
    }

    fn must<T>(r: Result<T, String>, what: &str) -> T {
        r.unwrap_or_else(|e| {
            eprintln!("wfpcheck: {what} failed: {e}");
            std::process::exit(1);
        })
    }

    fn release(gate: &WfpGate<RealEngine>) -> Result<(), String> {
        gate.clone().disarm()
    }

    fn list(gate: &WfpGate<RealEngine>) {
        let names = must(gate.installed(), "list");
        println!("Charon filters installed: {}", names.len());
        for n in names {
            println!("  - {n}");
        }
    }

    fn config() -> Config {
        Config {
            servers: vec![Server {
                id: "SRV-01".into(),
                address: PERMITTED.split(':').next().unwrap().into(),
                port: 443,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn install(gate: &WfpGate<RealEngine>, armed: bool, large: bool) -> Result<(), String> {
        let mut cfg = config();
        if large {
            cfg.split = Some(SplitTunnel {
                all_except_listed: (0..MAX_RULES)
                    .map(|i| Rule {
                        kind: RuleKind::RuleCidr as i32,
                        value: direct(i),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            });
        }
        let mut g = gate.clone();
        if armed {
            g.arm(&cfg, cfg.servers.first())
        } else {
            g.hold(&cfg)
        }
    }

    /// One real connection: how it ended, and how long it took.
    fn probe(addr: &str) -> (std::io::Result<TcpStream>, Duration) {
        let addr: SocketAddr = addr.parse().unwrap();
        let t = Instant::now();
        (
            TcpStream::connect_timeout(&addr, Duration::from_millis(1500)),
            t.elapsed(),
        )
    }

    fn is_blocked(r: &std::io::Result<TcpStream>) -> bool {
        r.as_ref()
            .is_err_and(|e| e.kind() == ErrorKind::PermissionDenied)
    }

    fn describe(r: &std::io::Result<TcpStream>, took: Duration) -> String {
        match r {
            Ok(_) => format!("connected in {took:?}"),
            Err(e) => format!("{:?} after {took:?} ({e})", e.kind()),
        }
    }

    struct Tally(u32);

    impl Tally {
        fn expect(&mut self, ok: bool, what: &str, got: String) {
            println!("  [{}] {what}: {got}", if ok { "PASS" } else { "FAIL" });
            if !ok {
                self.0 += 1;
            }
        }
    }

    fn check(gate: &WfpGate<RealEngine>, armed: bool, large: bool) {
        let armed = armed || large; // the direct ranges are only in the Armed set
        // SAFETY: registers a handler that only sets a flag.
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let local = listener.local_addr().unwrap().to_string();
        let mode = if armed { "Armed" } else { "Held" };
        let mut t = Tally(0);

        must(release(gate), "clean start");
        println!("before: no filters");
        let (r, took) = probe(BLOCKED);
        t.expect(
            !is_blocked(&r),
            "blocked address is only unreachable",
            describe(&r, took),
        );

        println!("{mode}: installing");
        let started = Instant::now();
        if let Err(e) = install(gate, armed, large) {
            let _ = release(gate);
            eprintln!("wfpcheck: install failed: {e}");
            std::process::exit(1);
        }
        let took = started.elapsed();
        let n = must(gate.installed(), "list").len();
        let least = if large { MAX_RULES } else { 1 };
        t.expect(
            n >= least,
            "filters are installed",
            format!("{n} filters in {took:?}"),
        );
        if large {
            let (r, took) = probe(&format!("{}:443", direct(MAX_RULES - 1)));
            t.expect(
                !is_blocked(&r),
                "the last direct range is PERMITTED (not blocked)",
                describe(&r, took),
            );
        }

        let (r, took) = probe(BLOCKED);
        t.expect(
            is_blocked(&r) && took < Duration::from_millis(500),
            "unlisted address is BLOCKED at once",
            describe(&r, took),
        );
        if !INTERRUPTED.load(Ordering::SeqCst) {
            let (r, took) = probe(PERMITTED);
            t.expect(
                !is_blocked(&r),
                "the saved server is PERMITTED (not blocked)",
                describe(&r, took),
            );
            let (r, took) = probe(&local);
            t.expect(r.is_ok(), "loopback is PERMITTED", describe(&r, took));
        }

        println!("releasing");
        must(release(gate), "release (run `release` as Administrator)");
        let left = must(gate.installed(), "list").len();
        t.expect(left == 0, "no filter is left", format!("{left} filters"));
        let (r, took) = probe(BLOCKED);
        t.expect(!is_blocked(&r), "traffic flows again", describe(&r, took));

        if t.0 == 0 {
            println!("RESULT: all checks passed");
        } else {
            println!("RESULT: {} check(s) FAILED", t.0);
            std::process::exit(1);
        }
    }
}
