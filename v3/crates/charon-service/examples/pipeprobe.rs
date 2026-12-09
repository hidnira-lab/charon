//! A small client of `\\.\pipe\charon` for the scripts that test a real install
//! (it replaces the Flutter probe of v2). Prints one line per answer.
//!
//!   pipeprobe hello           HelloAck: service and Xray versions, phase, gate
//!   pipeprobe status          the same, as the Hello status only
//!   pipeprobe config          the saved config: server ids, count (no secrets)
//!   pipeprobe connect         connect, wait for Up (or a failure), print the status
//!   pipeprobe disconnect      disconnect, wait for Idle, print the status
//!   pipeprobe killswitch on|off   change the setting (the config version goes up by one)
//!   pipeprobe dns <address>|none   the custom DNS resolver of the tunnel
//!   pipeprobe check-update | rollback-core
//!   pipeprobe set-config-file <path>   a Config as JSON, sent as SetConfig
//!
//! The pipe name is CHARON_PIPE, else `\\.\pipe\charon`.

#[cfg(not(windows))]
fn main() {
    eprintln!("pipeprobe runs on Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn status_line(tag: &str, s: &charon_core::proto::Status) -> String {
    format!(
        "{tag} phase={:?} gate={:?} failure={:?} egress={} config_version={}",
        s.phase(),
        s.gate(),
        s.last_failure(),
        if s.egress_address.is_empty() {
            "none"
        } else {
            &s.egress_address
        },
        s.config_version
    )
}

#[cfg(windows)]
fn main() {
    use charon_core::ipc;
    use charon_core::proto::{
        Command, Config, Empty, Envelope, Event, Hello, Phase, command::Kind as Cmd,
        envelope::Payload, event, response,
    };
    use std::fs::OpenOptions;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map_or("hello", String::as_str);
    let name = std::env::var("CHARON_PIPE").unwrap_or_else(|_| r"\\.\pipe\charon".into());

    let mut pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&name)
        .unwrap_or_else(|e| {
            println!("PIPE_OPEN_FAILED {e}");
            std::process::exit(3);
        });
    ipc::write(
        &mut pipe,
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
    .expect("send hello");
    let ack = loop {
        if let Some(Payload::HelloAck(a)) = ipc::read(&mut pipe).expect("read hello ack").payload {
            break a;
        }
    };
    let status = ack.status.clone().unwrap_or_default();
    if matches!(what, "hello" | "status") {
        println!(
            "HELLO service={} xray={} protocol={} {}",
            ack.service_version,
            ack.xray_version,
            ack.protocol_version,
            status_line("", &status).trim_start()
        );
        return;
    }

    let mut next_id = 2;
    let mut send = |pipe: &mut std::fs::File, kind: Cmd| {
        let id = next_id;
        next_id += 1;
        ipc::write(
            pipe,
            &Envelope {
                protocol_version: 1,
                request_id: id,
                payload: Some(Payload::Command(Command { kind: Some(kind) })),
            },
        )
        .expect("send command");
        id
    };
    // Reads until the answer to `id`; every status that goes by is remembered.
    let mut last_status = status.clone();
    let mut wait_answer = |pipe: &mut std::fs::File, id: u64| loop {
        let env = ipc::read(pipe).expect("read answer");
        match env.payload {
            Some(Payload::Response(r)) if env.request_id == id => return r,
            Some(Payload::Event(Event {
                kind: Some(event::Kind::StatusChanged(s)),
            })) => {
                last_status = s;
            }
            _ => {}
        }
    };

    let kind = match what {
        "config" => Cmd::GetConfig(Empty {}),
        "connect" => Cmd::Connect(Empty {}),
        "disconnect" => Cmd::Disconnect(Empty {}),
        "check-update" => Cmd::CheckUpdate(Empty {}),
        "rollback-core" => Cmd::RollbackCore(Empty {}),
        "dns" => {
            let dns = match args.get(1).map(String::as_str) {
                Some("none") => String::new(),
                Some(a) => a.to_string(),
                None => {
                    eprintln!("usage: pipeprobe dns <address>|none");
                    std::process::exit(2);
                }
            };
            let id = send(&mut pipe, Cmd::GetConfig(Empty {}));
            let Some(response::Kind::Config(mut cfg)) = wait_answer(&mut pipe, id).kind else {
                println!("ERROR cannot read the config");
                std::process::exit(1);
            };
            cfg.settings.get_or_insert_with(Default::default).custom_dns = dns;
            cfg.version += 1;
            Cmd::SetConfig(cfg)
        }
        "killswitch" => {
            let on = match args.get(1).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => {
                    eprintln!("usage: pipeprobe killswitch on|off");
                    std::process::exit(2);
                }
            };
            let id = send(&mut pipe, Cmd::GetConfig(Empty {}));
            let Some(response::Kind::Config(mut cfg)) = wait_answer(&mut pipe, id).kind else {
                println!("ERROR cannot read the config");
                std::process::exit(1);
            };
            cfg.settings
                .get_or_insert_with(Default::default)
                .kill_switch = on;
            cfg.version += 1;
            Cmd::SetConfig(cfg)
        }
        "set-config-file" => {
            let path = args.get(1).expect("a path");
            let raw = std::fs::read_to_string(path).expect("read the file");
            Cmd::SetConfig(serde_json::from_str::<Config>(&raw).expect("a Config as JSON"))
        }
        other => {
            eprintln!("unknown command {other}");
            std::process::exit(2);
        }
    };
    let id = send(&mut pipe, kind);
    let answer = wait_answer(&mut pipe, id);
    let accepted = matches!(answer.kind, Some(response::Kind::Ack(_)));
    match answer.kind {
        Some(response::Kind::Ack(_)) => println!("ACK"),
        Some(response::Kind::Error(e)) => println!("ERROR {:?} {}", e.code(), e.message_key),
        Some(response::Kind::Config(c)) => {
            let ids: Vec<&str> = c.servers.iter().map(|s| s.id.as_str()).collect();
            println!(
                "CONFIG version={} servers={} ids={}",
                c.version,
                c.servers.len(),
                ids.join(",")
            );
        }
        Some(response::Kind::UpdateState(u)) => println!(
            "UPDATE kind={:?} stage={:?} current={} new={} failure={}",
            u.kind(),
            u.stage(),
            u.current_version,
            u.new_version,
            u.failure_key
        ),
        Some(response::Kind::Diagnostics(d)) => println!("DIAGNOSTICS {} bytes", d.len()),
        None => println!("EMPTY"),
    }

    // A connect ends at Up, or back at Idle/Blocked with a reason; a disconnect at Idle.
    let wanted: &[Phase] = match what {
        "connect" => &[Phase::Up, Phase::Idle, Phase::Blocked],
        "disconnect" => &[Phase::Idle],
        _ => return,
    };
    if !accepted {
        // Nothing was started, so there is nothing to wait for.
        println!("{}", status_line("STATUS", &last_status));
        return;
    }
    let started_idle = what == "connect" && last_status.phase() == Phase::Idle;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    // The first Idle of a connect is the state before it starts: wait for it to move.
    let mut moved = !started_idle;
    while std::time::Instant::now() < deadline {
        let phase = last_status.phase();
        if phase != Phase::Idle || what == "disconnect" {
            moved = true;
        }
        if moved && wanted.contains(&phase) {
            break;
        }
        let env = ipc::read(&mut pipe).expect("read event");
        if let Some(Payload::Event(Event {
            kind: Some(event::Kind::StatusChanged(s)),
        })) = env.payload
        {
            last_status = s;
        }
    }
    println!("{}", status_line("STATUS", &last_status));
}
