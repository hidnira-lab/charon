//! A stand in for the Charon service: the real pipe server and the real state
//! machine, driven by a scenario file, so the window can be built and tested
//! without admin rights, a tunnel or a server. Ported from `v2/core/cmd/fakecore`.
//!
//! System inputs of the scenario are played on schedule. User inputs are
//! triggers: the timeline waits until a client sends that command, unless `auto`
//! is on. The clock of every snapshot is the scenario's own time.

use charon_core::machine::{Effect, Event, Kind, State, step};
use charon_core::proto::{
    Command, Config, Empty, Error, ErrorCode, Notice, Response, Status, command::Kind as Cmd,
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
    let server = Server::new(hub.clone(), Rings::default(), Options::default());
    let _ = hub.server.set(server.clone());
    server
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
