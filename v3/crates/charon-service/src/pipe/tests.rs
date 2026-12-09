use super::*;
use charon_core::proto::{Hello, Phase, command};
use std::collections::VecDeque;
use std::sync::Condvar;

const READ_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct ChanState {
    data: VecDeque<u8>,
    closed: bool,
    stalled: bool,
}

#[derive(Default)]
struct Chan {
    state: Mutex<ChanState>,
    cv: Condvar,
}

/// An in memory duplex connection: what one end writes, the other reads.
struct MemConn {
    rx: Arc<Chan>,
    tx: Arc<Chan>,
}

fn pair() -> (MemConn, MemConn) {
    let (a, b) = (Arc::new(Chan::default()), Arc::new(Chan::default()));
    (
        MemConn {
            rx: a.clone(),
            tx: b.clone(),
        },
        MemConn { rx: b, tx: a },
    )
}

impl Conn for MemConn {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut st = lock(&self.rx.state);
        loop {
            if !st.data.is_empty() {
                let n = buf.len().min(st.data.len());
                for (i, b) in st.data.drain(..n).enumerate() {
                    buf[i] = b;
                }
                return Ok(n);
            }
            if st.closed {
                return Ok(0);
            }
            let (g, t) = self.rx.cv.wait_timeout(st, READ_LIMIT).unwrap();
            st = g;
            if t.timed_out() {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
    }

    fn write_all(&self, buf: &[u8]) -> io::Result<()> {
        let mut st = lock(&self.tx.state);
        while st.stalled && !st.closed {
            st = self.tx.cv.wait(st).unwrap();
        }
        if st.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        st.data.extend(buf);
        self.tx.cv.notify_all();
        Ok(())
    }

    fn close(&self) {
        for c in [&self.rx, &self.tx] {
            lock(&c.state).closed = true;
            c.cv.notify_all();
        }
    }
}

/// The UI side of a connection.
struct Ui {
    conn: MemConn,
    next_id: u64,
}

impl Ui {
    fn send(&mut self, payload: Payload) -> u64 {
        self.next_id += 1;
        let env = Envelope {
            protocol_version: 1,
            request_id: self.next_id,
            payload: Some(payload),
        };
        ipc::write(&mut Io(&self.conn), &env).unwrap();
        self.next_id
    }

    fn recv(&mut self) -> io::Result<Envelope> {
        ipc::read(&mut Io(&self.conn))
    }

    fn hello_with(&mut self, min: u32, max: u32) -> Envelope {
        self.send(Payload::Hello(Hello {
            min_protocol_version: min,
            max_protocol_version: max,
            ..Default::default()
        }));
        self.recv().unwrap()
    }

    fn hello(&mut self) -> Envelope {
        self.hello_with(1, 1)
    }

    /// Sends a command; returns its response and the events that came before it.
    fn call_events(&mut self, kind: Cmd) -> (Response, Vec<event::Kind>) {
        let id = self.send(Payload::Command(Command { kind: Some(kind) }));
        let mut events = vec![];
        loop {
            let env = self.recv().unwrap();
            match env.payload {
                Some(Payload::Response(r)) => {
                    assert_eq!(env.request_id, id, "the response echoes the request id");
                    return (r, events);
                }
                Some(Payload::Event(Event { kind: Some(k) })) => events.push(k),
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    fn call(&mut self, kind: Cmd) -> Response {
        self.call_events(kind).0
    }

    fn event(&mut self) -> event::Kind {
        match self.recv().unwrap().payload {
            Some(Payload::Event(Event { kind: Some(k) })) => k,
            other => panic!("expected an event, got {other:?}"),
        }
    }

    fn closed(&mut self) -> bool {
        matches!(self.recv(), Err(e) if e.kind() == io::ErrorKind::UnexpectedEof)
    }
}

#[derive(Default)]
struct FakeHandler {
    seen: Mutex<Vec<Command>>,
}

impl Handler for FakeHandler {
    fn hello(&self) -> HelloInfo {
        HelloInfo {
            service_version: "9.9.9".into(),
            xray_version: "26.0.0".into(),
            config_version: 42,
            status: Status {
                phase: Phase::Up as i32,
                ..Default::default()
            },
        }
    }

    fn command(&self, cmd: Command) -> Response {
        let denied = matches!(cmd.kind, Some(Cmd::Disconnect(_)));
        lock(&self.seen).push(cmd);
        if denied {
            err_response(ErrorCode::ErrorNotAllowedInState, "error.denied")
        } else {
            ack()
        }
    }
}

struct Rig {
    server: Server,
    handler: Arc<FakeHandler>,
    core: Arc<Ring>,
    access: Arc<Ring>,
}

impl Rig {
    fn new() -> Self {
        Self::with(Options {
            ping_every: Duration::from_secs(60),
            ..Default::default()
        })
    }

    fn with(opts: Options) -> Self {
        let handler = Arc::new(FakeHandler::default());
        let core = Arc::new(Ring::new(LogSource::CharonCore));
        let access = Arc::new(Ring::new(LogSource::XrayAccess));
        let server = Server::new(
            handler.clone(),
            Rings {
                core: Some(core.clone()),
                access: Some(access.clone()),
            },
            opts,
        );
        Self {
            server,
            handler,
            core,
            access,
        }
    }

    /// A UI that has said hello.
    fn ui(&self) -> Ui {
        let mut ui = self.raw();
        let ack = ui.hello();
        assert!(matches!(ack.payload, Some(Payload::HelloAck(_))));
        ui
    }

    fn raw(&self) -> Ui {
        let (a, b) = pair();
        self.server.serve_conn(Arc::new(b));
        Ui {
            conn: a,
            next_id: 0,
        }
    }

    fn wait_clients(&self, n: usize) {
        for _ in 0..500 {
            if self.server.client_count() == n {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("clients: {} want {n}", self.server.client_count());
    }
}

fn subscribe(topics: &[Topic], source: LogSource, min: LogLevel) -> Cmd {
    Cmd::Subscribe(Subscription {
        topics: topics.iter().map(|t| *t as i32).collect(),
        log_source: source as i32,
        min_level: min as i32,
    })
}

const INFO: i32 = LogLevel::Info as i32;
const WARN: i32 = LogLevel::Warn as i32;

#[test]
fn hello_is_answered_with_versions_and_the_current_status() {
    let rig = Rig::new();
    let mut ui = rig.raw();
    let env = ui.hello();
    assert_eq!(env.request_id, 1);
    assert_eq!(env.protocol_version, 1);
    let Some(Payload::HelloAck(a)) = env.payload else {
        panic!("no ack")
    };
    assert_eq!(a.protocol_version, 1);
    assert_eq!(a.service_version, "9.9.9");
    assert_eq!(a.xray_version, "26.0.0");
    assert_eq!(a.config_version, 42);
    assert_eq!(a.status.unwrap().phase, Phase::Up as i32);
    assert!(a.error.is_none());
}

#[test]
fn a_client_that_speaks_only_newer_protocols_is_told_ours_and_dropped() {
    let rig = Rig::new();
    let mut ui = rig.raw();
    let env = ui.hello_with(2, 3);
    let Some(Payload::HelloAck(a)) = env.payload else {
        panic!("no ack")
    };
    assert_eq!(a.protocol_version, MAX_PROTOCOL);
    let e = a.error.unwrap();
    assert_eq!(e.code, ErrorCode::ErrorUnsupported as i32);
    assert_eq!(e.message_key, "error.protocol_no_overlap");
    assert!(ui.closed());
    // An older client range that includes ours is fine.
    assert_eq!(rig.raw().hello_with(0, 5).protocol_version, 1);
}

#[test]
fn anything_but_hello_first_ends_the_connection() {
    let rig = Rig::new();
    let mut ui = rig.raw();
    ui.send(Payload::Command(Command {
        kind: Some(Cmd::Connect(Empty {})),
    }));
    assert!(ui.closed());
    assert!(lock(&rig.handler.seen).is_empty());
}

#[test]
fn commands_reach_the_handler_and_each_response_echoes_its_request_id() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    assert!(matches!(
        ui.call(Cmd::Connect(Empty {})).kind,
        Some(response::Kind::Ack(_))
    ));
    let Some(response::Kind::Error(e)) = ui.call(Cmd::Disconnect(Empty {})).kind else {
        panic!("want the handler's error")
    };
    assert_eq!(e.message_key, "error.denied");
    assert_eq!(lock(&rig.handler.seen).len(), 2);
}

#[test]
fn subscribing_is_the_servers_business_not_the_handlers() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    ui.call(subscribe(
        &[Topic::Throughput],
        LogSource::Unspecified,
        LogLevel::Unspecified,
    ));
    ui.call(Cmd::Unsubscribe(Subscription::default()));
    assert!(lock(&rig.handler.seen).is_empty());
}

#[test]
fn a_reply_that_is_not_a_command_ends_the_connection() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    ui.send(Payload::Hello(Hello::default()));
    assert!(ui.closed());
}

#[test]
fn events_reach_every_client_and_throughput_only_those_that_asked() {
    let rig = Rig::new();
    let (mut a, mut b) = (rig.ui(), rig.ui());
    a.call(subscribe(
        &[Topic::Throughput],
        LogSource::Unspecified,
        LogLevel::Unspecified,
    ));

    rig.server.throughput(&Throughput {
        down_bps: 5,
        ..Default::default()
    });
    rig.server.status(&Status {
        phase: Phase::Starting as i32,
        ..Default::default()
    });
    rig.server.notice(&Notice::default());

    // a sees throughput first, then the status; b never sees throughput.
    assert!(matches!(a.event(), event::Kind::Throughput(t) if t.down_bps == 5));
    assert!(matches!(a.event(), event::Kind::StatusChanged(_)));
    assert!(
        matches!(b.event(), event::Kind::StatusChanged(s) if s.phase == Phase::Starting as i32)
    );
    assert!(matches!(b.event(), event::Kind::Notice(_)));

    a.call(Cmd::Unsubscribe(Subscription {
        topics: vec![Topic::Throughput as i32],
        ..Default::default()
    }));
    rig.server.throughput(&Throughput::default());
    rig.server.quota(&Quota::default());
    assert!(
        matches!(a.event(), event::Kind::QuotaChanged(_)),
        "no throughput after unsubscribe"
    );
}

#[test]
fn events_carry_the_protocol_the_client_chose() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    rig.server.notice(&Notice::default());
    assert_eq!(ui.recv().unwrap().protocol_version, 1);
}

#[test]
fn a_third_client_is_refused_until_one_leaves() {
    let rig = Rig::new();
    let (a, _b) = (rig.ui(), rig.ui());
    let mut c = rig.raw();
    assert!(c.closed(), "refused without a word");

    a.conn.close();
    rig.wait_clients(1);
    assert_eq!(rig.raw().hello().protocol_version, 1);
}

#[test]
fn too_many_commands_get_busy_and_the_connection_stays_open() {
    let rig = Rig::with(Options {
        ping_every: Duration::from_secs(60),
        rate_per_sec: 0.0001,
        rate_burst: 2.0,
    });
    let mut ui = rig.ui();
    for _ in 0..2 {
        assert!(matches!(
            ui.call(Cmd::Connect(Empty {})).kind,
            Some(response::Kind::Ack(_))
        ));
    }
    for _ in 0..2 {
        let Some(response::Kind::Error(e)) = ui.call(Cmd::Connect(Empty {})).kind else {
            panic!("want busy")
        };
        assert_eq!(e.code, ErrorCode::ErrorBusy as i32);
        assert_eq!(e.message_key, "error.rate_limited");
    }
    assert_eq!(
        lock(&rig.handler.seen).len(),
        2,
        "limited commands never reach the handler"
    );
}

#[test]
fn the_log_history_comes_first_then_live_lines_at_or_above_the_level() {
    let rig = Rig::new();
    rig.core.append(INFO, "old info", 1);
    rig.core.append(WARN, "old warn", 2);
    let mut ui = rig.ui();
    let (_, mut before) = ui.call_events(subscribe(
        &[Topic::Logs],
        LogSource::CharonCore,
        LogLevel::Warn,
    ));
    assert_eq!(before.len(), 1, "the history comes before the response");
    let event::Kind::Logs(history) = before.remove(0) else {
        panic!("want history")
    };
    assert_eq!(history.source, LogSource::CharonCore as i32);
    assert_eq!(history.lines.len(), 1);
    assert_eq!(history.lines[0].text, "old warn");

    rig.core.append(INFO, "live info", 3);
    rig.core.append(WARN, "live warn", 4);
    rig.access.append(WARN, "other source", 5);
    let event::Kind::Logs(live) = ui.event() else {
        panic!("want live")
    };
    assert_eq!(live.lines.len(), 1);
    assert_eq!(live.lines[0].text, "live warn");
}

#[test]
fn the_access_log_and_the_core_log_are_separate_and_default_is_core() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    ui.call(subscribe(
        &[Topic::Logs],
        LogSource::XrayAccess,
        LogLevel::Unspecified,
    ));
    ui.call(subscribe(
        &[Topic::Logs],
        LogSource::Unspecified,
        LogLevel::Unspecified,
    ));
    rig.access.append(INFO, "a", 1);
    rig.core.append(INFO, "c", 2);
    let mut got = vec![];
    for _ in 0..2 {
        let event::Kind::Logs(b) = ui.event() else {
            panic!("want logs")
        };
        got.push((b.source, b.lines[0].text.clone()));
    }
    got.sort();
    assert_eq!(
        got,
        [
            (LogSource::XrayAccess as i32, "a".to_string()),
            (LogSource::CharonCore as i32, "c".to_string())
        ]
    );
}

#[test]
fn after_unsubscribing_no_more_log_lines_arrive() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    ui.call(subscribe(
        &[Topic::Logs],
        LogSource::CharonCore,
        LogLevel::Unspecified,
    ));
    ui.call(Cmd::Unsubscribe(Subscription {
        topics: vec![Topic::Logs as i32],
        log_source: LogSource::Unspecified as i32,
        ..Default::default()
    }));
    rig.core.append(INFO, "late", 1);
    rig.server.notice(&Notice::default());
    assert!(
        matches!(ui.event(), event::Kind::Notice(_)),
        "the notice is the next thing"
    );
}

#[test]
fn an_idle_connection_gets_a_ping() {
    let rig = Rig::with(Options {
        ping_every: Duration::from_millis(30),
        ..Default::default()
    });
    let mut ui = rig.ui();
    assert!(matches!(ui.event(), event::Kind::Ping(_)));
    assert!(matches!(ui.event(), event::Kind::Ping(_)));
}

#[test]
fn a_client_that_stops_reading_never_holds_up_the_service() {
    let rig = Rig::new();
    let ui = rig.ui();
    let mut other = rig.ui();
    // The server's writes to `ui` now block, as if the window were frozen.
    lock(&ui.conn.rx.state).stalled = true;

    let t = Instant::now();
    for i in 0..500 {
        rig.server.status(&Status {
            attempt: i,
            ..Default::default()
        });
    }
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "broadcast waited for a stuck client"
    );

    // The other client still gets events, and close() frees the stuck one.
    assert!(matches!(other.event(), event::Kind::StatusChanged(_)));
    rig.server.close();
    rig.wait_clients(0);
}

#[test]
fn a_client_that_disconnects_is_forgotten_and_its_connection_closed() {
    let rig = Rig::new();
    let mut ui = rig.ui();
    ui.call(subscribe(
        &[Topic::Logs],
        LogSource::CharonCore,
        LogLevel::Unspecified,
    ));
    ui.conn.close();
    rig.wait_clients(0);
    // Nothing is left subscribed, so appending is harmless and cheap.
    rig.core.append(INFO, "x", 1);
}

#[test]
fn close_disconnects_everyone_and_refuses_new_clients() {
    let rig = Rig::new();
    let mut a = rig.ui();
    rig.server.close();
    assert!(a.closed());
    let mut late = rig.raw();
    assert!(late.closed());
}

#[test]
fn a_panic_in_the_handler_frees_the_slot() {
    struct Boom;
    impl Handler for Boom {
        fn hello(&self) -> HelloInfo {
            FakeHandler::default().hello()
        }
        fn command(&self, _: Command) -> Response {
            panic!("handler bug");
        }
    }
    let server = Server::new(Arc::new(Boom), Rings::default(), Options::default());
    let (a, b) = pair();
    server.serve_conn(Arc::new(b));
    let mut ui = Ui {
        conn: a,
        next_id: 0,
    };
    ui.hello();
    ui.send(Payload::Command(Command {
        kind: Some(command::Kind::Connect(Empty {})),
    }));
    assert!(ui.closed());
    for _ in 0..500 {
        if server.client_count() == 0 {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the client of a panicked handler stayed registered");
}
