use super::*;
use crate::proto::{Empty, Protocol, Reality, ServerRef, command};
use crate::scenario;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct World {
    now_ms: i64,
    calls: Vec<Effect>,
    config: Option<Config>,
    saved: Saved,
    log: Vec<String>,
    arm_fails: bool,
    disarm_fails: bool,
    verify_tickets: Vec<u64>,
    sample: Option<(u64, u64)>,
    resets: u32,
    quotas: Vec<u64>,
}

/// Every trait at once. Each box holds a clone that shares the same world.
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<World>>);

impl Fake {
    fn record(&self, effect: Effect) {
        self.0.borrow_mut().calls.push(effect);
    }

    fn take(&self) -> Vec<Effect> {
        std::mem::take(&mut self.0.borrow_mut().calls)
    }

    fn driver(&self) -> Driver {
        let deps = Deps {
            gate: Box::new(self.clone()),
            tunnel: Box::new(self.clone()),
            verifier: Box::new(self.clone()),
            stats: Box::new(self.clone()),
            store: Box::new(self.clone()),
            clock: Box::new(self.clone()),
            notifier: Box::new(self.clone()),
        };
        Driver::new(deps, TimeZone::UTC, false).unwrap()
    }
}

impl Gate for Fake {
    fn arm(&mut self, _: &Config, _: Option<&Server>) -> Result<(), String> {
        self.record(Effect::SetGate {
            gate: GateState::Armed,
        });
        match self.0.borrow().arm_fails {
            true => Err("simulated gate failure".into()),
            false => Ok(()),
        }
    }
    fn hold(&mut self, _: &Config) -> Result<(), String> {
        self.record(Effect::SetGate {
            gate: GateState::Held,
        });
        Ok(())
    }
    fn disarm(&mut self) -> Result<(), String> {
        self.record(Effect::SetGate {
            gate: GateState::Disarmed,
        });
        match self.0.borrow().disarm_fails {
            true => Err("simulated removal failure".into()),
            false => Ok(()),
        }
    }
}

impl TunnelRunner for Fake {
    fn start(&mut self, server: &Server, _: &Config) {
        self.record(Effect::StartXray {
            server_id: server.id.clone(),
        });
    }
    fn stop(&mut self) {
        self.record(Effect::StopXray {
            server_id: String::new(),
        });
    }
}

impl Verifier for Fake {
    fn start(&mut self, ticket: u64, server: &Server, _: &Config) {
        self.record(Effect::StartVerify {
            server_id: server.id.clone(),
        });
        self.0.borrow_mut().verify_tickets.push(ticket);
    }
}

impl Stats for Fake {
    fn sample(&mut self, _: &str, now_ms: i64) -> Option<Sample> {
        let (bytes_in, bytes_out) = self.0.borrow_mut().sample.take()?;
        Some(Sample {
            bytes_in,
            bytes_out,
            throughput: Some(Throughput {
                down_bps: bytes_in,
                up_bps: bytes_out,
                at_ms: now_ms,
            }),
        })
    }
    fn reset(&mut self) {
        self.0.borrow_mut().resets += 1;
    }
}

impl Store for Fake {
    fn load_config(&mut self) -> Result<Option<Config>, String> {
        Ok(self.0.borrow().config.clone())
    }
    fn save_config(&mut self, cfg: &Config) -> Result<(), String> {
        self.0.borrow_mut().config = Some(cfg.clone());
        Ok(())
    }
    fn load_saved(&mut self) -> Result<Saved, String> {
        Ok(self.0.borrow().saved.clone())
    }
    fn save_saved(&mut self, saved: &Saved) -> Result<(), String> {
        self.0.borrow_mut().saved = saved.clone();
        Ok(())
    }
    fn load_quotas(&mut self) -> Result<HashMap<String, Quota>, String> {
        Ok(HashMap::new())
    }
    fn save_quotas(&mut self, _: &HashMap<String, Quota>) -> Result<(), String> {
        Ok(())
    }
}

impl Clock for Fake {
    fn now_ms(&self) -> i64 {
        self.0.borrow().now_ms
    }
    fn set_timer(&mut self, name: Timer, after_ms: i64) {
        self.record(Effect::SetTimer { name, after_ms });
    }
    fn cancel_timer(&mut self, name: Timer) {
        self.record(Effect::CancelTimer { name });
    }
}

impl Notifier for Fake {
    fn status(&mut self, _: &Status) {}
    fn notice(&mut self, n: &Notice) {
        self.record(Effect::Notify {
            kind: n.kind(),
            server_id: n.server_id.clone(),
        });
    }
    fn quota(&mut self, q: &Quota) {
        self.0.borrow_mut().quotas.push(q.counted_bytes);
    }
    fn throughput(&mut self, _: &Throughput) {}
    fn config_result(&mut self, _: &ConfigResult) {}
    fn log(&mut self, line: &str) {
        self.0.borrow_mut().log.push(line.to_owned());
    }
}

fn server(id: &str, last_octet: u8) -> Server {
    Server {
        id: id.into(),
        protocol: Protocol::VlessReality as i32,
        address: format!("192.0.2.{last_octet}"),
        port: 443,
        uuid: "00000000-0000-0000-0000-000000000001".into(),
        reality: Some(Reality {
            public_key: format!("FIXTURE_PUBKEY_{last_octet}"),
            server_name: "example.com".into(),
            short_id: "0102".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn two_servers() -> Config {
    Config {
        version: 1,
        servers: vec![server("SRV-01", 1), server("SRV-02", 2)],
        chosen_server_id: "SRV-01".into(),
        settings: Some(Settings {
            kill_switch: true,
            auto_reconnect: true,
            allow_local_network: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn setup() -> (Fake, Driver) {
    let fake = Fake::default();
    fake.0.borrow_mut().config = Some(two_servers());
    let driver = fake.driver();
    (fake, driver)
}

fn send(d: &mut Driver, kind: command::Kind) -> Result<(), Error> {
    d.command(&Command { kind: Some(kind) })
}

fn connect(d: &mut Driver) {
    send(d, command::Kind::Connect(Empty {})).unwrap();
}

fn up() -> (Fake, Driver) {
    let (fake, mut d) = setup();
    connect(&mut d);
    d.handle(Event::new(Kind::XrayStarted));
    let ticket = *fake.0.borrow().verify_tickets.last().unwrap();
    d.verify_finished(
        ticket,
        Ok(Verified {
            egress: "192.0.2.1".parse().unwrap(),
            latency_ms: 2208,
        }),
    );
    assert_eq!(d.status().phase(), Phase::Up);
    assert_eq!(d.status().latency_ms, 2208);
    fake.take();
    (fake, d)
}

#[test]
fn every_scenario_reaches_the_interfaces_in_order() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let sc = scenario::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let fake = Fake::default();
        fake.0.borrow_mut().config = Some(sc.config.clone());
        fake.0.borrow_mut().saved = sc.saved.clone();
        let mut d = fake.driver();
        for (i, step) in sc.steps.iter().enumerate() {
            let at = format!("{} step {i}", sc.name);
            fake.0.borrow_mut().now_ms = step.at_ms;
            assert_eq!(d.handle(step.input.clone()), step.effects, "{at}");
            // The store is not recorded, and StopXray names no server.
            let expected: Vec<Effect> = step
                .effects
                .iter()
                .filter(|e| !matches!(e, Effect::SaveLastSession { .. }))
                .map(|e| match e {
                    Effect::StopXray { .. } => Effect::StopXray {
                        server_id: String::new(),
                    },
                    other => other.clone(),
                })
                .collect();
            assert_eq!(fake.take(), expected, "{at}");
        }
        count += 1;
    }
    assert_eq!(count, 34);
}

#[test]
fn commands_and_config_changes() {
    let (_, mut d) = setup();
    let code = |r: Result<(), Error>| r.unwrap_err().code();
    assert_eq!(
        code(send(&mut d, command::Kind::Disconnect(Empty {}))),
        ErrorCode::ErrorNotAllowedInState
    );
    assert_eq!(
        code(send(&mut d, command::Kind::GetConfig(Empty {}))),
        ErrorCode::ErrorUnsupported
    );
    let (_, mut d) = up();
    let move_to = |id: &str| {
        command::Kind::MoveTo(ServerRef {
            server_id: id.into(),
        })
    };
    assert_eq!(
        code(send(&mut d, move_to("SRV-09"))),
        ErrorCode::ErrorUnknownServer
    );
    assert_eq!(
        code(send(&mut d, move_to("SRV-01"))),
        ErrorCode::ErrorNotAllowedInState
    );

    let next = |change: &dyn Fn(&mut Config)| {
        let mut cfg = two_servers();
        cfg.version = 2;
        change(&mut cfg);
        cfg
    };
    let err = d.set_config(next(&|c| c.version = 5)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::ErrorConfigVersionMismatch);
    let err = d
        .set_config(next(&|c| {
            c.servers.remove(0);
            c.chosen_server_id = "SRV-02".into();
        }))
        .unwrap_err();
    assert_eq!(err.message_key, "error.server.active_cannot_be_deleted");
    let err = d
        .set_config(next(&|c| c.servers[0].port = 8443))
        .unwrap_err();
    assert_eq!(err.message_key, "error.server.connection_fields_readonly");
    let err = d.set_config(next(&|c| c.servers[1].port = 0)).unwrap_err();
    assert_eq!(err.message_key, "error.config.rejected");
    assert!(!err.fields.is_empty());

    // The kill switch applies at once.
    let result = d
        .set_config(next(&|c| c.settings.as_mut().unwrap().kill_switch = false))
        .unwrap();
    assert!(result.accepted);
    assert_eq!(result.applies_now, ["kill_switch"]);
    assert_eq!(d.status().gate(), GateState::Disarmed);
    assert_eq!(d.status().config_version, 2);
}

#[test]
fn a_new_chosen_server_applies_on_the_next_connect() {
    let (_, mut d) = up();
    let mut next = two_servers();
    next.version = 2;
    next.chosen_server_id = "SRV-02".into();
    d.set_config(next).unwrap();
    assert_eq!(d.status().active_server_id, "SRV-01");

    send(&mut d, command::Kind::Disconnect(Empty {})).unwrap();
    d.handle(Event::new(Kind::XrayStopped));
    assert_eq!(d.status().phase(), Phase::Idle);
    connect(&mut d);
    assert_eq!(d.status().active_server_id, "SRV-02");
}

#[test]
fn a_gate_that_cannot_arm_ends_the_connect_after_its_effects() {
    let (fake, mut d) = setup();
    fake.0.borrow_mut().arm_fails = true;
    connect(&mut d);
    let calls: Vec<Effect> = fake
        .take()
        .into_iter()
        .filter(|e| !matches!(e, Effect::SetTimer { .. } | Effect::CancelTimer { .. }))
        .collect();
    assert_eq!(
        calls,
        [
            Effect::SetGate {
                gate: GateState::Armed
            },
            Effect::StartXray {
                server_id: "SRV-01".into()
            },
            Effect::SetGate {
                gate: GateState::Disarmed
            },
            Effect::StopXray {
                server_id: String::new()
            },
        ]
    );
    let st = d.status();
    assert_eq!(st.phase(), Phase::Stopping);
    assert_eq!(st.gate(), GateState::Disarmed);
    assert_eq!(st.last_failure(), FailureReason::FailureGateFailed);
    assert_eq!(
        fake.0.borrow().log,
        ["gate: arm failed: simulated gate failure"]
    );

    d.handle(Event::new(Kind::XrayStopped));
    assert_eq!(d.status().phase(), Phase::Idle);
    assert_eq!(d.status().last_end(), SessionEnd::CouldNotReach);
}

#[test]
fn a_filter_that_cannot_be_removed_is_logged_and_nothing_else() {
    let (fake, mut d) = up();
    fake.0.borrow_mut().disarm_fails = true;
    // Turning the kill switch off while Up removes the filters.
    let mut next = two_servers();
    next.version = 2;
    next.settings.as_mut().unwrap().kill_switch = false;
    d.set_config(next).unwrap();
    assert_eq!(d.status().phase(), Phase::Up, "the session must go on");
    assert_eq!(
        fake.0.borrow().log,
        ["gate: disarm failed: simulated removal failure"]
    );
}

#[test]
fn a_verification_that_reports_late_is_dropped() {
    let (fake, mut d) = setup();
    connect(&mut d);
    d.handle(Event::new(Kind::XrayStarted));
    let old = fake.0.borrow().verify_tickets[0];
    send(&mut d, command::Kind::Cancel(Empty {})).unwrap();
    d.handle(Event::new(Kind::XrayStopped));
    connect(&mut d);
    d.handle(Event::new(Kind::XrayStarted));

    d.verify_finished(
        old,
        Ok(Verified {
            egress: "192.0.2.1".parse().unwrap(),
            latency_ms: 1,
        }),
    );
    assert_eq!(
        d.status().phase(),
        Phase::Verifying,
        "the old answer counted"
    );
    d.verify_finished(old, Err(FailureReason::FailureTcpTimeout));
    assert_eq!(d.status().phase(), Phase::Verifying);
}

#[test]
fn latency_is_measured_only_while_up_and_only_for_that_session() {
    let (_, d) = setup();
    assert!(
        d.latency_probe().is_none(),
        "it would reach a server nobody is using"
    );

    let (fake, mut d) = up();
    for ms in [140, 95, 0, 77] {
        let probe = d.latency_probe().unwrap();
        assert_eq!(probe.server.id, "SRV-01");
        d.latency_measured(&probe, ms);
        assert_eq!(d.status().latency_ms, ms);
    }
    let late = d.latency_probe().unwrap();
    send(&mut d, command::Kind::Disconnect(Empty {})).unwrap();
    d.handle(Event::new(Kind::XrayStopped));
    d.latency_measured(&late, 500);
    assert_eq!(d.status().latency_ms, 0);

    // Not even when the next session is Up on the same server.
    fake.0.borrow_mut().now_ms = 60_000;
    connect(&mut d);
    d.handle(Event::new(Kind::XrayStarted));
    let ticket = *fake.0.borrow().verify_tickets.last().unwrap();
    d.verify_finished(
        ticket,
        Ok(Verified {
            egress: "192.0.2.1".parse().unwrap(),
            latency_ms: 42,
        }),
    );
    d.latency_measured(&late, 500);
    assert_eq!(d.status().latency_ms, 42);
}

#[test]
fn traffic_is_counted_into_the_quota_while_up() {
    let (fake, mut d) = up();
    fake.0.borrow_mut().sample = Some((1000, 200));
    d.sample_stats();
    fake.0.borrow_mut().sample = Some((0, 0));
    d.sample_stats();
    fake.0.borrow_mut().sample = Some((5, 5));
    d.sample_stats();
    // A server without a plan counts what it sends, as VPS billing does.
    assert_eq!(fake.0.borrow().quotas, [200, 205]);

    send(&mut d, command::Kind::Disconnect(Empty {})).unwrap();
    d.handle(Event::new(Kind::XrayStopped));
    d.sample_stats();
    assert_eq!(
        fake.0.borrow().resets,
        1,
        "the next session starts from zero"
    );
}

#[test]
fn the_system_taking_the_vpn_away_ends_the_session() {
    let (fake, mut d) = up();
    d.force_session_end(SessionEnd::VpnRevoked);
    let st = d.status();
    assert_eq!(st.phase(), Phase::Idle);
    assert_eq!(st.gate(), GateState::Disarmed);
    assert_eq!(st.last_end(), SessionEnd::VpnRevoked);
    assert_eq!(fake.0.borrow().saved, Saved::default());
    let calls = fake.take();
    assert!(calls.contains(&Effect::StopXray {
        server_id: String::new()
    }));
    assert!(calls.contains(&Effect::SetGate {
        gate: GateState::Disarmed
    }));
}

#[test]
fn a_change_says_when_it_applies() {
    let base = Config {
        settings: Some(Settings {
            allow_local_network: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let with = |change: fn(&mut Settings)| {
        let mut cfg = base.clone();
        change(cfg.settings.as_mut().unwrap());
        diff(&base, &cfg)
    };
    let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(with(|_| {}), (names(&[]), names(&[])));
    assert_eq!(
        with(|s| s.kill_switch = true),
        (names(&["kill_switch"]), names(&[]))
    );
    assert_eq!(
        with(|s| s.previous_core_off = true),
        (names(&["update_rules"]), names(&[]))
    );
    assert_eq!(
        with(|s| s.custom_dns = "9.9.9.9".into()),
        (names(&[]), names(&["dns"]))
    );
}
