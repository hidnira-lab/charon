//! The IPC server between the UI and the service: hello and protocol choice,
//! a limit on clients, a rate limit, commands in, events out, and log
//! subscriptions. Ported from `v2/platform/windows/pipe`.
//!
//! It talks to a [`Conn`], not to a named pipe, so all of it is tested without
//! Windows. The named pipe itself is in `win`.
//!
//! Commands go to a [`Handler`]. It runs on the thread of the client that sent
//! the command, so the handler must serialize them itself (the service forwards
//! them to the one thread that owns the driver).

use charon_core::ipc;
use charon_core::logbuf::{Ring, Subscriber};
use charon_core::proto::{
    Command, ConfigResult, Empty, Envelope, Error, ErrorCode, Event, HelloAck, LogBatch, LogLevel,
    LogSource, Notice, Quota, Response, Status, Subscription, Throughput, Topic, UpdateState,
    command::Kind as Cmd, envelope::Payload, event, response,
};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
pub mod win;

#[cfg(test)]
mod tests;

pub const MIN_PROTOCOL: u32 = 1;
pub const MAX_PROTOCOL: u32 = 1;
/// The UI and one diagnostic or test tool (IPC contract section 3).
pub const MAX_CLIENTS: usize = 2;

/// One accepted connection. Read and write may be called from two threads at
/// the same time (a blocked read must not hold up a write), and `close` must
/// make a blocked read return.
pub trait Conn: Send + Sync + 'static {
    fn read(&self, buf: &mut [u8]) -> io::Result<usize>;
    fn write_all(&self, buf: &[u8]) -> io::Result<()>;
    fn close(&self);
}

struct Io<'a>(&'a dyn Conn);

impl Read for Io<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Io<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write_all(buf)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What the HelloAck tells the UI.
pub struct HelloInfo {
    pub service_version: String,
    pub xray_version: String,
    pub config_version: u64,
    pub status: Status,
}

/// Everything a client can ask except subscribing, which the server handles.
pub trait Handler: Send + Sync + 'static {
    fn hello(&self) -> HelloInfo;
    fn command(&self, cmd: Command) -> Response;
}

#[derive(Default, Clone)]
pub struct Rings {
    pub core: Option<Arc<Ring>>,
    pub access: Option<Arc<Ring>>,
}

#[derive(Clone, Copy)]
pub struct Options {
    pub ping_every: Duration,
    pub rate_per_sec: f64,
    pub rate_burst: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ping_every: Duration::from_secs(5),
            rate_per_sec: 30.0,
            rate_burst: 50.0,
        }
    }
}

enum Out {
    Env(Box<Envelope>),
    /// Something may be waiting in a log subscription.
    Wake,
}

#[derive(Default)]
struct Subs {
    core: Option<Arc<Subscriber>>,
    access: Option<Arc<Subscriber>>,
}

struct Client {
    conn: Arc<dyn Conn>,
    proto: AtomicU32,
    out: SyncSender<Out>,
    want_throughput: AtomicBool,
    subs: Mutex<Subs>,
    done: AtomicBool,
}

struct State {
    clients: Vec<Arc<Client>>,
    closed: bool,
}

struct Shared {
    handler: Arc<dyn Handler>,
    rings: Rings,
    opts: Options,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Cheap to clone; every clone is the same server.
#[derive(Clone)]
pub struct Server(Arc<Shared>);

impl Server {
    pub fn new(handler: Arc<dyn Handler>, rings: Rings, opts: Options) -> Self {
        Self(Arc::new(Shared {
            handler,
            rings,
            opts,
            state: Mutex::new(State {
                clients: vec![],
                closed: false,
            }),
        }))
    }

    /// Serves one accepted connection on its own thread.
    pub fn serve_conn(&self, conn: Arc<dyn Conn>) {
        let shared = self.0.clone();
        thread::Builder::new()
            .name("charon-ipc-client".into())
            .spawn(move || handle_conn(shared, conn))
            .expect("spawn ipc client thread");
    }

    /// Disconnects every client and refuses new ones.
    pub fn close(&self) {
        let list = {
            let mut st = lock(&self.0.state);
            st.closed = true;
            st.clients.clone()
        };
        for c in list {
            c.conn.close();
        }
    }

    pub fn status(&self, s: &Status) {
        self.event(event::Kind::StatusChanged(s.clone()), false);
    }
    pub fn notice(&self, n: &Notice) {
        self.event(event::Kind::Notice(n.clone()), false);
    }
    pub fn quota(&self, q: &Quota) {
        self.event(event::Kind::QuotaChanged(q.clone()), false);
    }
    pub fn config_result(&self, r: &ConfigResult) {
        self.event(event::Kind::ConfigResult(r.clone()), false);
    }
    pub fn update_state(&self, u: &UpdateState) {
        self.event(event::Kind::UpdateState(u.clone()), false);
    }
    /// Only to clients that subscribed to the throughput topic.
    pub fn throughput(&self, t: &Throughput) {
        self.event(event::Kind::Throughput(*t), true);
    }

    fn event(&self, kind: event::Kind, throughput_only: bool) {
        let env = Envelope {
            payload: Some(Payload::Event(Event { kind: Some(kind) })),
            ..Default::default()
        };
        for c in lock(&self.0.state).clients.iter() {
            if throughput_only && !c.want_throughput.load(Ordering::Relaxed) {
                continue;
            }
            c.send(env.clone());
        }
    }

    #[cfg(test)]
    fn client_count(&self) -> usize {
        lock(&self.0.state).clients.len()
    }
}

impl Client {
    /// Never blocks: a UI that does not keep up loses events.
    fn send(&self, env: Envelope) {
        let _ = self.out.try_send(Out::Env(Box::new(env)));
    }

    fn proto(&self) -> u32 {
        self.proto.load(Ordering::Relaxed)
    }

    fn ring<'a>(&self, rings: &'a Rings, access: bool) -> Option<&'a Arc<Ring>> {
        if access { &rings.access } else { &rings.core }.as_ref()
    }

    fn apply_subscribe(&self, rings: &Rings, sub: &Subscription) {
        if sub.topics.contains(&(Topic::Throughput as i32)) {
            self.want_throughput.store(true, Ordering::Relaxed);
        }
        if !sub.topics.contains(&(Topic::Logs as i32)) {
            return;
        }
        let min = if sub.min_level == LogLevel::Unspecified as i32 {
            LogLevel::Info as i32
        } else {
            sub.min_level
        };
        let access = sub.log_source == LogSource::XrayAccess as i32;
        let Some(ring) = self.ring(rings, access) else {
            return;
        };
        let mut subs = lock(&self.subs);
        let slot = if access {
            &mut subs.access
        } else {
            &mut subs.core
        };
        if let Some(old) = slot.take() {
            ring.unsubscribe(&old);
        }
        let tx = self.out.clone();
        let (new, history) = ring.subscribe_with_history(
            min,
            0,
            Box::new(move || {
                let _ = tx.try_send(Out::Wake);
            }),
        );
        *slot = Some(new);
        if !history.is_empty() {
            let source = if access {
                LogSource::XrayAccess
            } else {
                LogSource::CharonCore
            };
            self.send(event_env(event::Kind::Logs(LogBatch {
                source: source as i32,
                lines: history,
                dropped: 0,
            })));
        }
    }

    fn apply_unsubscribe(&self, rings: &Rings, sub: &Subscription) {
        if sub.topics.contains(&(Topic::Throughput as i32)) {
            self.want_throughput.store(false, Ordering::Relaxed);
        }
        if !sub.topics.contains(&(Topic::Logs as i32)) {
            return;
        }
        let mut subs = lock(&self.subs);
        let (access, core) = match sub.log_source {
            s if s == LogSource::XrayAccess as i32 => (true, false),
            s if s == LogSource::CharonCore as i32 => (false, true),
            _ => (true, true),
        };
        if access {
            detach(&mut subs.access, rings.access.as_ref());
        }
        if core {
            detach(&mut subs.core, rings.core.as_ref());
        }
    }

    fn clear_subscriptions(&self, rings: &Rings) {
        self.want_throughput.store(false, Ordering::Relaxed);
        let mut subs = lock(&self.subs);
        detach(&mut subs.access, rings.access.as_ref());
        detach(&mut subs.core, rings.core.as_ref());
    }

    /// Sends what the log subscriptions have collected. Only the writer calls it.
    fn flush_logs(&self, io: &mut Io) -> io::Result<()> {
        let batches: Vec<LogBatch> = {
            let subs = lock(&self.subs);
            [&subs.core, &subs.access]
                .into_iter()
                .flatten()
                .filter_map(|s| s.drain())
                .collect()
        };
        for b in batches {
            self.write(io, event_env(event::Kind::Logs(b)))?;
        }
        Ok(())
    }

    fn write(&self, io: &mut Io, mut env: Envelope) -> io::Result<()> {
        if env.protocol_version == 0 {
            env.protocol_version = self.proto();
        }
        ipc::write(io, &env)
    }
}

fn detach(slot: &mut Option<Arc<Subscriber>>, ring: Option<&Arc<Ring>>) {
    if let (Some(s), Some(r)) = (slot.take(), ring) {
        r.unsubscribe(&s);
    }
}

fn event_env(kind: event::Kind) -> Envelope {
    Envelope {
        payload: Some(Payload::Event(Event { kind: Some(kind) })),
        ..Default::default()
    }
}

fn ack() -> Response {
    Response {
        kind: Some(response::Kind::Ack(Empty {})),
    }
}

fn err_response(code: ErrorCode, key: &str) -> Response {
    Response {
        kind: Some(response::Kind::Error(Error {
            code: code as i32,
            message_key: key.into(),
            ..Default::default()
        })),
    }
}

fn negotiate(min: u32, max: u32) -> Option<u32> {
    let chosen = max.min(MAX_PROTOCOL);
    (chosen >= min.max(MIN_PROTOCOL)).then_some(chosen)
}

/// Removes the client and stops its writer, however the reader ends.
struct Leave {
    shared: Arc<Shared>,
    client: Arc<Client>,
}

impl Drop for Leave {
    fn drop(&mut self) {
        self.client.clear_subscriptions(&self.shared.rings);
        lock(&self.shared.state)
            .clients
            .retain(|c| !Arc::ptr_eq(c, &self.client));
        self.client.done.store(true, Ordering::SeqCst);
        let _ = self.client.out.try_send(Out::Wake);
        self.client.conn.close();
    }
}

fn handle_conn(shared: Arc<Shared>, conn: Arc<dyn Conn>) {
    let (tx, rx) = mpsc::sync_channel(64);
    let client = Arc::new(Client {
        conn: conn.clone(),
        proto: AtomicU32::new(0),
        out: tx,
        want_throughput: AtomicBool::new(false),
        subs: Mutex::new(Subs::default()),
        done: AtomicBool::new(false),
    });
    {
        let mut st = lock(&shared.state);
        if st.closed || st.clients.len() >= MAX_CLIENTS {
            drop(st);
            conn.close();
            return;
        }
        st.clients.push(client.clone());
    }
    let _leave = Leave {
        shared: shared.clone(),
        client: client.clone(),
    };
    let mut io = Io(&*conn);

    let Ok(first) = ipc::read(&mut io) else {
        return;
    };
    let Some(Payload::Hello(hello)) = first.payload else {
        return;
    };
    let Some(chosen) = negotiate(hello.min_protocol_version, hello.max_protocol_version) else {
        let _ = ipc::write(
            &mut io,
            &Envelope {
                request_id: first.request_id,
                payload: Some(Payload::HelloAck(HelloAck {
                    // The newest version this service speaks, so the UI can say
                    // "window speaks 3, service speaks 2".
                    protocol_version: MAX_PROTOCOL,
                    error: Some(Error {
                        code: ErrorCode::ErrorUnsupported as i32,
                        message_key: "error.protocol_no_overlap".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        return;
    };
    client.proto.store(chosen, Ordering::Relaxed);

    let info = shared.handler.hello();
    let ack_env = Envelope {
        protocol_version: chosen,
        request_id: first.request_id,
        payload: Some(Payload::HelloAck(HelloAck {
            protocol_version: chosen,
            service_version: info.service_version,
            xray_version: info.xray_version,
            config_version: info.config_version,
            status: Some(info.status),
            error: None,
        })),
    };
    if ipc::write(&mut io, &ack_env).is_err() {
        return;
    }

    {
        let client = client.clone();
        let conn = conn.clone();
        let ping = shared.opts.ping_every;
        thread::Builder::new()
            .name("charon-ipc-writer".into())
            .spawn(move || writer(client, conn, rx, ping))
            .expect("spawn ipc writer thread");
    }

    let mut limiter = TokenBucket::new(shared.opts.rate_per_sec, shared.opts.rate_burst);
    loop {
        let Ok(env) = ipc::read(&mut io) else {
            return;
        };
        let Some(Payload::Command(cmd)) = env.payload else {
            return;
        };
        let resp = if !limiter.allow(Instant::now()) {
            err_response(ErrorCode::ErrorBusy, "error.rate_limited")
        } else {
            match cmd.kind {
                Some(Cmd::Subscribe(s)) => {
                    client.apply_subscribe(&shared.rings, &s);
                    ack()
                }
                Some(Cmd::Unsubscribe(s)) => {
                    client.apply_unsubscribe(&shared.rings, &s);
                    ack()
                }
                _ => shared.handler.command(cmd),
            }
        };
        client.send(Envelope {
            protocol_version: chosen,
            request_id: env.request_id,
            payload: Some(Payload::Response(resp)),
        });
    }
}

/// The only thread that writes to a client after the HelloAck.
fn writer(client: Arc<Client>, conn: Arc<dyn Conn>, rx: mpsc::Receiver<Out>, ping_every: Duration) {
    let mut io = Io(&*conn);
    loop {
        let item = rx.recv_timeout(ping_every);
        if client.done.load(Ordering::SeqCst) {
            break;
        }
        let sent = match item {
            Ok(Out::Env(env)) => client.write(&mut io, *env),
            Ok(Out::Wake) => Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                client.write(&mut io, event_env(event::Kind::Ping(Empty {})))
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // Log lines go out after every wake and every message, so a wake that
        // could not be queued (the queue was full) is not lost.
        if sent.and_then(|()| client.flush_logs(&mut io)).is_err() {
            break;
        }
    }
    conn.close();
}

struct TokenBucket {
    rate: f64,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    fn new(rate: f64, burst: f64) -> Self {
        Self {
            rate,
            burst,
            tokens: burst,
            last: Instant::now(),
        }
    }

    fn allow(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = self.burst.min(self.tokens + elapsed * self.rate);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}
