//! The window's side of the IPC: one thread keeps a connection to the service,
//! does the handshake, folds answers and events into a [`Snapshot`] and wakes
//! the window. Commands go out on a second thread, so the window never waits.
//!
//! The service is the authority: nothing here guesses what a command will do.

use charon_core::ipc;
use charon_core::proto::{
    Command, Config, ConfigResult, Empty, Envelope, Error, Hello, LogBatch, LogLevel, LogLine,
    LogSource, Notice, Phase, Quota, Status, Subscription, Throughput, Topic, UpdateKind,
    UpdateStage, UpdateState, command::Kind as Cmd, envelope::Payload, event, response,
};
use charon_service::pipe::Conn;
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const PROTOCOL: u32 = 1;
/// The wait between tries, as the Service board says it.
const RETRY: Duration = Duration::from_secs(5);
const HISTORY: usize = 300;
const EVENTS: usize = 500;
/// Log lines kept per source, the same as the service.
const LINES: usize = 2000;

/// What the service's two log buffers have said, in memory only.
#[derive(Clone, Default)]
pub struct Logs {
    pub access: VecDeque<LogLine>,
    pub core: VecDeque<LogLine>,
    /// Lines that never arrived because the window was too slow.
    pub access_dropped: u32,
    pub core_dropped: u32,
}

impl Logs {
    fn add(&mut self, batch: LogBatch) {
        let (lines, dropped) = if batch.source() == LogSource::CharonCore {
            (&mut self.core, &mut self.core_dropped)
        } else {
            (&mut self.access, &mut self.access_dropped)
        };
        *dropped += batch.dropped;
        lines.extend(batch.lines);
        lines.drain(..lines.len().saturating_sub(LINES));
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Link {
    /// No service yet, or the connection went away. Tried again every second.
    #[default]
    Connecting,
    Ready,
    /// No shared protocol version. The number is the newest the service speaks.
    NeedsUpdate {
        service_protocol: u32,
    },
}

/// Everything the service has told so far.
#[derive(Clone, Default)]
pub struct Snapshot {
    pub link: Link,
    /// A first try to reach the service has ended, well or not.
    pub tried: bool,
    pub service_version: String,
    pub xray_version: String,
    pub status: Status,
    /// When `status` arrived: its times are the service's clock at that moment.
    pub status_at: Option<Instant>,
    pub config: Config,
    pub throughput: Option<Throughput>,
    /// Down and up in Mbps, one a second, the last five minutes of this session.
    pub history: VecDeque<(f32, f32)>,
    pub quotas: BTreeMap<String, Quota>,
    /// Shared, so a frame does not copy thousands of lines.
    pub logs: Arc<Logs>,
    pub core_update: Option<UpdateState>,
    pub app_update: Option<UpdateState>,
    pub config_result: Option<ConfigResult>,
    /// Waiting for the window to take them.
    pub notices: Vec<Notice>,
    /// The last command the service refused.
    pub error: Option<Error>,
    /// State changes seen by this window, on the service's clock.
    pub events: VecDeque<(i64, Phase, Phase)>,
    /// How many update commands the service has answered.
    pub answers: u32,
}

#[derive(Default)]
struct Shared {
    snapshot: Mutex<Snapshot>,
    out: Mutex<Option<Sender<Cmd>>>,
    /// Set to end the wait between two tries.
    poke: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct Client(Arc<Shared>);

impl Client {
    /// `connect` opens one connection to the service; `wake` asks the window for
    /// a new frame. The threads live as long as the process.
    pub fn start(
        connect: impl Fn() -> io::Result<Arc<dyn Conn>> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        thread::Builder::new()
            .name("charon-client".into())
            .spawn(move || {
                loop {
                    if let Ok(conn) = connect() {
                        let _ = session(&s, &conn, &wake);
                        conn.close();
                        *lock(&s.out) = None;
                        let mut snap = lock(&s.snapshot);
                        if snap.link == Link::Ready {
                            snap.link = Link::Connecting;
                            snap.throughput = None;
                        }
                        drop(snap);
                        wake();
                    }
                    if !std::mem::replace(&mut lock(&s.snapshot).tried, true) {
                        wake();
                    }
                    let end = Instant::now() + RETRY;
                    while Instant::now() < end && !s.poke.swap(false, Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("spawn client thread");
        Self(shared)
    }

    /// Tries to reach the service without waiting out the pause.
    pub fn retry_now(&self) {
        self.0.poke.store(true, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.0.snapshot).clone()
    }

    pub fn take_notices(&self) -> Vec<Notice> {
        std::mem::take(&mut lock(&self.0.snapshot).notices)
    }

    /// False when there is no connection: nothing was sent.
    /// A new Config is kept at once, so the next change builds on it; a refusal
    /// brings the service's own back.
    pub fn send(&self, cmd: Cmd) -> bool {
        let config = match &cmd {
            Cmd::SetConfig(c) => Some(c.clone()),
            _ => None,
        };
        // A new update command: what the last one said no longer counts.
        let update = match &cmd {
            Cmd::CheckUpdate(_) | Cmd::ApplyUpdate(_) | Cmd::RollbackCore(_) => Some(None),
            Cmd::UpdateFileChunk(c) if c.offset == 0 => Some(Some(c.kind())),
            _ => None,
        };
        let sent = lock(&self.0.out)
            .as_ref()
            .is_some_and(|tx| tx.send(cmd).is_ok());
        if sent && let Some(config) = config {
            lock(&self.0.snapshot).config = config;
        }
        if sent {
            forget_update(&mut lock(&self.0.snapshot), update);
        }
        sent
    }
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

/// One connection, from Hello until it breaks.
fn session(shared: &Shared, conn: &Arc<dyn Conn>, wake: &impl Fn()) -> io::Result<()> {
    let mut io = Io(&**conn);
    ipc::write(
        &mut io,
        &Envelope {
            protocol_version: PROTOCOL,
            request_id: 1,
            payload: Some(Payload::Hello(Hello {
                min_protocol_version: PROTOCOL,
                max_protocol_version: PROTOCOL,
                app_version: env!("CARGO_PKG_VERSION").into(),
                client_kind: "ui".into(),
            })),
        },
    )?;
    let ack = loop {
        if let Some(Payload::HelloAck(a)) = ipc::read(&mut io)?.payload {
            break a;
        }
    };
    if ack.error.is_some() {
        lock(&shared.snapshot).link = Link::NeedsUpdate {
            service_protocol: ack.protocol_version,
        };
        wake();
        return Ok(());
    }

    let (tx, rx) = mpsc::channel::<Cmd>();
    let writer = conn.clone();
    thread::Builder::new()
        .name("charon-client-writer".into())
        .spawn(move || {
            for (id, kind) in (2..).zip(rx) {
                let env = Envelope {
                    protocol_version: PROTOCOL,
                    request_id: id,
                    payload: Some(Payload::Command(Command { kind: Some(kind) })),
                };
                if ipc::write(&mut Io(&*writer), &env).is_err() {
                    writer.close();
                    break;
                }
            }
        })
        .expect("spawn client writer thread");
    let _ = tx.send(Cmd::GetConfig(Empty {}));
    // One subscription per log buffer; the service replays what it holds.
    for (topics, source) in [
        (vec![Topic::Throughput, Topic::Logs], LogSource::CharonCore),
        (vec![Topic::Logs], LogSource::XrayAccess),
    ] {
        let _ = tx.send(Cmd::Subscribe(Subscription {
            topics: topics.into_iter().map(|t| t as i32).collect(),
            log_source: source as i32,
            min_level: LogLevel::Info as i32,
        }));
    }
    *lock(&shared.out) = Some(tx.clone());

    let mut version = ack.config_version;
    {
        let mut snap = lock(&shared.snapshot);
        snap.link = Link::Ready;
        snap.service_version = ack.service_version;
        snap.xray_version = ack.xray_version;
        snap.status = ack.status.unwrap_or_default();
        snap.status_at = Some(Instant::now());
        snap.logs = Arc::default();
    }
    wake();

    loop {
        let env = ipc::read(&mut io)?;
        let mut snap = lock(&shared.snapshot);
        match env.payload {
            Some(Payload::Event(e)) => match e.kind {
                Some(event::Kind::StatusChanged(s)) => {
                    let from = snap.status.phase();
                    if from != Phase::Unspecified && from != s.phase() {
                        if snap.events.len() == EVENTS {
                            snap.events.pop_front();
                        }
                        snap.events.push_back((s.service_now_ms, from, s.phase()));
                    }
                    // A session's graph ends with the session.
                    if s.phase() == Phase::Idle {
                        snap.history.clear();
                        snap.throughput = None;
                    }
                    // Another client, or the service itself, changed the config.
                    if s.config_version != version {
                        version = s.config_version;
                        let _ = tx.send(Cmd::GetConfig(Empty {}));
                    }
                    snap.status = s;
                    snap.status_at = Some(Instant::now());
                }
                Some(event::Kind::Notice(n)) => snap.notices.push(n),
                Some(event::Kind::Throughput(t)) => {
                    if snap.history.len() == HISTORY {
                        snap.history.pop_front();
                    }
                    let mbps = |bps: u64| bps as f32 / 1e6;
                    snap.history.push_back((mbps(t.down_bps), mbps(t.up_bps)));
                    snap.throughput = Some(t);
                }
                Some(event::Kind::QuotaChanged(q)) => {
                    snap.quotas.insert(q.server_id.clone(), q);
                }
                Some(event::Kind::ConfigResult(r)) => snap.config_result = Some(r),
                Some(event::Kind::Logs(b)) => Arc::make_mut(&mut snap.logs).add(b),
                Some(event::Kind::UpdateState(u)) => fold_update(&mut snap, u),
                // Ping.
                _ => continue,
            },
            Some(Payload::Response(r)) => match r.kind {
                Some(response::Kind::Config(c)) => snap.config = c,
                Some(response::Kind::Error(e)) => {
                    let _ = tx.send(Cmd::GetConfig(Empty {}));
                    snap.answers += u32::from(e.message_key.starts_with("error.update."));
                    snap.error = Some(e);
                }
                Some(response::Kind::UpdateState(u)) => {
                    snap.answers += 1;
                    fold_update(&mut snap, u);
                }
                _ => continue,
            },
            _ => continue,
        }
        drop(snap);
        wake();
    }
}

/// `file` is the kind a new upload is for: its old state would pass for the
/// verdict on the new file.
fn forget_update(snap: &mut Snapshot, update: Option<Option<UpdateKind>>) {
    let Some(file) = update else { return };
    snap.error = None;
    match file {
        Some(UpdateKind::Core) => snap.core_update = None,
        Some(UpdateKind::App) => snap.app_update = None,
        _ => {}
    }
}

/// The window ran the installer itself, so it says how that went.
impl Client {
    pub fn set_app_stage(&self, stage: UpdateStage, failure_key: &str) {
        if let Some(app) = &mut lock(&self.0.snapshot).app_update {
            app.stage = stage as i32;
            app.failure_key = failure_key.into();
        }
    }
}

fn fold_update(snap: &mut Snapshot, u: UpdateState) {
    match u.kind() {
        UpdateKind::Core => snap.core_update = Some(u),
        UpdateKind::App => snap.app_update = Some(u),
        UpdateKind::Unspecified => {}
    }
}
