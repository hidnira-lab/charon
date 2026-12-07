//! The Go tests of `v2/core/xrayconfig`, one for one.

use super::*;
use crate::proto::{CountsMode, QuotaPlan, Reality, Settings, SplitTunnel};

fn server(id: &str, address: &str, public_key: &str) -> Server {
    Server {
        id: id.into(),
        display_name: format!("Fixture {id}"),
        protocol: Protocol::VlessReality as i32,
        address: address.into(),
        port: 443,
        uuid: "00000000-0000-0000-0000-000000000001".into(),
        flow: "xtls-rprx-vision".into(),
        reality: Some(Reality {
            public_key: public_key.into(),
            short_id: "01020304".into(),
            server_name: "example.com".into(),
            fingerprint: "chrome".into(),
        }),
        transport: "tcp".into(),
        country_code: "SG".into(),
        quota: Some(QuotaPlan {
            cap_gb: 2000,
            billing_day: 1,
            counts: CountsMode::CountsOutOnly as i32,
        }),
    }
}

fn rule(kind: RuleKind, value: &str, include_subdomains: bool) -> Rule {
    Rule {
        kind: kind as i32,
        value: value.into(),
        include_subdomains,
        label: String::new(),
    }
}

fn domain(value: &str, sub: bool) -> Rule {
    rule(RuleKind::RuleDomain, value, sub)
}

fn cidr(value: &str) -> Rule {
    rule(RuleKind::RuleCidr, value, false)
}

fn app(value: &str) -> Rule {
    rule(RuleKind::RuleApp, value, false)
}

fn all_except(rules: Vec<Rule>) -> Option<SplitTunnel> {
    Some(SplitTunnel {
        mode: SplitMode::SplitAllExceptListed as i32,
        all_except_listed: rules,
        ..Default::default()
    })
}

fn only_listed(rules: Vec<Rule>) -> Option<SplitTunnel> {
    Some(SplitTunnel {
        mode: SplitMode::SplitOnlyListed as i32,
        only_listed: rules,
        ..Default::default()
    })
}

fn sample() -> Config {
    Config {
        version: 1,
        chosen_server_id: "SRV-01".into(),
        servers: vec![
            server("SRV-01", "192.0.2.10", "FIXTURE_PUBLIC_KEY_ONE"),
            server("SRV-02", "198.51.100.20", "FIXTURE_PUBLIC_KEY_TWO"),
        ],
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            allow_local_network: true,
            ..Default::default()
        }),
        split: all_except(vec![domain("example.com", true), cidr("203.0.113.0/24")]),
    }
}

fn keys(cfg: &Config, allow_app_rules: bool) -> Vec<(String, String)> {
    validate_config(cfg, allow_app_rules)
        .into_iter()
        .map(|e| (e.path, e.message_key))
        .collect()
}

fn built(cfg: &Config, opts: Options) -> Value {
    serde_json::from_str(&build(&cfg.servers[0], cfg, &opts).unwrap()).unwrap()
}

fn socks(port: u16) -> Options {
    Options {
        socks_port: port,
        ..Default::default()
    }
}

#[test]
fn golden_xray_configs_match_the_go_core_byte_for_byte() {
    let all_except_listed = sample();
    let mut only = sample();
    only.settings.as_mut().unwrap().allow_local_network = false;
    only.split = only_listed(vec![domain("example.com", false), cidr("198.51.100.0/24")]);

    for (name, cfg, server, opts) in [
        (
            "all_except_listed",
            &all_except_listed,
            0,
            Options {
                socks_port: 10808,
                stats_port: 10085,
                ..Default::default()
            },
        ),
        (
            "only_listed_no_lan",
            &only,
            1,
            Options {
                dns_server: "198.51.100.53".into(),
                ..Default::default()
            },
        ),
    ] {
        let got = build(&cfg.servers[server], cfg, &opts).unwrap() + "\n";
        let path = format!("{}/testdata/{name}.golden.json", env!("CARGO_MANIFEST_DIR"));
        let want = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn the_sample_is_valid() {
    assert_eq!(keys(&sample(), false), []);
}

#[test]
fn a_duplicate_endpoint_is_refused() {
    let mut cfg = sample();
    cfg.servers[1].address = "192.0.2.10".into();
    cfg.servers[1].reality.as_mut().unwrap().public_key = "FIXTURE_PUBLIC_KEY_ONE".into();
    assert_eq!(keys(&cfg, false)[0].1, "error.server.duplicate_endpoint");
}

#[test]
fn limits_and_overlaps() {
    let mut cfg = sample();
    for i in 3..=33 {
        cfg.servers.push(server(
            &format!("SRV-{i:02}"),
            &format!("192.0.2.{i}"),
            &format!("FIXTURE_KEY_{i}"),
        ));
    }
    assert_eq!(keys(&cfg, false)[0].1, "error.servers.too_many");

    for overlapping in [
        vec![
            domain("example.com", true),
            domain("sub.example.com", false),
        ],
        vec![
            domain("sub.example.com", false),
            domain("example.com", true),
        ],
        vec![cidr("203.0.113.0/24"), cidr("203.0.113.42")],
    ] {
        let mut cfg = sample();
        cfg.split = all_except(overlapping);
        assert_eq!(keys(&cfg, false)[0].1, "error.rule.overlapping");
    }
    // A name that only ends in the same letters is not a subdomain.
    let mut cfg = sample();
    cfg.split = all_except(vec![
        domain("example.com", true),
        domain("badexample.com", false),
    ]);
    assert_eq!(keys(&cfg, false), []);

    // App rules: refused on Windows, accepted on Android.
    cfg.split = all_except(vec![app("com.example.app")]);
    assert!(!keys(&cfg, false).is_empty());
    assert_eq!(keys(&cfg, true), []);
}

#[test]
fn a_domain_rule_is_the_bare_name_with_the_subdomain_flag() {
    let with = |value: &str, sub| Config {
        split: all_except(vec![domain(value, sub)]),
        ..Default::default()
    };
    assert_eq!(keys(&with("example.com", true), true), []);
    assert_eq!(keys(&with("media.example.org", false), true), []);
    let refused = keys(&with("*.example.com", true), true);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].1, "error.rule.domain_invalid");
}

#[test]
fn an_app_rule_label_is_optional_and_bounded() {
    let with = |label: String| Config {
        split: only_listed(vec![Rule {
            label,
            ..app("com.example.bank")
        }]),
        ..Default::default()
    };
    assert_eq!(keys(&with(String::new()), true), []);
    assert_eq!(keys(&with("Example Bank".into()), true), []);
    let refused = keys(&with("a".repeat(MAX_STRING_LEN + 1)), true);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, "split.only_listed[0].value");
}

#[test]
fn the_tun_inbound_routes_everything_and_keeps_xray_out() {
    let root = built(&sample(), Options::default());
    let tun = &root["inbounds"][0];
    assert_eq!(tun["protocol"], "tun");
    // An IPv4 server: IPv6 stays out of the table on purpose.
    assert_eq!(
        tun["settings"]["autoSystemRoutingTable"],
        json!(["0.0.0.0/0"])
    );
    assert_eq!(tun["settings"]["autoOutboundsInterface"], "auto");
    assert_eq!(tun["settings"]["dns"], json!([DEFAULT_DNS_RESOLVER]));
}

#[test]
fn the_android_tun_inbound_leaves_routing_to_the_vpn_service() {
    let root = built(
        &sample(),
        Options {
            android: true,
            allow_app_rules: true,
            ..Default::default()
        },
    );
    let settings = root["inbounds"][0]["settings"].as_object().unwrap();
    let mut keys: Vec<_> = settings.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["dns", "mtu", "name"]);
}

#[test]
fn no_tun_leaves_only_the_socks_inbound() {
    let cfg = sample();
    let root = built(
        &cfg,
        Options {
            no_tun: true,
            ..socks(19090)
        },
    );
    let inbounds = root["inbounds"].as_array().unwrap();
    assert_eq!(inbounds.len(), 1);
    assert_eq!(inbounds[0]["protocol"], "socks");
    assert_eq!(inbounds[0]["port"], 19090);
    let alone = Options {
        no_tun: true,
        ..Default::default()
    };
    assert!(build(&cfg.servers[0], &cfg, &alone).is_err());
}

#[test]
fn ipv6_goes_into_the_tun_only_when_needed() {
    let v4 = json!(["0.0.0.0/0"]);
    let both = json!(["0.0.0.0/0", "::/0"]);
    for (address, dns, want) in [
        ("192.0.2.10", "", &v4),
        ("192.0.2.10", "9.9.9.9", &v4),
        ("192.0.2.10", "2620:fe::fe", &both),
        ("2001:db8::10", "", &both),
        ("vpn.example.com", "", &v4),
    ] {
        let mut cfg = sample();
        cfg.servers[0].address = address.into();
        cfg.settings.as_mut().unwrap().custom_dns = dns.into();
        let root = built(&cfg, Options::default());
        let tun = &root["inbounds"][0]["settings"];
        assert_eq!(&tun["autoSystemRoutingTable"], want, "{address} {dns}");
        assert_eq!(
            tun["autoSystemWfpBlockLeak"],
            json!(["dns", "misconfigtun"])
        );
    }
}

#[test]
fn the_probe_goes_through_the_proxy_in_every_split_mode() {
    for mode in [SplitMode::SplitAllExceptListed, SplitMode::SplitOnlyListed] {
        let mut cfg = sample();
        cfg.split = Some(SplitTunnel {
            mode: mode as i32,
            ..Default::default()
        });
        let root = built(&cfg, socks(10808));
        let first = &root["routing"]["rules"][0];
        assert_eq!(first["inboundTag"], json!(["socks-in"]), "{mode:?}");
        assert_eq!(first["outboundTag"], "proxy", "{mode:?}");
    }
}

#[test]
fn android_only_listed_sends_what_enters_the_tun_to_the_proxy() {
    let mut cfg = sample();
    cfg.split = only_listed(vec![app("com.example.app")]);
    let root = built(
        &cfg,
        Options {
            android: true,
            allow_app_rules: true,
            ..Default::default()
        },
    );
    let last = root["routing"]["rules"].as_array().unwrap().last().unwrap();
    assert_eq!(last["network"], "tcp,udp");
    assert_eq!(last["outboundTag"], "proxy");
}

#[test]
fn resolver_addresses() {
    for (typed, want) in [
        ("9.9.9.9", "9.9.9.9"),
        (" 198.51.100.53 ", "198.51.100.53"),
        ("2606:4700:4700::1111", "2606:4700:4700::1111"),
        ("2606:4700:4700:0:0:0:0:1", "2606:4700:4700::1"),
        ("::ffff:9.9.9.9", "9.9.9.9"),
        ("1.1.1.1\n", "1.1.1.1"),
    ] {
        let got = resolver_addr(typed).map(|a| a.to_string());
        assert_eq!(got.as_deref(), Some(want), "{typed:?}");
    }
    for bad in [
        "",
        "dns.example.com",
        "9.9.9.9:53",
        "[2606:4700::1]:53",
        "9.9.9",
        "9.9.9.9.9",
        "999.1.1.1",
        "0.0.0.0",
        "::",
        "127.0.0.1",
        "::1",
        "224.0.0.1",
        "ff02::1",
        "169.254.1.1",
        "fe80::1%eth0",
        "255.255.255.255",
        "9.9.9.9 8.8.8.8",
        "9.9.9.9;rm",
    ] {
        assert_eq!(resolver_addr(bad), None, "{bad:?}");
    }
}

#[test]
fn a_custom_resolver_is_validated_and_used_everywhere() {
    let mut cfg = sample();
    let set = |cfg: &mut Config, dns: &str| {
        cfg.settings.as_mut().unwrap().custom_dns = dns.into();
    };
    let dns_of = |cfg: &Config| {
        let root = built(cfg, Options::default());
        (
            root["dns"]["servers"][0].clone(),
            root["inbounds"][0]["settings"]["dns"][0].clone(),
        )
    };
    assert_eq!(dns_of(&cfg).0, DEFAULT_DNS_RESOLVER);

    set(&mut cfg, " 2606:4700:4700::1001 ");
    assert_eq!(keys(&cfg, false), []);
    assert_eq!(
        dns_of(&cfg),
        (json!("2606:4700:4700::1001"), json!("2606:4700:4700::1001"))
    );

    set(&mut cfg, "dns.example.com");
    assert_eq!(
        keys(&cfg, false),
        [(
            "settings.custom_dns".to_owned(),
            "error.settings.dns_invalid".to_owned()
        )]
    );
    // The Config is validated first, so this never reaches the Xray config.
    set(&mut cfg, r#"1.1.1.1","evil":"x"#);
    assert!(build(&cfg.servers[0], &cfg, &Options::default()).is_err());
}
