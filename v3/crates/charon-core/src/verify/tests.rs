//! The Go tests of `v2/core/verify`, against small fake servers on loopback.

use super::*;
use crate::proto::Settings;
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Serves every connection on its own thread until the test ends.
fn serve(listener: TcpListener, handle: impl Fn(TcpStream) + Send + Sync + 'static) -> SocketAddr {
    let addr = listener.local_addr().unwrap();
    let handle = Arc::new(handle);
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let handle = handle.clone();
            thread::spawn(move || handle(conn));
        }
    });
    addr
}

fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").unwrap()
}

/// A port where nothing listens.
fn closed_port() -> SocketAddr {
    listener().local_addr().unwrap()
}

fn read<const N: usize>(c: &mut TcpStream) -> Option<[u8; N]> {
    let mut buf = [0; N];
    c.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// A SOCKS5 server that really connects to the target.
fn socks_session(mut c: TcpStream) {
    let Some(_greeting) = read::<3>(&mut c) else {
        return;
    };
    c.write_all(&[5, 0]).unwrap();
    let Some([_, _, _, kind]) = read::<4>(&mut c) else {
        return;
    };
    let host = match kind {
        1 => IpAddr::from(read::<4>(&mut c).unwrap()).to_string(),
        4 => IpAddr::from(read::<16>(&mut c).unwrap()).to_string(),
        _ => {
            let [len] = read::<1>(&mut c).unwrap();
            let mut name = vec![0; usize::from(len)];
            c.read_exact(&mut name).unwrap();
            String::from_utf8(name).unwrap()
        }
    };
    let port = u16::from_be_bytes(read::<2>(&mut c).unwrap());
    let Ok(mut target) = TcpStream::connect((host.as_str(), port)) else {
        let _ = c.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
        return;
    };
    c.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).unwrap();
    let (mut from, mut to) = (c.try_clone().unwrap(), target.try_clone().unwrap());
    thread::spawn(move || {
        let _ = io::copy(&mut from, &mut to);
    });
    let _ = io::copy(&mut target, &mut c);
    let _ = c.shutdown(std::net::Shutdown::Both);
}

fn fake_socks() -> SocketAddr {
    serve(listener(), socks_session)
}

fn fake_dns(rcode: u16, answers: u16) -> SocketAddr {
    serve(listener(), move |mut c| {
        let Some(len) = read::<2>(&mut c) else {
            return;
        };
        let mut query = vec![0; usize::from(u16::from_be_bytes(len))];
        c.read_exact(&mut query).unwrap();
        let mut out = vec![0, 12, query[0], query[1]];
        for word in [0x8180 | rcode, 1, answers, 0, 0] {
            out.extend(word.to_be_bytes());
        }
        c.write_all(&out).unwrap();
    })
}

/// A plain HTTP server that answers with whatever `body` holds.
fn fake_http(body: Arc<Mutex<String>>) -> String {
    let addr = serve(listener(), move |mut c| {
        let mut request = [0; 1024];
        let _ = c.read(&mut request);
        let body = body.lock().unwrap().clone();
        let _ = write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    format!("http://{addr}/")
}

fn server_at(addr: SocketAddr) -> Server {
    Server {
        id: "SRV-01".into(),
        address: addr.ip().to_string(),
        port: addr.port().into(),
        ..Default::default()
    }
}

fn documentation_server() -> Server {
    server_at("192.0.2.10:443".parse().unwrap())
}

fn looks_up(ip: &'static str) -> Lookup {
    Arc::new(move |_| Ok(vec![ip.parse().unwrap()]))
}

/// Everything healthy: the server port is open, the egress is the server's.
struct World {
    server: Server,
    verifier: Verifier,
    body: Arc<Mutex<String>>,
}

fn world() -> World {
    let server_port = serve(listener(), drop);
    let body = Arc::new(Mutex::new("192.0.2.10".to_owned()));
    let mut verifier = Verifier::new(fake_socks());
    verifier.egress_url = fake_http(body.clone());
    verifier.dns_server = fake_dns(0, 1);
    verifier.lookup = looks_up("192.0.2.10");
    // The server is "192.0.2.10", reach its stand in on loopback.
    verifier.dial_server =
        Arc::new(move |_, timeout| TcpStream::connect_timeout(&server_port, timeout).map(drop));
    World {
        server: documentation_server(),
        verifier,
        body,
    }
}

impl World {
    fn run(&self) -> Result<Verified, FailureReason> {
        let deadline = Instant::now() + Duration::from_secs(8);
        self.verifier
            .verify(&self.server, &Config::default(), deadline)
    }
}

#[test]
fn all_four_checks_pass() {
    let got = world().run().unwrap();
    assert_eq!(got.egress.to_string(), "192.0.2.10");
    assert!(got.latency_ms > 0);
}

#[test]
fn each_check_has_its_own_failure() {
    let mut w = world();
    w.verifier.dns_server = fake_dns(2, 0); // SERVFAIL
    assert_eq!(w.run(), Err(FailureReason::FailureDnsNotTunnelled));

    let w = world();
    *w.body.lock().unwrap() = "198.51.100.99".into();
    assert_eq!(w.run(), Err(FailureReason::FailureEgressMismatch));

    let mut w = world();
    w.verifier.socks = closed_port();
    w.verifier.socks_ready_wait = Duration::from_millis(200);
    assert_eq!(w.run(), Err(FailureReason::FailureRealityHandshake));

    // Nothing listens, so the real stack refuses the dial.
    let mut w = world();
    let dead = closed_port();
    w.verifier.dial_server =
        Arc::new(move |_, timeout| TcpStream::connect_timeout(&dead, timeout).map(drop));
    assert_eq!(w.run(), Err(FailureReason::FailurePortRefused));
}

#[test]
fn check_1_says_why() {
    use io::ErrorKind::{ConnectionRefused as Refused, TimedOut};
    let server: IpAddr = "192.0.2.10".parse().unwrap();
    let canary: IpAddr = "192.0.2.1".parse().unwrap();
    let silent = [TimedOut; 3];

    let mut v = Verifier::new(closed_port());
    v.lookup = Arc::new(|_| Err(io::Error::other("no such host")));
    let deadline = Instant::now() + Duration::from_secs(5);
    assert_eq!(
        v.verify(&documentation_server(), &Config::default(), deadline),
        Err(FailureReason::FailureNameUnresolved)
    );

    use FailureReason::{FailureLikelyBlocked, FailurePortRefused, FailureTcpTimeout};
    // (name, one dial error per try, who answers ping or None for no ping, want, pinged)
    type Case<'a> = (
        &'a str,
        [io::ErrorKind; 3],
        Option<Vec<IpAddr>>,
        FailureReason,
        Vec<IpAddr>,
    );
    let cases: [Case; 6] = [
        (
            "refused",
            [Refused; 3],
            Some(vec![server]),
            FailurePortRefused,
            vec![],
        ),
        (
            "one refusal among timeouts",
            [TimedOut, Refused, TimedOut],
            Some(vec![server]),
            FailurePortRefused,
            vec![],
        ),
        (
            "answers ping",
            silent,
            Some(vec![server]),
            FailureLikelyBlocked,
            vec![server, canary],
        ),
        (
            "every address answers ping (another VPN)",
            silent,
            Some(vec![server, canary]),
            FailureTcpTimeout,
            vec![server, canary],
        ),
        (
            "silent on TCP and ping",
            silent,
            Some(vec![]),
            FailureTcpTimeout,
            vec![server],
        ),
        (
            "no ping on this platform",
            silent,
            None,
            FailureTcpTimeout,
            vec![],
        ),
    ];
    for (name, errors, answering, want, want_pinged) in cases {
        let mut v = Verifier::new(closed_port());
        v.lookup = looks_up("192.0.2.10");
        let tries = Arc::new(AtomicUsize::new(0));
        let count = tries.clone();
        v.dial_server =
            Arc::new(move |_, _| Err(errors[count.fetch_add(1, Ordering::SeqCst)].into()));
        let pinged = Arc::new(Mutex::new(Vec::new()));
        if let Some(answering) = answering {
            let seen = pinged.clone();
            v.ping = Some(Arc::new(move |ip, _| {
                seen.lock().unwrap().push(ip);
                answering.contains(&ip)
            }));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let got = v.verify(&documentation_server(), &Config::default(), deadline);
        assert_eq!(got, Err(want), "{name}");
        assert_eq!(tries.load(Ordering::SeqCst), 3, "{name}: tries");
        assert_eq!(*pinged.lock().unwrap(), want_pinged, "{name}: pinged");
    }
}

#[test]
fn one_try_out_of_three_is_enough() {
    let mut v = Verifier::new(closed_port());
    v.socks_ready_wait = Duration::from_millis(100);
    v.lookup = looks_up("192.0.2.10");
    let tries = AtomicUsize::new(0);
    v.dial_server = Arc::new(move |_, _| match tries.fetch_add(1, Ordering::SeqCst) {
        1 => Ok(()),
        _ => Err(io::ErrorKind::TimedOut.into()),
    });
    v.ping = Some(Arc::new(|_, _| {
        panic!("ping must not run when check 1 passed")
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    // Check 1 passes, check 2 fails on the missing SOCKS port.
    assert_eq!(
        v.verify(&documentation_server(), &Config::default(), deadline),
        Err(FailureReason::FailureRealityHandshake)
    );
}

/// A platform keeps the check 1 socket out of the tunnel through `dial_server`.
#[test]
fn check_1_dials_the_server_through_dial_server() {
    let mut v = Verifier::new(closed_port());
    v.lookup = looks_up("192.0.2.10");
    let dialed = Arc::new(Mutex::new(Vec::new()));
    let seen = dialed.clone();
    v.dial_server = Arc::new(move |addr, _| {
        seen.lock().unwrap().push(addr.to_string());
        Err(io::ErrorKind::BrokenPipe.into())
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    assert_eq!(
        v.verify(&documentation_server(), &Config::default(), deadline),
        Err(FailureReason::FailureTcpTimeout)
    );
    assert_eq!(*dialed.lock().unwrap(), ["192.0.2.10:443"; 3]);
}

/// Xray counts as started before it listens. A start that is only slow must not
/// fail the session.
#[test]
fn it_waits_for_xray_to_listen() {
    let mut w = world();
    let later = closed_port();
    w.verifier.socks = later;
    w.verifier.socks_ready_wait = Duration::from_secs(5);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(600));
        serve(TcpListener::bind(later).unwrap(), socks_session);
    });
    let started = Instant::now();
    w.run().unwrap();
    assert!(started.elapsed() >= Duration::from_millis(500));
}

#[test]
fn it_gives_up_when_xray_never_listens_and_the_log_names_no_address() {
    let mut w = world();
    w.verifier.socks = closed_port();
    w.verifier.socks_ready_wait = Duration::from_millis(400);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let seen = lines.clone();
    w.verifier.log = Some(Arc::new(move |line| {
        seen.lock().unwrap().push(line.to_owned())
    }));
    let started = Instant::now();
    assert_eq!(w.run(), Err(FailureReason::FailureRealityHandshake));
    assert!(started.elapsed() >= Duration::from_millis(350));
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("check 2") && !lines[0].contains("127.0.0.1"));
}

/// Xray is up and its SOCKS port answers, but it cannot reach anything.
#[test]
fn a_tunnel_that_carries_nothing_fails() {
    let mut w = world();
    w.verifier.socks = serve(listener(), |mut c| {
        if read::<3>(&mut c).is_none() {
            return;
        }
        let _ = c.write_all(&[5, 0]);
        let mut request = [0; 10];
        let _ = c.read(&mut request);
        let _ = c.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]); // host unreachable
    });
    w.verifier.egress_url = "https://192.0.2.1/cdn-cgi/trace".into();
    assert_eq!(w.run(), Err(FailureReason::FailureRealityHandshake));
}

#[test]
fn the_egress_reply_formats() {
    let trace = "fl=123f45\nh=1.1.1.1\nip=192.0.2.10\nts=1700000000.000\nvisit_scheme=https\n";
    for body in ["192.0.2.10\n", trace, "ip=::ffff:192.0.2.10\r\n"] {
        assert_eq!(
            parse_egress(body),
            Some("192.0.2.10".parse().unwrap()),
            "{body:?}"
        );
    }
    assert_eq!(parse_egress("h=1.1.1.1\nts=1\n"), None);
}

#[test]
fn the_resolver_of_check_4() {
    let mut v = Verifier::new(closed_port());
    v.dns_server = "203.0.113.7:5353".parse().unwrap();
    let with = |dns: &str| Config {
        settings: Some(Settings {
            custom_dns: dns.into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    for (cfg, want) in [
        (Config::default(), "203.0.113.7:5353"),
        (with(""), "203.0.113.7:5353"),
        (with("9.9.9.9"), "9.9.9.9:53"),
        (with("2606:4700:4700::1111"), "[2606:4700:4700::1111]:53"),
        (with("dns.example.com"), "203.0.113.7:5353"),
    ] {
        assert_eq!(v.resolver_for(&cfg).to_string(), want);
    }
}

#[test]
fn latency_is_the_time_of_a_connect() {
    let mut v = Verifier::new(closed_port());
    let server = documentation_server();
    let second = Duration::from_secs(1);

    v.dial_server = Arc::new(|_, _| {
        thread::sleep(Duration::from_millis(40));
        Ok(())
    });
    let slow = v.latency(&server, second);
    assert!((40..400).contains(&slow), "{slow}");

    // Too fast to count is still a success: 0 means failure.
    v.dial_server = Arc::new(|_, _| Ok(()));
    assert_eq!(v.latency(&server, second), 1);

    v.dial_server = Arc::new(|_, _| Err(io::ErrorKind::ConnectionRefused.into()));
    assert_eq!(v.latency(&server, second), 0);
}

/// The real TLS stack against the real endpoint, through a SOCKS server that
/// connects directly. Needs the internet:
/// `cargo test -p charon-core -- --ignored real_https`.
#[test]
#[ignore = "needs the internet"]
fn real_https_egress_through_socks() {
    let v = Verifier::new(fake_socks());
    let body = v
        .fetch_egress(Instant::now() + Duration::from_secs(15))
        .unwrap();
    assert!(parse_egress(&body).is_some(), "no address in the reply");
}
