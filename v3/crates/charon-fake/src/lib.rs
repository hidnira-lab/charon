//! A stand in for the Charon service: the real pipe server and the real state
//! machine, driven by a scenario file, so the window can be built and tested
//! without admin rights, a tunnel or a server. Ported from `v2/core/cmd/fakecore`.
//!
//! System inputs of the scenario are played on schedule. User inputs are
//! triggers: the timeline waits until a client sends that command, unless `auto`
//! is on. The clock of every snapshot is the scenario's own time.

use charon_core::logbuf::Ring;
use charon_core::machine::{Effect, Event, Kind, State, step};
use charon_core::proto::{
    ApplyWhen, Command, Config, Empty, Error, ErrorCode, LogLevel, LogSource, Notice, Phase,
    Response, Status, Throughput, UpdateKind, UpdateStage, UpdateState, command::Kind as Cmd,
    response,
};
use charon_core::scenario::{Scenario, Step};
use charon_service::pipe::{Handler, HelloInfo, Options, Rings, Server};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::Duration;

/// A different name from the real service pipe, so the fake can never be
/// mistaken for it.
pub const PIPE_NAME: &str = r"\\.\pipe\charon-fake";

struct Inner {
    state: State,
    now_ms: i64,
    /// The user input the timeline is waiting for.
    waiting: Option<Event>,
    /// Taken by the thread that plays them, when the first client says hello.
    steps: Vec<Step>,
    config: Config,
}

struct Hub {
    speed: f64,
    auto: bool,
    inner: Mutex<Inner>,
    pressed: Condvar,
    server: OnceLock<Server>,
    me: OnceLock<std::sync::Weak<Hub>>,
}

/// The pipe server that plays `sc`, `speed` times faster than written.
pub fn server(sc: Scenario, speed: f64, auto: bool) -> Server {
    let hub = Arc::new(Hub {
        inner: Mutex::new(Inner {
            state: State::new(&sc.config, sc.saved),
            now_ms: 0,
            waiting: None,
            steps: sc.steps,
            config: sc.config,
        }),
        speed: if speed > 0.0 { speed } else { 1.0 },
        auto,
        pressed: Condvar::new(),
        server: OnceLock::new(),
        me: OnceLock::new(),
    });
    let _ = hub.me.set(Arc::downgrade(&hub));
    let server = Server::new(hub.clone(), sample_logs(), Options::default());
    let _ = hub.server.set(server.clone());
    meter(std::sync::Arc::downgrade(&hub));
    server
}

/// A few lines in both log buffers, with documentation addresses only.
fn sample_logs() -> Rings {
    let core = Arc::new(Ring::new(LogSource::CharonCore));
    let access = Arc::new(Ring::new(LogSource::XrayAccess));
    let start = 1_767_225_600_000;
    for (i, (level, text)) in [
        (LogLevel::Info, "service: fake core started"),
        (LogLevel::Info, "gate: armed, the server address is permitted"),
        (LogLevel::Warn, "verify: the first try timed out, trying again"),
        (LogLevel::Error, "xray: exited unexpectedly with a very long explanation that does not fit on one row of the log card"),
    ]
    .into_iter()
    .enumerate()
    {
        core.append(level as i32, text, start + 1000 * i as i64);
    }
    for i in 0..40 {
        let udp = if i % 5 == 0 { "udp" } else { "tcp" };
        let verdict = if i % 13 == 7 { "rejected" } else { "accepted" };
        let line = format!(
            "from tcp:127.0.0.1:{} {verdict} {udp}:192.0.2.{}:443 [tun-in >> proxy]",
            50_000 + i,
            1 + i % 20,
        );
        access.append(LogLevel::Info as i32, &line, start + 500 * i);
    }
    Rings {
        core: Some(core),
        access: Some(access),
    }
}

/// One made up sample a second while the tunnel is up.
fn meter(hub: std::sync::Weak<Hub>) {
    thread::spawn(move || {
        for i in 0u64.. {
            thread::sleep(Duration::from_secs(1));
            let Some(hub) = hub.upgrade() else { return };
            let up = hub.lock().state.status(0).phase() == Phase::Up;
            if let (true, Some(server)) = (up, hub.server.get()) {
                server.throughput(&Throughput {
                    down_bps: 2_000_000 + 1_500_000 * (i % 7) * (i % 3),
                    up_bps: 300_000 + 100_000 * (i % 5),
                    at_ms: 0,
                });
            }
        }
    });
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn status(&self, inner: &Inner) -> Status {
        let mut status = inner.state.status(inner.now_ms);
        status.config_version = inner.config.version;
        status
    }

    fn play(&self, steps: Vec<Step>) {
        let mut previous = 0;
        for s in steps {
            if is_user_input(s.input.kind) && !self.auto {
                let mut inner = self.lock();
                inner.waiting = Some(s.input.clone());
                while inner.waiting.is_some() {
                    inner = self.pressed.wait(inner).unwrap_or_else(|e| e.into_inner());
                }
            } else {
                let ms = (s.at_ms - previous).max(0) as f64 / self.speed;
                thread::sleep(Duration::from_secs_f64(ms / 1000.0));
            }
            previous = s.at_ms;
            self.apply(&s);
        }
    }

    fn apply(&self, s: &Step) {
        let mut inner = self.lock();
        let (next, effects) = step(&inner.state, &s.input, s.at_ms);
        inner.state = next;
        inner.now_ms = s.at_ms;
        let Some(server) = self.server.get() else {
            return;
        };
        server.status(&self.status(&inner));
        for effect in effects {
            if let Effect::Notify { kind, server_id } = effect {
                server.notice(&Notice {
                    kind: kind as i32,
                    server_id,
                    at_ms: s.at_ms,
                });
            }
        }
    }
}

impl Handler for Hub {
    fn hello(&self) -> HelloInfo {
        let mut inner = self.lock();
        let steps = std::mem::take(&mut inner.steps);
        if !steps.is_empty()
            && let Some(hub) = self.me.get().and_then(std::sync::Weak::upgrade)
        {
            thread::spawn(move || hub.play(steps));
        }
        HelloInfo {
            service_version: "fakecore".into(),
            xray_version: "fake".into(),
            config_version: inner.config.version,
            status: self.status(&inner),
        }
    }

    /// Commands that drive the machine are accepted only when the timeline is
    /// waiting for exactly that one. `SetConfig` is kept for the window to read
    /// back; the scenario's own machine does not see it.
    fn command(&self, cmd: Command) -> Response {
        let kind = match cmd.kind {
            Some(Cmd::Connect(_)) => Kind::Connect,
            Some(Cmd::Disconnect(_)) => Kind::Disconnect,
            Some(Cmd::Cancel(_)) => Kind::Cancel,
            Some(Cmd::SwitchNow(_)) => Kind::SwitchNow,
            Some(Cmd::MoveTo(r)) => return self.press(Kind::MoveTo, &r.server_id),
            Some(Cmd::TryServer(r)) => return self.press(Kind::TrySrv, &r.server_id),
            Some(Cmd::Release(_)) => Kind::Release,
            Some(Cmd::RetryNow(_)) => Kind::RetryNow,
            Some(Cmd::CheckUpdate(_)) => return update(UpdateKind::Core, UpdateStage::UpdateReady),
            Some(Cmd::ApplyUpdate(a)) => {
                let stage = if a.when() == ApplyWhen::Disconnected {
                    UpdateStage::UpdateQueued
                } else {
                    UpdateStage::UpdateUpdated
                };
                return update(a.kind(), stage);
            }
            Some(Cmd::RollbackCore(_)) => {
                return update(UpdateKind::Core, UpdateStage::UpdateRolledBack);
            }
            Some(Cmd::UpdateFileChunk(c)) => {
                let stage = if c.last {
                    UpdateStage::UpdateReady
                } else {
                    UpdateStage::UpdateDownloading
                };
                return update(c.kind(), stage);
            }
            Some(Cmd::GetConfig(_)) => {
                return reply(response::Kind::Config(self.lock().config.clone()));
            }
            Some(Cmd::SetConfig(config)) => {
                let mut inner = self.lock();
                inner.config = config;
                if let Some(server) = self.server.get() {
                    server.status(&self.status(&inner));
                }
                return reply(response::Kind::Ack(Empty {}));
            }
            _ => return refuse(ErrorCode::ErrorUnsupported, "error.unsupported"),
        };
        self.press(kind, "")
    }
}

impl Hub {
    fn press(&self, kind: Kind, server_id: &str) -> Response {
        let mut inner = self.lock();
        match &inner.waiting {
            Some(w) if w.kind == kind && w.server_id == server_id => {
                inner.waiting = None;
                self.pressed.notify_all();
                reply(response::Kind::Ack(Empty {}))
            }
            _ => refuse(
                ErrorCode::ErrorNotAllowedInState,
                "error.not_allowed_in_state",
            ),
        }
    }
}

fn is_user_input(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Connect
            | Kind::Disconnect
            | Kind::Cancel
            | Kind::SwitchNow
            | Kind::MoveTo
            | Kind::TrySrv
            | Kind::Release
            | Kind::RetryNow
    )
}

/// A made-up release: enough to draw every card of the Updates screen.
fn update(kind: UpdateKind, stage: UpdateStage) -> Response {
    reply(response::Kind::UpdateState(UpdateState {
        kind: kind as i32,
        stage: stage as i32,
        current_version: "26.1.1".into(),
        new_version: "26.2.2".into(),
        size_bytes: 12_500_000,
        ..UpdateState::default()
    }))
}

fn reply(kind: response::Kind) -> Response {
    Response { kind: Some(kind) }
}

fn refuse(code: ErrorCode, key: &str) -> Response {
    reply(response::Kind::Error(Error {
        code: code as i32,
        message_key: key.into(),
        ..Default::default()
    }))
}
