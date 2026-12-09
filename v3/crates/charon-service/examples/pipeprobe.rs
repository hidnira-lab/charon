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
//!   pipeprobe set-config-file <path>   a Config as JSON, sent as SetConfig
//!   pipeprobe logs [n]        the last n lines (default 80) of the service log
//!   pipeprobe check-update    ask for a check, then say CORE and APP stage
//!   pipeprobe rollback-core   put the previous core back
//!   pipeprobe update-core     the core update of the end to end test (see below)
//!   pipeprobe update-app      the app update of the end to end test (see below)
//!
//! update-core: connect, check, wait for the background download (the agent looks
//! once a minute), Apply now with the tunnel up (it must only be queued), disconnect,
//! wait for the swap to finish. update-app: the same until the download, then Apply
//! now, disconnect, and run the staged installer the way the window would.
//! Both print `E2E ...` lines for the script.
//!
//! The pipe name is CHARON_PIPE, else `\\.\pipe\charon`.

#[cfg(not(windows))]
fn main() {
    eprintln!("pipeprobe runs on Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    probe::run();
}

#[cfg(windows)]
mod probe {
    use charon_core::ipc;
    use charon_core::proto::{
        ApplyUpdate, ApplyWhen, Command, Config, Empty, Envelope, Event, Hello, HelloAck,
        LogSource, Phase, Response, Status, Subscription, Topic, UpdateKind, UpdateStage,
        UpdateState, command::Kind as Cmd, envelope::Payload, event, response,
    };
    use std::fs::{File, OpenOptions};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    /// One connection: Hello done, commands answered one at a time.
    struct Conn {
        pipe: File,
        next: u64,
        ack: HelloAck,
    }

    impl Conn {
        fn open(name: &str) -> Conn {
            let mut pipe = OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)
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
                let env = ipc::read(&mut pipe).expect("read hello ack");
                if let Some(Payload::HelloAck(a)) = env.payload {
                    break a;
                }
            };
            Conn { pipe, next: 2, ack }
        }

        /// Sends a command and returns its id.
        fn send(&mut self, kind: Cmd) -> u64 {
            let id = self.next;
            self.next += 1;
            ipc::write(
                &mut self.pipe,
                &Envelope {
                    protocol_version: 1,
                    request_id: id,
                    payload: Some(Payload::Command(Command { kind: Some(kind) })),
                },
            )
            .expect("send command");
            id
        }

        /// Sends a command and returns its answer; events that go by are dropped.
        fn ask(&mut self, kind: Cmd) -> Response {
            let id = self.send(kind);
            loop {
                let env = ipc::read(&mut self.pipe).expect("read answer");
                if let Some(Payload::Response(r)) = env.payload
                    && env.request_id == id
                {
                    return r;
                }
            }
        }

        fn status(&self) -> Status {
            self.ack.status.clone().unwrap_or_default()
        }
    }

    /// What the service tells on a second connection: a read of a pipe cannot time
    /// out, and a blocked read would hold a write of the same handle, so a thread
    /// reads and this side waits on a channel.
    struct Events {
        rx: Receiver<Event>,
        status: Status,
        core: UpdateState,
        app: UpdateState,
        logs: Vec<String>,
    }

    impl Events {
        fn start(name: &str, logs: bool) -> Events {
            let mut c = Conn::open(name);
            let status = c.status();
            if logs {
                // Not asked: the history of the log can come before the answer, and the
                // reader below must see it.
                c.send(Cmd::Subscribe(Subscription {
                    topics: vec![Topic::Logs as i32],
                    log_source: LogSource::CharonCore as i32,
                    ..Default::default()
                }));
            }
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                while let Ok(env) = ipc::read(&mut c.pipe) {
                    if let Some(Payload::Event(e)) = env.payload
                        && tx.send(e).is_err()
                    {
                        break;
                    }
                }
            });
            Events {
                rx,
                status,
                core: UpdateState::default(),
                app: UpdateState::default(),
                logs: Vec::new(),
            }
        }

        fn fold(&mut self, e: Event) {
            match e.kind {
                Some(event::Kind::StatusChanged(s)) => self.status = s,
                Some(event::Kind::UpdateState(u)) => match u.kind() {
                    UpdateKind::Core => self.core = u,
                    UpdateKind::App => self.app = u,
                    UpdateKind::Unspecified => {}
                },
                Some(event::Kind::Logs(b)) => self.logs.extend(b.lines.into_iter().map(|l| l.text)),
                _ => {}
            }
        }

        /// Takes in events until `done` is true or `secs` have passed.
        fn until(&mut self, secs: u64, done: impl Fn(&Events) -> bool) -> bool {
            let end = Instant::now() + Duration::from_secs(secs);
            loop {
                if done(self) {
                    return true;
                }
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                match self.rx.recv_timeout(left) {
                    Ok(e) => self.fold(e),
                    Err(_) => return done(self),
                }
            }
        }

        /// Takes in whatever arrives in the next `ms` milliseconds.
        fn settle(&mut self, ms: u64) {
            self.until_time(Duration::from_millis(ms));
        }

        fn until_time(&mut self, span: Duration) {
            let end = Instant::now() + span;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return;
                }
                match self.rx.recv_timeout(left) {
                    Ok(e) => self.fold(e),
                    Err(_) => return,
                }
            }
        }

        fn state(&self, kind: UpdateKind) -> &UpdateState {
            if kind == UpdateKind::Core {
                &self.core
            } else {
                &self.app
            }
        }

        /// Waits (up to two minutes) for a phase in `wanted`. A connect starts from
        /// Idle, so it first has to see the phase move.
        fn wait_phase(&mut self, wanted: &[Phase], needs_move: bool) {
            let mut moved = !needs_move;
            let end = Instant::now() + Duration::from_secs(120);
            loop {
                let p = self.status.phase();
                if p != Phase::Idle {
                    moved = true;
                }
                if moved && wanted.contains(&p) {
                    return;
                }
                let left = end.saturating_duration_since(Instant::now());
                match self.rx.recv_timeout(left) {
                    Ok(e) => self.fold(e),
                    Err(_) => return,
                }
            }
        }
    }

    fn status_line(tag: &str, s: &Status) -> String {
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

    fn update_line(tag: &str, u: &UpdateState) -> String {
        format!(
            "{tag} stage={:?} current={} new={} failure={}",
            u.stage(),
            u.current_version,
            u.new_version,
            u.failure_key
        )
    }

    /// Prints an answer. True when it was a plain Ack.
    fn show(r: &Response) -> bool {
        match &r.kind {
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
            Some(response::Kind::UpdateState(u)) => println!("{}", update_line("UPDATE", u)),
            Some(response::Kind::Diagnostics(d)) => println!("DIAGNOSTICS {} bytes", d.len()),
            None => println!("EMPTY"),
        }
        matches!(r.kind, Some(response::Kind::Ack(_)))
    }

    /// The saved config with one setting changed and the version put up by one.
    fn changed_config(cmd: &mut Conn, change: impl FnOnce(&mut Config)) -> Cmd {
        let Some(response::Kind::Config(mut cfg)) = cmd.ask(Cmd::GetConfig(Empty {})).kind else {
            println!("ERROR cannot read the config");
            std::process::exit(1);
        };
        change(&mut cfg);
        cfg.version += 1;
        Cmd::SetConfig(cfg)
    }

    fn usage(text: &str) -> ! {
        eprintln!("usage: pipeprobe {text}");
        std::process::exit(2);
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let what = args.first().map_or("hello", String::as_str);
        let name = std::env::var("CHARON_PIPE").unwrap_or_else(|_| r"\\.\pipe\charon".into());
        let mut cmd = Conn::open(&name);

        match what {
            "hello" | "status" => {
                let ack = &cmd.ack;
                println!(
                    "HELLO service={} xray={} protocol={} {}",
                    ack.service_version,
                    ack.xray_version,
                    ack.protocol_version,
                    status_line("", &cmd.status()).trim_start()
                );
            }
            "config" => {
                show(&cmd.ask(Cmd::GetConfig(Empty {})));
            }
            "connect" | "disconnect" => {
                let mut ev = Events::start(&name, false);
                let connect = what == "connect";
                let kind = if connect {
                    Cmd::Connect(Empty {})
                } else {
                    Cmd::Disconnect(Empty {})
                };
                // Nothing was started when the command is refused: nothing to wait for.
                if show(&cmd.ask(kind)) {
                    let wanted: &[Phase] = if connect {
                        &[Phase::Up, Phase::Idle, Phase::Blocked]
                    } else {
                        &[Phase::Idle]
                    };
                    ev.wait_phase(wanted, connect);
                }
                println!("{}", status_line("STATUS", &ev.status));
            }
            "dns" => {
                let dns = match args.get(1).map(String::as_str) {
                    Some("none") => String::new(),
                    Some(a) => a.to_owned(),
                    None => usage("dns <address>|none"),
                };
                let set = changed_config(&mut cmd, |c| {
                    c.settings.get_or_insert_with(Default::default).custom_dns = dns;
                });
                show(&cmd.ask(set));
            }
            "killswitch" => {
                let on = match args.get(1).map(String::as_str) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => usage("killswitch on|off"),
                };
                let set = changed_config(&mut cmd, |c| {
                    c.settings.get_or_insert_with(Default::default).kill_switch = on;
                });
                show(&cmd.ask(set));
            }
            "set-config-file" => {
                let path = args
                    .get(1)
                    .unwrap_or_else(|| usage("set-config-file <path>"));
                let raw = std::fs::read_to_string(path).expect("read the file");
                let cfg = serde_json::from_str::<Config>(&raw).expect("a Config as JSON");
                show(&cmd.ask(Cmd::SetConfig(cfg)));
            }
            "logs" => {
                let n: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(80);
                let mut ev = Events::start(&name, true);
                // The history of the log comes right after the subscription.
                ev.settle(2000);
                let from = ev.logs.len().saturating_sub(n);
                for line in &ev.logs[from..] {
                    println!("LOG {line}");
                }
            }
            "check-update" => {
                let mut ev = Events::start(&name, false);
                let r = cmd.ask(Cmd::CheckUpdate(Empty {}));
                if let Some(response::Kind::Error(e)) = &r.kind {
                    println!("ERROR {:?} {}", e.code(), e.message_key);
                }
                ev.settle(1500);
                println!("{}", update_line("CORE", &ev.core));
                println!("{}", update_line("APP", &ev.app));
            }
            "rollback-core" => match cmd.ask(Cmd::RollbackCore(Empty {})).kind {
                Some(response::Kind::UpdateState(u)) => {
                    println!("{}", update_line("E2E rollback", &u))
                }
                Some(response::Kind::Error(e)) => println!("E2E rollback ERROR {}", e.message_key),
                _ => println!("E2E rollback EMPTY"),
            },
            "update-core" => update_flow(&mut cmd, &name, UpdateKind::Core),
            "update-app" => update_flow(&mut cmd, &name, UpdateKind::App),
            other => usage(&format!("unknown command {other}")),
        }
    }

    fn update_flow(cmd: &mut Conn, name: &str, kind: UpdateKind) {
        let tag = if kind == UpdateKind::Core {
            "core"
        } else {
            "app"
        };
        let mut ev = Events::start(name, false);

        cmd.ask(Cmd::Connect(Empty {}));
        ev.wait_phase(&[Phase::Up, Phase::Idle, Phase::Blocked], true);
        let up = ev.status.phase() == Phase::Up;
        println!("E2E up={}", if up { "True" } else { "False" });
        if !up {
            println!("{}", status_line("STATUS", &ev.status));
            return;
        }

        let r = cmd.ask(Cmd::CheckUpdate(Empty {}));
        if let Some(response::Kind::Error(e)) = &r.kind {
            println!("E2E check ERROR {}", e.message_key);
        }
        // What the check put out first, so a stage from before it is not taken for the new one.
        ev.settle(1500);
        ev.until(150, |e| e.state(kind).stage() == UpdateStage::UpdateReady);
        println!(
            "{}",
            update_line(&format!("E2E {tag}-before-apply"), ev.state(kind))
        );

        let apply = cmd.ask(Cmd::ApplyUpdate(ApplyUpdate {
            kind: kind as i32,
            when: ApplyWhen::ApplyNow as i32,
        }));
        let applied = match apply.kind {
            Some(response::Kind::UpdateState(u)) => u,
            Some(response::Kind::Error(e)) => {
                println!("E2E apply ERROR {}", e.message_key);
                return;
            }
            _ => return,
        };

        if kind == UpdateKind::Core {
            println!("{}", update_line("E2E apply-while-up", &applied));
            // The swap waits for the tunnel to be idle, then runs by itself.
            cmd.ask(Cmd::Disconnect(Empty {}));
            ev.wait_phase(&[Phase::Idle], false);
            ev.until(150, |e| {
                matches!(
                    e.core.stage(),
                    UpdateStage::UpdateUpdated
                        | UpdateStage::UpdateRolledBack
                        | UpdateStage::UpdateCannotCheck
                )
            });
            println!("{}", update_line("E2E core-end", &ev.core));
            return;
        }

        println!("{}", update_line("E2E apply-app", &applied));
        let staging = std::path::PathBuf::from(
            std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".into()),
        )
        .join("Charon")
        .join("staging");
        let installer = std::path::Path::new(&applied.staged_installer);
        let inside = installer.parent().is_some_and(|d| {
            d.to_string_lossy()
                .eq_ignore_ascii_case(&staging.to_string_lossy())
        });
        println!(
            "E2E installer-in-staging={}",
            if inside { "True" } else { "False" }
        );
        // The installer stops the service: the tunnel is down first.
        cmd.ask(Cmd::Disconnect(Empty {}));
        ev.wait_phase(&[Phase::Idle], false);
        let code = std::process::Command::new(installer)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .status()
            .map_or(-1, |s| s.code().unwrap_or(-1));
        println!("E2E installer exit={code}");
    }
}
