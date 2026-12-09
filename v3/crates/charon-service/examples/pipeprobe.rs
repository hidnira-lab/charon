//! A small client of `\\.\pipe\charon` for the scripts that test a real install
//! (it replaces the Flutter probe of v2). Prints one line per answer.
//!
//!   pipeprobe hello           HelloAck: service and Xray versions, phase, gate
//!   pipeprobe status          the same, as the Hello status only
//!   pipeprobe config          the saved config: server ids, count (no secrets)
//!   pipeprobe connect | disconnect | check-update | rollback-core
//!   pipeprobe set-config-file <path>   a Config as JSON, sent as SetConfig
//!
//! The pipe name is CHARON_PIPE, else `\\.\pipe\charon`.

#[cfg(not(windows))]
fn main() {
    eprintln!("pipeprobe runs on Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    use charon_core::ipc;
    use charon_core::proto::{
        Command, Config, Empty, Envelope, Hello, command::Kind as Cmd, envelope::Payload, response,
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
            "HELLO service={} xray={} protocol={} phase={:?} gate={:?} config_version={}",
            ack.service_version,
            ack.xray_version,
            ack.protocol_version,
            status.phase(),
            status.gate(),
            status.config_version
        );
        return;
    }

    let kind = match what {
        "config" => Cmd::GetConfig(Empty {}),
        "connect" => Cmd::Connect(Empty {}),
        "disconnect" => Cmd::Disconnect(Empty {}),
        "check-update" => Cmd::CheckUpdate(Empty {}),
        "rollback-core" => Cmd::RollbackCore(Empty {}),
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
    ipc::write(
        &mut pipe,
        &Envelope {
            protocol_version: 1,
            request_id: 2,
            payload: Some(Payload::Command(Command { kind: Some(kind) })),
        },
    )
    .expect("send command");
    let answer = loop {
        let env = ipc::read(&mut pipe).expect("read answer");
        if let (Some(Payload::Response(r)), 2) = (env.payload, env.request_id) {
            break r;
        }
    };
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
}
