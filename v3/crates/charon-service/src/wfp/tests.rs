use super::*;
use charon_core::proto::{Rule, Settings, SplitTunnel};
use charon_core::xrayconfig::{MAX_RULES, MAX_SERVERS};
use std::sync::atomic::{AtomicU64, Ordering};

const XRAY: &str = r"C:\Program Files\Charon\xray.exe";

fn server(id: &str, address: &str) -> Server {
    Server {
        id: id.into(),
        address: address.into(),
        port: 443,
        ..Default::default()
    }
}

/// Documentation addresses only.
fn fixture(allow_lan: bool) -> Config {
    Config {
        servers: vec![
            server("SRV-01", "192.0.2.10"),
            server("SRV-02", "198.51.100.20"),
        ],
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            allow_local_network: allow_lan,
            ..Default::default()
        }),
        split: Some(SplitTunnel {
            mode: SplitMode::SplitAllExceptListed as i32,
            all_except_listed: vec![
                Rule {
                    kind: ProtoRule::RuleCidr as i32,
                    value: "203.0.113.0/24".into(),
                    ..Default::default()
                },
                Rule {
                    kind: ProtoRule::RuleDomain as i32,
                    value: "example.com".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn gate(path: Option<&str>) -> (WfpGate<MemoryEngine>, MemoryEngine) {
    let mem = MemoryEngine::default();
    let g = WfpGate::new(mem.clone(), path);
    // Names resolve to themselves when they are addresses, and nowhere else: a
    // test must not ask a real resolver.
    g.set_lookup_ip(|h| h.parse().into_iter().collect());
    (g, mem)
}

fn count(m: &MemoryEngine, k: Kind) -> usize {
    m.specs().iter().filter(|s| s.kind == k).count()
}

fn tun_filters(m: &MemoryEngine) -> Vec<FilterSpec> {
    m.specs()
        .into_iter()
        .filter(|s| s.kind == Kind::TunInterface)
        .collect()
}

#[test]
fn arm_hold_disarm_and_reconcile() {
    let (mut g, mem) = gate(Some(XRAY));
    let cfg = fixture(true);
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert!(mem.has_provider_and_sublayer());
    assert_eq!(count(&mem, Kind::BlockAll), 2);
    assert_eq!(count(&mem, Kind::Loopback), 2);
    assert_eq!(count(&mem, Kind::ServerIp), 2);
    assert_eq!(count(&mem, Kind::XrayApp), 2);
    assert!(count(&mem, Kind::LocalNetwork) > 0);
    // The domain rule has no address form: only the CIDR becomes a filter.
    assert_eq!(count(&mem, Kind::SplitDirectIp), 1);

    // Turning allow_local_network off drops those filters on the next arm.
    let no_lan = fixture(false);
    g.arm(&no_lan, no_lan.servers.first()).unwrap();
    assert_eq!(count(&mem, Kind::LocalNetwork), 0);

    // Held keeps only what the service needs to reconnect.
    g.hold(&cfg).unwrap();
    assert_eq!(count(&mem, Kind::BlockAll), 2);
    assert_eq!(count(&mem, Kind::ServerIp), 2);
    assert_eq!(count(&mem, Kind::LocalNetwork), 0);
    assert_eq!(count(&mem, Kind::SplitDirectIp), 0);

    // A boot after a connected session keeps the filters, after a disconnected
    // one removes them with the provider and the sublayer.
    g.reconcile_on_boot(true).unwrap();
    assert!(!mem.specs().is_empty());
    g.reconcile_on_boot(false).unwrap();
    assert!(mem.specs().is_empty());
    assert!(!mem.has_provider_and_sublayer());
}

#[test]
fn only_listed_mode_has_no_direct_ranges() {
    let (mut g, mem) = gate(None);
    let mut cfg = fixture(false);
    cfg.split.as_mut().unwrap().mode = SplitMode::SplitOnlyListed as i32;
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert_eq!(count(&mem, Kind::SplitDirectIp), 0);
    assert_eq!(count(&mem, Kind::XrayApp), 0, "no path, no Xray filter");
}

/// The TUN adapter exists only after Xray starts, so `arm` cannot know its LUID.
/// The Armed set must permit the adapter once it appears, or the kill switch
/// blocks everything Windows routes into it.
#[test]
fn armed_permits_the_tun_once_it_appears() {
    let (mut g, mem) = gate(Some(XRAY));
    let luid = Arc::new(AtomicU64::new(0));
    let l = Arc::clone(&luid);
    g.set_tun_lookup("charon0", move |name| {
        assert_eq!(name, "charon0");
        Some(l.load(Ordering::SeqCst)).filter(|v| *v != 0)
    });
    let cfg = fixture(false);
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert!(tun_filters(&mem).is_empty(), "no adapter yet");

    // The adapter appears: one IPv4 permit with its LUID (the server is IPv4).
    luid.store(0x1234, Ordering::SeqCst);
    g.refresh_tun().unwrap();
    let got = tun_filters(&mem);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].layer, Layer::ConnectV4);
    assert_eq!(got[0].action, Action::Permit);
    assert_eq!(got[0].tun_luid, 0x1234);
    assert_eq!(count(&mem, Kind::BlockAll), 2, "refresh keeps the blocks");

    // The same LUID again is no WFP call at all.
    mem.fail_on_apply(true);
    g.refresh_tun().unwrap();
    mem.fail_on_apply(false);

    // A recreated adapter has a new LUID and the permit follows it.
    luid.store(0x9999, Ordering::SeqCst);
    g.refresh_tun().unwrap();
    assert_eq!(tun_filters(&mem)[0].tun_luid, 0x9999);

    // Held: the permit is gone and a refresh does not bring it back.
    g.hold(&cfg).unwrap();
    assert!(tun_filters(&mem).is_empty());
    g.refresh_tun().unwrap();
    assert!(tun_filters(&mem).is_empty());

    // Disarmed: nothing installed, and a refresh stays out of it.
    g.disarm().unwrap();
    g.refresh_tun().unwrap();
    assert!(mem.specs().is_empty());
}

/// A new arm after the adapter is gone must not keep a stale permit.
#[test]
fn arm_drops_the_tun_permit_when_the_adapter_is_gone() {
    let (mut g, mem) = gate(None);
    let present = Arc::new(AtomicU64::new(7));
    let p = Arc::clone(&present);
    g.set_tun_lookup("charon0", move |_| {
        Some(p.load(Ordering::SeqCst)).filter(|v| *v != 0)
    });
    let cfg = fixture(false);
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert_eq!(tun_filters(&mem).len(), 1);
    present.store(0, Ordering::SeqCst);
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert!(tun_filters(&mem).is_empty());
}

/// IPv6 into the TUN is cut inside Xray when the server is IPv4. If the filter
/// permitted it, apps would see a connect that succeeded and then a reset, and
/// not fall back to IPv4. So the connect itself is refused: no IPv6 permit,
/// unless the server is IPv6.
#[test]
fn tun_permit_for_ipv6_only_with_an_ipv6_server() {
    for (address, want) in [
        ("192.0.2.10", 1),
        ("vpn.example.com", 1), // a name counts as IPv4, as in the config builder
        ("2001:db8::10", 2),
    ] {
        let (mut g, mem) = gate(None);
        g.set_tun_lookup("charon0", |_| Some(7));
        let mut cfg = fixture(false);
        cfg.servers[0].address = address.into();
        g.set_lookup_ip(|_| vec!["192.0.2.10".parse().unwrap()]);
        g.arm(&cfg, cfg.servers.first()).unwrap();
        let got = tun_filters(&mem);
        let v6 = got.iter().any(|s| s.layer == Layer::ConnectV6);
        assert_eq!(got.len(), want, "{address}");
        assert_eq!(v6, address.contains(':'), "{address}");
    }
}

#[test]
fn the_same_address_is_permitted_once() {
    let (mut g, mem) = gate(None);
    let mut cfg = fixture(false);
    cfg.servers[1].address = "192.0.2.10".into();
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert_eq!(count(&mem, Kind::ServerIp), 1);
}

/// The biggest config validation allows must still arm: every CIDR rule is one
/// filter, on top of the servers, the local network and the TUN.
#[test]
fn the_largest_allowed_config_arms() {
    let (mut g, mem) = gate(Some(XRAY));
    g.set_tun_lookup("charon0", |_| Some(7));
    // Every saved server is a name with several addresses.
    g.set_lookup_ip(|h| {
        let n: u16 = h.trim_start_matches('s').parse().unwrap();
        (0..8u16)
            .map(|i| IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, n, i]))
            .collect()
    });
    let mut cfg = fixture(true);
    cfg.servers = (0..MAX_SERVERS)
        .map(|i| server(&format!("SRV-{i}"), &format!("s{i}")))
        .collect();
    cfg.split.as_mut().unwrap().all_except_listed = (0..MAX_RULES)
        .map(|i| Rule {
            kind: ProtoRule::RuleCidr as i32,
            value: format!("2001:db8:{i:x}::/48"),
            ..Default::default()
        })
        .collect();
    g.arm(&cfg, cfg.servers.first()).unwrap();
    assert_eq!(count(&mem, Kind::SplitDirectIp), MAX_RULES);
    assert_eq!(count(&mem, Kind::ServerIp), MAX_SERVERS * 8);
}

#[test]
fn the_sweep_covers_the_v2_keys_and_every_filter_above_them() {
    let swept = |present: &[std::ops::Range<usize>]| {
        let mut seen = Vec::new();
        sweep(|i| {
            seen.push(i);
            Ok(present.iter().any(|r| r.contains(&i)))
        })
        .unwrap();
        seen
    };
    // Nothing there, and a small set: exactly the v2 window and one probe above.
    assert_eq!(swept(&[]).len(), V2_FILTERS + 1);
    assert_eq!(swept(std::slice::from_ref(&(0..20))).len(), V2_FILTERS + 1);
    // A large set is walked to its end.
    assert_eq!(swept(std::slice::from_ref(&(0..900))).last(), Some(&900));
    // v2 replaced a large set with a small one: it left everything above 255.
    assert_eq!(swept(&[0..20, 256..900]).last(), Some(&900));
    // An error stops the sweep.
    assert!(sweep(|_| Err("boom".into())).is_err());
}

#[test]
fn a_failing_engine_is_an_error_not_silence() {
    let (mut g, mem) = gate(None);
    let cfg = fixture(false);
    mem.fail_on_apply(true);
    assert!(g.arm(&cfg, cfg.servers.first()).is_err());
    assert!(g.hold(&cfg).is_err());
    assert!(mem.specs().is_empty());
}

#[test]
fn prefixes_clear_host_bits_and_refuse_nonsense() {
    let p = |s: &str| Prefix::parse(s).map(|p| p.to_string());
    assert_eq!(p("203.0.113.77/24").as_deref(), Some("203.0.113.0/24"));
    assert_eq!(p("192.0.2.10").as_deref(), Some("192.0.2.10/32"));
    assert_eq!(p("2001:db8::1").as_deref(), Some("2001:db8::1/128"));
    assert_eq!(p("2001:db8:1::5/32").as_deref(), Some("2001:db8::/32"));
    assert_eq!(p("0.0.0.0/0").as_deref(), Some("0.0.0.0/0"));
    assert_eq!(p("192.0.2.0/33"), None);
    assert_eq!(p("192.0.2.0/"), None);
    assert_eq!(p("example.com"), None);
    assert_eq!(p("::/129"), None);
}
