use super::*;
use crate::proto::{
    CountsMode, Gate, LogLevel, Phase, Protocol, QuotaPlan, Reality, Rule, Server, Settings,
    SplitTunnel,
};

fn fixture() -> (Config, Status) {
    let cfg = Config {
        version: 3,
        chosen_server_id: "SRV-01".into(),
        servers: vec![Server {
            id: "SRV-01".into(),
            display_name: "Private Display Name".into(),
            protocol: Protocol::VlessReality as i32,
            address: "192.0.2.99".into(),
            port: 443,
            uuid: "00000000-0000-0000-0000-000000000099".into(),
            flow: "xtls-rprx-vision".into(),
            reality: Some(Reality {
                public_key: "SECRET_REALITY_PUBLIC_KEY".into(),
                short_id: "c0ffee01".into(),
                server_name: "example.com".into(),
                fingerprint: "chrome".into(),
            }),
            transport: "tcp".into(),
            country_code: "SG".into(),
            quota: Some(QuotaPlan {
                cap_gb: 1000,
                billing_day: 10,
                counts: CountsMode::CountsOutOnly as i32,
            }),
        }],
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            allow_local_network: true,
            ..Default::default()
        }),
        split: Some(SplitTunnel {
            mode: SplitMode::SplitAllExceptListed as i32,
            all_except_listed: vec![
                Rule {
                    kind: RuleKind::RuleDomain as i32,
                    value: "example.com".into(),
                    include_subdomains: true,
                    ..Default::default()
                },
                Rule {
                    kind: RuleKind::RuleCidr as i32,
                    value: "203.0.113.0/24".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
    };
    let status = Status {
        phase: Phase::Up as i32,
        gate: Gate::Armed as i32,
        active_server_id: "SRV-01".into(),
        chosen_server_id: "SRV-01".into(),
        max_attempts: 5,
        egress_address: "192.0.2.99".into(),
        latency_ms: 115,
        config_version: 3,
        ..Default::default()
    };
    (cfg, status)
}

fn export(cfg: &Config, status: &Status, logs: &[LogLine]) -> String {
    let raw = build(&Input {
        service_version: "0.1.0",
        xray_version: "26.10.31",
        now_ms: 1_700_000_000_000,
        status,
        config: cfg,
        core_logs: logs,
    })
    .unwrap();
    String::from_utf8(raw).unwrap()
}

/// The point of the bundle: whatever is in the config, none of it that names a
/// server, a person or a destination can be in the export.
#[test]
fn nothing_secret_is_in_the_export_by_construction() {
    let (cfg, status) = fixture();
    let out = export(
        &cfg,
        &status,
        &[LogLine {
            seq: 1,
            at_ms: 1_700_000_000_000,
            level: LogLevel::Info as i32,
            text: "connected to [SRV-01]".into(),
        }],
    );
    for forbidden in [
        "192.0.2.99",
        "00000000-0000-0000-0000-000000000099",
        "SECRET_REALITY_PUBLIC_KEY",
        "c0ffee01",
        "example.com",
        "203.0.113.0/24",
        "Private Display Name",
    ] {
        assert!(!out.contains(forbidden), "leaked {forbidden:?}:\n{out}");
    }
    assert!(out.contains("SRV-01"));
}

#[test]
fn it_holds_the_summary_a_support_reader_needs() {
    let (cfg, status) = fixture();
    let v: serde_json::Value = serde_json::from_str(&export(&cfg, &status, &[])).unwrap();
    assert_eq!(v["status"]["phase"], "PHASE_UP");
    assert_eq!(v["status"]["gate"], "GATE_ARMED");
    assert_eq!(v["status"]["latency_ms"], 115);
    assert_eq!(v["settings"]["kill_switch"], true);
    assert_eq!(v["servers"][0]["fingerprint"], "chrome");
    assert_eq!(v["servers"][0]["cap_gb"], 1000);
    assert_eq!(v["servers"][0]["counts_mode"], "COUNTS_OUT_ONLY");
    // The two rules are counted by kind, and only those of the active mode.
    assert_eq!(v["split_tunnel"]["domain_rules"], 1);
    assert_eq!(v["split_tunnel"]["cidr_rules"], 1);
    assert_eq!(v["split_tunnel"]["app_rules"], 0);
    assert_eq!(v["generated_at_ms"], 1_700_000_000_000_i64);
}

#[test]
fn an_empty_config_still_exports() {
    let v: serde_json::Value =
        serde_json::from_str(&export(&Config::default(), &Status::default(), &[])).unwrap();
    assert_eq!(v["servers"].as_array().unwrap().len(), 0);
    assert_eq!(v["core_logs"].as_array().unwrap().len(), 0);
    // An id that is not set is left out, as in the Go export.
    assert!(v["status"].get("active_server_id").is_none());
}
