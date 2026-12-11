//! The kill switch: persistent Windows Filtering Platform (WFP) filters under
//! Charon's own provider and sublayer. Ported from `v2/platform/windows/wfp`.
//!
//! The provider, sublayer and filter keys are the SAME as v2's, on purpose: a
//! filter set left by either version is removed by the other, and by the
//! standalone release tool. Every filter is persistent, so the set survives a
//! crash of the service and a reboot.
//!
//! This file holds what needs no Windows (what the filters are, and when each
//! set goes in). `win.rs` holds the calls into `fwpuclnt.dll` behind [`Engine`].

use charon_core::driver::Gate;
use charon_core::proto::{Config, RuleKind as ProtoRule, Server, SplitMode};
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{RealEngine, luid_by_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Block,
    Permit,
}

/// The outbound connect layer of one IP family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    ConnectV4,
    ConnectV6,
}

impl Layer {
    fn version(self) -> u8 {
        match self {
            Layer::ConnectV4 => 4,
            Layer::ConnectV6 => 6,
        }
    }
}

/// What a filter is for. Tests and logs read it, WFP never sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BlockAll,
    Loopback,
    Dhcp,
    Icmpv6Nd,
    ServerIp,
    XrayApp,
    LocalNetwork,
    SplitDirectIp,
    TunInterface,
}

/// An address with its prefix length, host bits cleared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefix {
    pub addr: IpAddr,
    pub bits: u8,
}

impl Prefix {
    /// "a.b.c.d/n", "x::/n" or a bare address (that one host).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (addr, bits) = match s.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        let addr: IpAddr = addr.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => max,
            Some(b) => b.parse::<u8>().ok().filter(|n| *n <= max)?,
        };
        Some(Self::new(addr, bits))
    }

    pub fn new(addr: IpAddr, bits: u8) -> Self {
        let addr = match addr {
            IpAddr::V4(a) => {
                let mask = u32::MAX
                    .checked_shl(32u32.saturating_sub(u32::from(bits)))
                    .unwrap_or(0);
                IpAddr::V4((u32::from(a) & mask).into())
            }
            IpAddr::V6(a) => {
                let mask = u128::MAX
                    .checked_shl(128u32.saturating_sub(u32::from(bits)))
                    .unwrap_or(0);
                IpAddr::V6((u128::from(a) & mask).into())
            }
        };
        Self { addr, bits }
    }

    pub fn host(addr: IpAddr) -> Self {
        Self::new(addr, if addr.is_ipv4() { 32 } else { 128 })
    }
}

impl std::fmt::Display for Prefix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.bits)
    }
}

/// One persistent filter. A condition left at its zero value is not added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterSpec {
    pub name: String,
    pub kind: Kind,
    pub layer: Layer,
    pub weight: u8,
    pub action: Action,
    pub loopback: bool,
    /// 0 = any, 17 = UDP, 58 = ICMPv6.
    pub protocol: u8,
    pub local_port: u16,
    pub remote_port: u16,
    pub remote: Option<Prefix>,
    /// Full path of an executable. The filter matches only traffic from it.
    pub app_path: Option<String>,
    /// NET_LUID of the local interface (the TUN adapter), 0 = any.
    pub tun_luid: u64,
}

impl FilterSpec {
    fn new(name: impl Into<String>, kind: Kind, layer: Layer, weight: u8, action: Action) -> Self {
        Self {
            name: name.into(),
            kind,
            layer,
            weight,
            action,
            loopback: false,
            protocol: 0,
            local_port: 0,
            remote_port: 0,
            remote: None,
            app_path: None,
            tun_luid: 0,
        }
    }
}

/// How many filter keys v2 owns, and all that v2 and its release tool sweep.
const V2_FILTERS: usize = 256;

/// The largest set. Validation allows 1000 CIDR rules and 32 servers (a server
/// name can have several addresses), plus a few dozen fixed filters.
const MAX_FILTERS: usize = 2048;

/// Visits the filter indexes that may exist: all of v2's, then on for as long as
/// the last one was there. A set always goes in from 0 without gaps, in one
/// transaction. `visit` says whether it found a filter.
fn sweep(mut visit: impl FnMut(usize) -> Result<bool, String>) -> Result<(), String> {
    for i in 0..MAX_FILTERS {
        if !visit(i)? && i >= V2_FILTERS {
            break;
        }
    }
    Ok(())
}

fn check_size(specs: &[FilterSpec]) -> Result<(), String> {
    if specs.len() > MAX_FILTERS {
        return Err(format!(
            "too many WFP filters ({} > {MAX_FILTERS})",
            specs.len()
        ));
    }
    Ok(())
}

/// The WFP transaction and object calls, so the filter sets and the rollback
/// rules can be tested without administrator rights.
pub trait Engine: Send {
    /// Replaces every Charon filter with `specs`, all or nothing.
    fn apply(&mut self, specs: &[FilterSpec]) -> Result<(), String>;
    /// Removes every Charon filter, then the sublayer and the provider.
    fn remove_all(&mut self) -> Result<(), String>;
    /// The names of the Charon filters installed now.
    fn list(&mut self) -> Result<Vec<String>, String>;
}

const LAN_V4: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "224.0.0.0/4",
    "255.255.255.255/32",
];
const LAN_V6: &[&str] = &["fc00::/7", "fe80::/10", "ff00::/8"];

type LookupIp = Box<dyn Fn(&str) -> Vec<IpAddr> + Send>;
type TunLookup = Box<dyn Fn(&str) -> Option<u64> + Send>;

/// The same literal-or-name rule the config builder uses: only an IPv6 literal
/// counts as an IPv6 server.
fn server_is_ipv6(s: Option<&Server>) -> bool {
    s.is_some_and(|s| {
        s.address
            .trim()
            .parse::<IpAddr>()
            .is_ok_and(|a| a.is_ipv6())
    })
}

fn default_lookup(host: &str) -> Vec<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return vec![ip.to_canonical()];
    }
    // Blocks until the resolver answers. The caller holds the gate's lock.
    (host, 0)
        .to_socket_addrs()
        .map(|it| it.map(|a| a.ip().to_canonical()).collect())
        .unwrap_or_default()
}

struct Inner<E> {
    eng: E,
    xray_path: Option<String>,
    lookup_ip: LookupIp,
    // What is installed now, so `refresh_tun` can rebuild the Armed set when the
    // TUN adapter shows up after `arm` (Xray creates it, and starts later).
    armed: bool,
    cfg: Config,
    server: Option<Server>,
    tun: Option<(String, TunLookup)>,
    /// LUID the installed Armed set permits, 0 when none.
    tun_luid: u64,
}

/// The [`Gate`] of Windows. Cloning gives another handle to the same gate: the
/// driver owns one as `Box<dyn Gate>`, the service loop keeps one to call
/// [`WfpGate::refresh_tun`].
pub struct WfpGate<E: Engine>(Arc<Mutex<Inner<E>>>);

impl<E: Engine> Clone for WfpGate<E> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<E: Engine + 'static> WfpGate<E> {
    /// `xray_path` is the protected path of `xray.exe`, permitted in every set.
    pub fn new(eng: E, xray_path: Option<&str>) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            eng,
            xray_path: xray_path.filter(|p| !p.is_empty()).map(str::to_owned),
            lookup_ip: Box::new(default_lookup),
            armed: false,
            cfg: Config::default(),
            server: None,
            tun: None,
            tun_luid: 0,
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Inner<E>> {
        // A panic elsewhere must not leave the kill switch unreachable.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces how server names are resolved. For tests.
    pub fn set_lookup_ip(&self, f: impl Fn(&str) -> Vec<IpAddr> + Send + 'static) {
        self.lock().lookup_ip = Box::new(f);
    }

    /// Tells the gate how to find the TUN adapter's LUID by name. Without it the
    /// Armed set never permits the adapter. The lookup gives `None` while the
    /// adapter does not exist.
    pub fn set_tun_lookup(&self, name: &str, f: impl Fn(&str) -> Option<u64> + Send + 'static) {
        self.lock().tun = Some((name.to_owned(), Box::new(f)));
    }

    /// Installs the Armed set again when the TUN adapter appeared, vanished or
    /// was recreated since the set went in. Does nothing in Held or Disarmed, and
    /// no WFP call when the adapter is unchanged. Without the permit the kill
    /// switch blocks every connection Windows routes into the TUN.
    pub fn refresh_tun(&self) -> Result<(), String> {
        let mut g = self.lock();
        if !g.armed || g.tun_now() == g.tun_luid {
            return Ok(());
        }
        g.apply_armed()
    }

    /// Removes stale filters when the last session ended disconnected (state
    /// machine document, section 6).
    pub fn reconcile_on_boot(&self, last_session_connected: bool) -> Result<(), String> {
        if last_session_connected {
            return Ok(());
        }
        self.clone().disarm()
    }

    /// The names of the filters installed now.
    pub fn installed(&self) -> Result<Vec<String>, String> {
        self.lock().eng.list()
    }
}

impl<E: Engine> Inner<E> {
    fn tun_now(&self) -> u64 {
        match &self.tun {
            Some((name, f)) => f(name).unwrap_or(0),
            None => 0,
        }
    }

    fn apply_armed(&mut self) -> Result<(), String> {
        let mut specs = self.armed_specs();
        let luid = self.tun_now();
        if luid != 0 {
            // What Windows routes into the TUN is what Xray carries to the server:
            // the whole point of the tunnel. IPv6 only when the server is IPv6.
            // Otherwise the config sends IPv6 to a blackhole inside Xray, and the
            // TUN still accepts such a connection before Xray cuts it, so an app
            // sees "connected" and then a reset and never falls back to IPv4 (a
            // real test: every name with an AAAA record failed). Without the
            // permit the connect is refused at once and the app moves on by itself.
            let mut layers = vec![Layer::ConnectV4];
            if server_is_ipv6(self.server.as_ref()) {
                layers.push(Layer::ConnectV6);
            }
            for layer in layers {
                let mut s = FilterSpec::new(
                    format!("Charon Permit TUN Adapter IPv{}", layer.version()),
                    Kind::TunInterface,
                    layer,
                    12,
                    Action::Permit,
                );
                s.tun_luid = luid;
                specs.push(s);
            }
        }
        self.eng.apply(&specs)?;
        self.tun_luid = luid;
        Ok(())
    }

    /// The Held set, which is also the base of the Armed set: block everything
    /// except loopback, DHCP and neighbour discovery, Xray itself and the saved
    /// servers, so the service can still reconnect.
    fn base_specs(&self, cfg: &Config, active: Option<&Server>) -> Vec<FilterSpec> {
        use Action::{Block, Permit};
        use Layer::{ConnectV4 as V4, ConnectV6 as V6};
        let mut out = Vec::new();

        // 1. The catch-all block, lowest weight.
        for (l, n) in [(V4, "IPv4"), (V6, "IPv6")] {
            out.push(FilterSpec::new(
                format!("Charon Block Outbound {n}"),
                Kind::BlockAll,
                l,
                1,
                Block,
            ));
        }
        // 2. Loopback.
        for (l, n) in [(V4, "IPv4"), (V6, "IPv6")] {
            let mut s = FilterSpec::new(
                format!("Charon Permit Loopback {n}"),
                Kind::Loopback,
                l,
                15,
                Permit,
            );
            s.loopback = true;
            out.push(s);
        }
        // 3. DHCP (UDP 68 to 67, DHCPv6 546 to 547) and ICMPv6 neighbour discovery.
        for (l, n, local, remote) in [(V4, "v4", 68, 67), (V6, "v6", 546, 547)] {
            let mut s =
                FilterSpec::new(format!("Charon Permit DHCP{n}"), Kind::Dhcp, l, 14, Permit);
            (s.protocol, s.local_port, s.remote_port) = (17, local, remote);
            out.push(s);
        }
        let mut nd = FilterSpec::new(
            "Charon Permit ICMPv6 Neighbor Discovery",
            Kind::Icmpv6Nd,
            V6,
            14,
            Permit,
        );
        nd.protocol = 58;
        out.push(nd);
        // 4. Xray itself.
        if let Some(path) = &self.xray_path {
            for (l, n) in [(V4, "IPv4"), (V6, "IPv6")] {
                let mut s = FilterSpec::new(
                    format!("Charon Permit Xray Binary {n}"),
                    Kind::XrayApp,
                    l,
                    13,
                    Permit,
                );
                s.app_path = Some(path.clone());
                out.push(s);
            }
        }
        // 5. The saved servers, so Xray and the probes can reach them.
        let mut seen: Vec<IpAddr> = Vec::new();
        for sv in active.into_iter().chain(&cfg.servers) {
            let host = sv.address.trim();
            if host.is_empty() {
                continue;
            }
            for ip in (self.lookup_ip)(host) {
                if seen.contains(&ip) {
                    continue;
                }
                seen.push(ip);
                let l = if ip.is_ipv6() { V6 } else { V4 };
                let mut s = FilterSpec::new(
                    format!("Charon Permit Server {} ({ip})", sv.id),
                    Kind::ServerIp,
                    l,
                    12,
                    Permit,
                );
                s.remote = Some(Prefix::host(ip));
                out.push(s);
            }
        }
        out
    }

    fn armed_specs(&self) -> Vec<FilterSpec> {
        use Action::Permit;
        use Layer::{ConnectV4 as V4, ConnectV6 as V6};
        let cfg = &self.cfg;
        let mut out = self.base_specs(cfg, self.server.as_ref());

        // 6. The local network, when allowed.
        if cfg.settings.as_ref().is_some_and(|s| s.allow_local_network) {
            for (list, l) in [(LAN_V4, V4), (LAN_V6, V6)] {
                for p in list.iter().filter_map(|p| Prefix::parse(p)) {
                    let mut s = FilterSpec::new(
                        format!("Charon Permit Local Network {p}"),
                        Kind::LocalNetwork,
                        l,
                        11,
                        Permit,
                    );
                    s.remote = Some(p);
                    out.push(s);
                }
            }
        }
        // 7. The direct address ranges of the split list.
        if let Some(split) = &cfg.split
            && split.mode() != SplitMode::SplitOnlyListed
        {
            for r in &split.all_except_listed {
                if r.kind() != ProtoRule::RuleCidr {
                    continue;
                }
                let Some(p) = Prefix::parse(&r.value) else {
                    continue;
                };
                let l = if p.addr.is_ipv6() { V6 } else { V4 };
                let mut s = FilterSpec::new(
                    format!("Charon Permit Split Direct {p}"),
                    Kind::SplitDirectIp,
                    l,
                    10,
                    Permit,
                );
                s.remote = Some(p);
                out.push(s);
            }
        }
        out
    }
}

impl<E: Engine + 'static> Gate for WfpGate<E> {
    fn arm(&mut self, cfg: &Config, active: Option<&Server>) -> Result<(), String> {
        let mut g = self.lock();
        g.armed = true;
        g.cfg = cfg.clone();
        g.server = active.cloned();
        g.apply_armed()
    }

    fn hold(&mut self, cfg: &Config) -> Result<(), String> {
        let mut g = self.lock();
        let specs = g.base_specs(cfg, None);
        g.eng.apply(&specs)?;
        g.armed = false;
        g.tun_luid = 0;
        Ok(())
    }

    fn disarm(&mut self) -> Result<(), String> {
        let mut g = self.lock();
        g.eng.remove_all()?;
        g.armed = false;
        g.tun_luid = 0;
        Ok(())
    }
}

/// An in-memory [`Engine`] with the same all or nothing rules, for tests. Clones
/// share one state, so a test can look at what the gate installed.
#[derive(Clone, Default)]
pub struct MemoryEngine(Arc<Mutex<MemoryState>>);

#[derive(Default)]
struct MemoryState {
    /// Provider and sublayer exist.
    objects: bool,
    filters: Vec<FilterSpec>,
    fail_on_apply: bool,
}

impl MemoryEngine {
    fn state(&self) -> MutexGuard<'_, MemoryState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn specs(&self) -> Vec<FilterSpec> {
        self.state().filters.clone()
    }

    pub fn has_provider_and_sublayer(&self) -> bool {
        self.state().objects
    }

    pub fn fail_on_apply(&self, fail: bool) {
        self.state().fail_on_apply = fail;
    }
}

impl Engine for MemoryEngine {
    fn apply(&mut self, specs: &[FilterSpec]) -> Result<(), String> {
        check_size(specs)?;
        let mut s = self.state();
        if s.fail_on_apply {
            return Err("simulated WFP transaction error".into());
        }
        s.objects = true;
        s.filters = specs.to_vec();
        Ok(())
    }

    fn remove_all(&mut self) -> Result<(), String> {
        let mut s = self.state();
        s.objects = false;
        s.filters.clear();
        Ok(())
    }

    fn list(&mut self) -> Result<Vec<String>, String> {
        Ok(self
            .state()
            .filters
            .iter()
            .map(|f| f.name.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests;
