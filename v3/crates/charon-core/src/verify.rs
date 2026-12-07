//! The four checks that a new VLESS plus Reality tunnel really carries traffic,
//! ported from `v2/core/verify`:
//!
//! 1. TCP reachability of the server itself (underneath the tunnel).
//! 2. A round trip through the tunnel.
//! 3. The address the world sees is the server's.
//! 4. DNS resolves through the tunnel.
//!
//! Everything blocks and everything is bounded by a deadline. The platform runs
//! a verification on its own thread and drops the result if it is stale.

use crate::proto::{Config, FailureReason, Server};
use crate::xrayconfig::resolver_addr;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_EGRESS_URL: &str = "https://1.1.1.1/cdn-cgi/trace";
pub const DEFAULT_DNS_SERVER: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 53);

/// Check 1 dials this many times at once: one SYN lost on a flaky mobile link is
/// not a dead server.
const REACH_TRIES: usize = 3;
const REACH_TIMEOUT: Duration = Duration::from_secs(5);
const PING_TIMEOUT: Duration = Duration::from_secs(3);
const CANARY_TIMEOUT: Duration = Duration::from_millis(1500);
const DNS_ID: u16 = 0xC4A2;

/// Opens and closes a TCP connection to the server by the network underneath the
/// tunnel, within the timeout. On Android the socket must be protected from the
/// tunnel.
pub type Dial = Arc<dyn Fn(SocketAddr, Duration) -> io::Result<()> + Send + Sync>;
pub type Lookup = Arc<dyn Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync>;
/// Sends ICMP echoes underneath the tunnel and reports whether one came back.
pub type Ping = Arc<dyn Fn(IpAddr, Duration) -> bool + Send + Sync>;
/// Gets one line per failed check, never with an address or a destination.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

pub struct Verifier {
    /// The SOCKS inbound of Xray. Checks 2 to 4 only ever go through it.
    pub socks: SocketAddr,
    /// Returns the caller's address in plain text, or as a `cdn-cgi/trace` reply.
    pub egress_url: String,
    /// Asked in check 4 unless the Config names a resolver.
    pub dns_server: SocketAddr,
    pub query_host: String,
    /// How long check 2 waits for the SOCKS inbound. Xray counts as started
    /// before it listens: it makes the adapter and the routes first.
    pub socks_ready_wait: Duration,
    pub lookup: Lookup,
    pub dial_server: Dial,
    /// Runs only after check 1 timed out. A server that answers ping but no TCP
    /// connection is the usual sign of an address blocked on this network.
    pub ping: Option<Ping>,
    pub log: Option<Log>,
}

#[derive(Debug, PartialEq)]
pub struct Verified {
    pub egress: IpAddr,
    pub latency_ms: u32,
}

impl Verifier {
    pub fn new(socks: SocketAddr) -> Self {
        Self {
            socks,
            egress_url: DEFAULT_EGRESS_URL.into(),
            dns_server: DEFAULT_DNS_SERVER,
            query_host: "example.com".into(),
            socks_ready_wait: Duration::from_secs(14),
            lookup: Arc::new(system_lookup),
            dial_server: Arc::new(|addr, timeout| {
                TcpStream::connect_timeout(&addr, timeout).map(drop)
            }),
            ping: None,
            log: None,
        }
    }

    /// Runs the four checks in order and gives the first failure.
    pub fn verify(
        &self,
        server: &Server,
        cfg: &Config,
        deadline: Instant,
    ) -> Result<Verified, FailureReason> {
        let Some(expected) = self.resolve(server.address.trim(), deadline) else {
            self.failed("1 (the server address did not resolve)", "failed");
            return Err(FailureReason::FailureNameUnresolved);
        };
        let port = u16::try_from(server.port).unwrap_or(0);

        // Check 1. When it fails, ask the server why, so the screens can tell a
        // refused port, a likely block and silence apart.
        if let Err(e) = self.reach(
            &expected,
            port,
            deadline.min(Instant::now() + REACH_TIMEOUT),
        ) {
            let reason = self.why_unreachable(&e, expected[0], deadline);
            let text = match reason {
                FailureReason::FailurePortRefused => "1 (the server refused the connection)",
                FailureReason::FailureLikelyBlocked => {
                    "1 (the server answers ping but not TCP, likely blocked on this network)"
                }
                _ => "1 (the server answered neither TCP nor ping)",
            };
            self.failed(text, kind_of(&e));
            return Err(reason);
        }

        // Check 2, the round trip, also measured.
        if !self.wait_for_socks(deadline) {
            self.failed("2 (the local proxy of Xray never came up)", "timed out");
            return Err(FailureReason::FailureRealityHandshake);
        }
        let started = Instant::now();
        let body = self.fetch_egress(deadline).map_err(|e| {
            self.failed("2 (the round trip through the tunnel failed)", kind_of(&e));
            FailureReason::FailureRealityHandshake
        })?;
        let latency_ms = (started.elapsed().as_millis() as u32).max(1);

        // Check 3.
        let Some(egress) = parse_egress(&body) else {
            self.failed("3 (the reply did not hold an address)", "failed");
            return Err(FailureReason::FailureEgressMismatch);
        };
        if !expected.contains(&egress) {
            self.failed("3 (the address seen is not the server's)", "did not match");
            return Err(FailureReason::FailureEgressMismatch);
        }

        // Check 4: nothing is resolved outside the tunnel.
        self.check_dns(self.resolver_for(cfg), deadline)
            .map_err(|e| {
                self.failed("4 (DNS through the tunnel)", kind_of(&e));
                FailureReason::FailureDnsNotTunnelled
            })?;

        Ok(Verified { egress, latency_ms })
    }

    /// The number Home shows as latency: how long a TCP connect to the server
    /// takes, in milliseconds, or 0 when it failed or took longer than the
    /// timeout. A connect that worked is never 0.
    pub fn latency(&self, server: &Server, timeout: Duration) -> u32 {
        let deadline = Instant::now() + timeout;
        let Some(ips) = self.resolve(server.address.trim(), deadline) else {
            return 0;
        };
        let addr = SocketAddr::new(ips[0], u16::try_from(server.port).unwrap_or(0));
        let started = Instant::now();
        match (self.dial_server)(addr, timeout) {
            Ok(()) => (started.elapsed().as_millis() as u32).max(1),
            Err(_) => 0,
        }
    }

    /// The system resolver has no timeout of its own, so it gets a thread.
    fn resolve(&self, host: &str, deadline: Instant) -> Option<Vec<IpAddr>> {
        let (tx, rx) = mpsc::channel();
        let (lookup, host) = (self.lookup.clone(), host.to_owned());
        thread::spawn(move || tx.send(lookup(&host)));
        rx.recv_timeout(left(deadline))
            .ok()?
            .ok()
            .filter(|ips| !ips.is_empty())
    }

    /// Succeeds as soon as one try connects. Otherwise gives a refusal if any try
    /// was refused (the most telling answer), or the first error.
    fn reach(&self, ips: &[IpAddr], port: u16, until: Instant) -> io::Result<()> {
        let (tx, rx) = mpsc::channel();
        let timeout = left(until);
        for i in 0..REACH_TRIES {
            let (tx, dial) = (tx.clone(), self.dial_server.clone());
            // A name with several addresses: spread the tries over them.
            let addr = SocketAddr::new(ips[i % ips.len()], port);
            thread::spawn(move || tx.send(dial(addr, timeout)));
        }
        let mut first: Option<io::Error> = None;
        for _ in 0..REACH_TRIES {
            match rx.recv_timeout(left(until)) {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(e)) => {
                    let tells_more = |old: &io::Error| refused(&e) && !refused(old);
                    if first.as_ref().is_none_or(tells_more) {
                        first = Some(e);
                    }
                }
                Err(_) => break,
            }
        }
        Err(first.unwrap_or_else(|| io::ErrorKind::TimedOut.into()))
    }

    /// A refusal means the server is up but nothing takes the port. Silence on
    /// TCP with an answer to ping is the usual sign of a blocked address, with no
    /// answer at all Charon cannot tell a dead server from a block.
    fn why_unreachable(&self, e: &io::Error, ip: IpAddr, deadline: Instant) -> FailureReason {
        if refused(e) {
            return FailureReason::FailurePortRefused;
        }
        if let Some(ping) = &self.ping
            && ping(ip, PING_TIMEOUT.min(left(deadline)))
        {
            // Another VPN's TUN can answer ping for every address itself. An
            // address that is never routed (a documentation one) answering too
            // means the reply is not the server's. No real host is asked.
            let canary: IpAddr = match ip {
                IpAddr::V4(_) => Ipv4Addr::new(192, 0, 2, 1).into(),
                IpAddr::V6(_) => Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into(),
            };
            if !ping(canary, CANARY_TIMEOUT.min(left(deadline))) {
                return FailureReason::FailureLikelyBlocked;
            }
        }
        FailureReason::FailureTcpTimeout
    }

    fn wait_for_socks(&self, deadline: Instant) -> bool {
        let until = deadline.min(Instant::now() + self.socks_ready_wait);
        loop {
            let left = left(until);
            if left.is_zero() {
                return false;
            }
            let try_for = left.min(Duration::from_millis(500));
            if TcpStream::connect_timeout(&self.socks, try_for).is_ok() {
                return true;
            }
            thread::sleep(Duration::from_millis(100).min(left));
        }
    }

    fn fetch_egress(&self, deadline: Instant) -> io::Result<String> {
        // ring has no post quantum key exchange, which rustls warns about. The
        // probe only asks for our own address, from inside the tunnel, and the
        // other provider needs cmake and a C toolchain for Android.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        // The proxy is always set: never direct, and never one from the environment.
        let proxy = ureq::Proxy::new(&format!("socks5://{}", self.socks)).map_err(to_io)?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(Some(proxy))
            .tls_config(tls)
            .timeout_global(Some(left(deadline)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = agent.get(&self.egress_url).call().map_err(to_io)?;
        if response.status() != 200 {
            return Err(io::Error::other("unexpected status"));
        }
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(256)
            .read_to_end(&mut body)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    /// The resolver check 4 asks: the one the user chose, which the tunnel uses
    /// too, on port 53, else the default.
    fn resolver_for(&self, cfg: &Config) -> SocketAddr {
        cfg.settings
            .as_ref()
            .and_then(|s| resolver_addr(&s.custom_dns))
            .map_or(self.dns_server, |ip| SocketAddr::new(ip, 53))
    }

    /// A minimal RFC 1035 A query over TCP through the tunnel. Passes on a good
    /// reply with at least one answer.
    fn check_dns(&self, resolver: SocketAddr, deadline: Instant) -> io::Result<()> {
        let mut conn = dial_socks(self.socks, resolver, deadline)?;
        let query = dns_query(DNS_ID, &self.query_host);
        let mut frame = (query.len() as u16).to_be_bytes().to_vec();
        frame.extend(query);
        conn.write_all(&frame)?;

        let mut len = [0; 2];
        conn.read_exact(&mut len)?;
        let len = u16::from_be_bytes(len) as usize;
        if len < 12 {
            return Err(io::Error::other("short DNS response"));
        }
        let mut reply = vec![0; len];
        conn.read_exact(&mut reply)?;
        let word = |i: usize| u16::from_be_bytes([reply[i], reply[i + 1]]);
        if word(0) != DNS_ID || word(2) & 0x000F != 0 || word(6) == 0 {
            return Err(io::Error::other("DNS query failed"));
        }
        Ok(())
    }

    /// Which check and what kind of failure, never the text of an error, which
    /// can name an address.
    fn failed(&self, check: &str, kind: &str) {
        if let Some(log) = &self.log {
            log(&format!("verify: check {check} {kind}"));
        }
    }
}

fn system_lookup(host: &str) -> io::Result<Vec<IpAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![ip.to_canonical()]);
    }
    Ok((host, 0)
        .to_socket_addrs()?
        .map(|a| a.ip().to_canonical())
        .collect())
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

fn refused(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::ConnectionRefused
}

fn kind_of(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timed out",
        io::ErrorKind::ConnectionRefused => "was refused",
        _ => "failed",
    }
}

fn to_io(e: ureq::Error) -> io::Error {
    match e {
        ureq::Error::Io(e) => e,
        ureq::Error::Timeout(_) => io::ErrorKind::TimedOut.into(),
        other => io::Error::other(other),
    }
}

/// The caller address in the reply: a bare address, or the `ip=` line of a
/// `cdn-cgi/trace` reply.
fn parse_egress(body: &str) -> Option<IpAddr> {
    body.lines().find_map(|line| {
        let line = line.trim();
        let value = line.strip_prefix("ip=").unwrap_or(line);
        value.parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
    })
}

fn dns_query(id: u16, domain: &str) -> Vec<u8> {
    let mut msg = id.to_be_bytes().to_vec();
    // Recursion desired, one question, no other records.
    msg.extend([0x01, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
    for label in domain.trim_end_matches('.').split('.') {
        msg.push(label.len() as u8);
        msg.extend(label.as_bytes());
    }
    // Root label, type A, class IN.
    msg.extend([0, 0x00, 0x01, 0x00, 0x01]);
    msg
}

/// A SOCKS5 CONNECT with no authentication to a local proxy.
fn dial_socks(proxy: SocketAddr, target: SocketAddr, deadline: Instant) -> io::Result<TcpStream> {
    let timeout = left(deadline).max(Duration::from_millis(1));
    let mut conn = TcpStream::connect_timeout(&proxy, timeout)?;
    conn.set_read_timeout(Some(timeout))?;
    conn.set_write_timeout(Some(timeout))?;

    conn.write_all(&[5, 1, 0])?;
    let mut greeting = [0; 2];
    conn.read_exact(&mut greeting)?;
    if greeting != [5, 0] {
        return Err(io::Error::other("SOCKS5 greeting failed"));
    }

    let mut request = vec![5, 1, 0];
    match target.ip() {
        IpAddr::V4(ip) => {
            request.push(1);
            request.extend(ip.octets());
        }
        IpAddr::V6(ip) => {
            request.push(4);
            request.extend(ip.octets());
        }
    }
    request.extend(target.port().to_be_bytes());
    conn.write_all(&request)?;

    let mut head = [0; 4];
    conn.read_exact(&mut head)?;
    if head[1] != 0 {
        return Err(io::Error::other("SOCKS5 connect rejected"));
    }
    // Skip the bound address and port.
    let address = match head[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0];
            conn.read_exact(&mut len)?;
            usize::from(len[0])
        }
        _ => return Err(io::Error::other("SOCKS5 reply not understood")),
    };
    conn.read_exact(&mut vec![0; address + 2])?;
    Ok(conn)
}

#[cfg(test)]
mod tests;
