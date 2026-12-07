//! Connects the pure state machine to the outside world through the DECIDED
//! traits. Ported from `v2/core/driver`.
//!
//! One thread owns the [`Driver`]. Whatever happens elsewhere (a timer, the
//! verifier, Xray, the pipe, the network watcher) reaches it as a call from that
//! thread, so there is no lock here and the effects of two events can never
//! interleave. No trait method may call back into the driver.

use crate::machine::{self, Effect, Event, Kind, Saved, State, Timer};
use crate::proto::{
    Command, Config, ConfigResult, Error, ErrorCode, FailureReason, FieldError, Gate as GateState,
    Notice, Phase, Probe, Quota, Server, SessionEnd, Settings, Status, Throughput,
    command::Kind as Cmd,
};
use crate::quota::Tracker;
use crate::verify::Verified;
use crate::xrayconfig::validate_config;
use jiff::tz::TimeZone;
use std::collections::{HashMap, VecDeque};

/// The platform traffic filter: persistent WFP filters on Windows, the life of
/// the TUN interface on Android.
pub trait Gate {
    fn arm(&mut self, cfg: &Config, active: Option<&Server>) -> Result<(), String>;
    fn hold(&mut self, cfg: &Config) -> Result<(), String>;
    fn disarm(&mut self) -> Result<(), String>;
}

/// Starts and stops Xray. What happens to it (started, exited, stopped) comes
/// back as events, also when starting fails at once.
pub trait TunnelRunner {
    fn start(&mut self, server: &Server, cfg: &Config);
    fn stop(&mut self);
}

/// Runs the connect verification in the background and reports to
/// [`Driver::verify_finished`] with the same ticket.
pub trait Verifier {
    fn start(&mut self, ticket: u64, server: &Server, cfg: &Config);
}

/// Traffic since the previous sample.
pub struct Sample {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub throughput: Option<Throughput>,
}

pub trait Stats {
    fn sample(&mut self, server_id: &str, now_ms: i64) -> Option<Sample>;
    /// Forget the previous reading: the next session starts from zero.
    fn reset(&mut self);
}

/// What the service keeps between runs. A missing item is not an error.
pub trait Store {
    fn load_config(&mut self) -> Result<Option<Config>, String>;
    fn save_config(&mut self, cfg: &Config) -> Result<(), String>;
    fn load_saved(&mut self) -> Result<Saved, String>;
    fn save_saved(&mut self, saved: &Saved) -> Result<(), String>;
    fn load_quotas(&mut self) -> Result<HashMap<String, Quota>, String>;
    fn save_quotas(&mut self, quotas: &HashMap<String, Quota>) -> Result<(), String>;
}

/// Time, and named timers that end in [`Driver::timer_fired`]. Setting a timer
/// that is pending replaces it.
pub trait Clock {
    fn now_ms(&self) -> i64;
    fn set_timer(&mut self, timer: Timer, after_ms: i64);
    fn cancel_timer(&mut self, timer: Timer);
}

/// Sends snapshots and events to the connected UI.
pub trait Notifier {
    fn status(&mut self, status: &Status);
    fn notice(&mut self, notice: &Notice);
    fn quota(&mut self, quota: &Quota);
    fn throughput(&mut self, throughput: &Throughput);
    fn config_result(&mut self, result: &ConfigResult);
    /// One line for a platform error nobody can be told about otherwise. It
    /// never holds a destination or a secret.
    fn log(&mut self, line: &str);
}

pub struct Deps {
    pub gate: Box<dyn Gate>,
    pub tunnel: Box<dyn TunnelRunner>,
    pub verifier: Box<dyn Verifier>,
    pub stats: Box<dyn Stats>,
    pub store: Box<dyn Store>,
    pub clock: Box<dyn Clock>,
    pub notifier: Box<dyn Notifier>,
}

/// One latency measurement to take: the server, and the session it belongs to.
pub struct LatencyProbe {
    pub server: Server,
    since_ms: i64,
}

pub struct Driver {
    state: State,
    config: Config,
    deps: Deps,
    quotas: Tracker,
    allow_app_rules: bool,
    /// A different chosen server arrived during a session. Server changes apply
    /// on the next connect, so it is taken over when the phase is Idle again.
    chosen_pending: bool,
    /// Only the verification with this ticket may still report.
    verify_ticket: u64,
}

impl Driver {
    pub fn new(mut deps: Deps, zone: TimeZone, allow_app_rules: bool) -> Result<Self, String> {
        let config = deps.store.load_config()?.unwrap_or_else(|| Config {
            settings: Some(Settings {
                allow_local_network: true,
                ..Default::default()
            }),
            ..Default::default()
        });
        let saved = deps.store.load_saved()?;
        let quotas = Tracker::new(zone, deps.store.load_quotas()?);
        Ok(Self {
            state: State::new(&config, saved),
            config,
            deps,
            quotas,
            allow_app_rules,
            chosen_pending: false,
            verify_ticket: 0,
        })
    }

    pub fn status(&self) -> Status {
        let mut status = self.state.status(self.deps.clock.now_ms());
        status.config_version = self.config.version;
        status
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Runs one event: the new status goes out first, then every effect in
    /// order. An event caused by an effect runs after all of them. Returns the
    /// effects of `event`.
    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut queue = VecDeque::from([event]);
        let mut own = None;
        while let Some(event) = queue.pop_front() {
            self.apply_pending_chosen(); // Idle reached by force_session_end
            let now = self.deps.clock.now_ms();
            let (state, effects) = machine::step(&self.state, &event, now);
            self.state = state;
            self.apply_pending_chosen();
            let status = self.status();
            self.deps.notifier.status(&status);
            for effect in &effects {
                self.run(effect, now, &mut queue);
            }
            own.get_or_insert(effects);
        }
        own.unwrap_or_default()
    }

    pub fn timer_fired(&mut self, timer: Timer) {
        self.handle(Event {
            timer: Some(timer),
            ..Event::new(Kind::TimerFired)
        });
    }

    pub fn verify_finished(&mut self, ticket: u64, result: Result<Verified, FailureReason>) {
        if ticket != self.verify_ticket {
            return;
        }
        self.verify_ticket += 1;
        self.handle(match result {
            Ok(ok) => Event {
                egress_address: ok.egress.to_string(),
                latency_ms: ok.latency_ms,
                ..Event::new(Kind::VerifyOk)
            },
            Err(reason) => Event {
                reason,
                ..Event::new(Kind::VerifyFailed)
            },
        });
    }

    /// What to measure now, only while Up. The platform measures on another
    /// thread because only it knows how to reach the server under the tunnel.
    pub fn latency_probe(&self) -> Option<LatencyProbe> {
        if self.state.phase != Phase::Up {
            return None;
        }
        Some(LatencyProbe {
            server: find(&self.config.servers, &self.state.active)?.clone(),
            since_ms: self.state.phase_since_ms,
        })
    }

    /// 0 ms means the measurement failed. A result for a session that is gone is
    /// dropped, so Home never shows the latency of another session.
    pub fn latency_measured(&mut self, probe: &LatencyProbe, latency_ms: u32) {
        if self.state.phase == Phase::Up
            && self.state.active == probe.server.id
            && self.state.phase_since_ms == probe.since_ms
        {
            self.handle(Event {
                latency_ms,
                ..Event::new(Kind::LatencyMeasured)
            });
        }
    }

    /// Called every second: throughput for the UI and the quota of the active
    /// server.
    pub fn sample_stats(&mut self) {
        if self.state.phase != Phase::Up {
            self.deps.stats.reset();
            return;
        }
        let now = self.deps.clock.now_ms();
        let Some(sample) = self.deps.stats.sample(&self.state.active, now) else {
            return;
        };
        if let Some(throughput) = &sample.throughput {
            self.deps.notifier.throughput(throughput);
        }
        if sample.bytes_in == 0 && sample.bytes_out == 0 {
            return;
        }
        let Some(server) = find(&self.config.servers, &self.state.active) else {
            return;
        };
        let quota = self
            .quotas
            .add(server, sample.bytes_in, sample.bytes_out, now);
        if let Err(e) = self.deps.store.save_quotas(self.quotas.counters()) {
            self.deps
                .notifier
                .log(&format!("store: saving the quota failed: {e}"));
        }
        self.deps.notifier.quota(&quota);
        self.handle(Event {
            server_id: self.state.active.clone(),
            counted_bytes: quota.counted_bytes,
            ..Event::new(Kind::QuotaUpdated)
        });
    }

    /// A user command from the UI. Commands that are not about the session
    /// (config, logs, updates) are not handled here.
    pub fn command(&mut self, command: &Command) -> Result<(), Error> {
        let to = |kind, server_id: &str| Event {
            server_id: server_id.to_owned(),
            ..Event::new(kind)
        };
        let event = match &command.kind {
            Some(Cmd::Connect(_)) => Event::new(Kind::Connect),
            Some(Cmd::Disconnect(_)) => Event::new(Kind::Disconnect),
            Some(Cmd::Cancel(_)) => Event::new(Kind::Cancel),
            Some(Cmd::SwitchNow(_)) => Event::new(Kind::SwitchNow),
            Some(Cmd::MoveTo(s)) => to(Kind::MoveTo, &s.server_id),
            Some(Cmd::TryServer(s)) => to(Kind::TrySrv, &s.server_id),
            Some(Cmd::Release(_)) => Event::new(Kind::Release),
            Some(Cmd::RetryNow(_)) => Event::new(Kind::RetryNow),
            _ => {
                return Err(error(
                    ErrorCode::ErrorUnsupported,
                    "error.command.unsupported",
                ));
            }
        };
        self.check_allowed(&event)?;
        self.handle(event);
        Ok(())
    }

    fn check_allowed(&self, event: &Event) -> Result<(), Error> {
        use Phase::*;
        let phase = self.state.phase;
        let known = find(&self.state.servers, &event.server_id).is_some();
        let active = event.server_id == self.state.active;
        let (in_phase, server_ok) = match event.kind {
            Kind::Connect => (
                phase == Idle,
                find(&self.state.servers, &self.state.chosen).is_some(),
            ),
            Kind::Disconnect => (!matches!(phase, Idle | Stopping), true),
            Kind::Cancel => (matches!(phase, Starting | Verifying | Switching), true),
            Kind::SwitchNow => (phase == Retrying, true),
            Kind::MoveTo => (matches!(phase, Up | Blocked), known),
            Kind::TrySrv => (phase == Up, known),
            Kind::Release => (matches!(phase, Blocked | Retrying), true),
            Kind::RetryNow => (phase == Blocked, true),
            _ => (true, true),
        };
        // Moving to, or trying, the server that already carries the traffic.
        let same = active && phase == Up && matches!(event.kind, Kind::MoveTo | Kind::TrySrv);
        if !in_phase || same {
            Err(error(
                ErrorCode::ErrorNotAllowedInState,
                "error.not_allowed_in_state",
            ))
        } else if !server_ok {
            Err(error(ErrorCode::ErrorUnknownServer, "error.unknown_server"))
        } else {
            Ok(())
        }
    }

    /// Validates, saves and applies a new Config: safety switches at once,
    /// server and rule changes on the next connect.
    pub fn set_config(&mut self, next: Config) -> Result<ConfigResult, Error> {
        let fields = validate_config(&next, self.allow_app_rules);
        if !fields.is_empty() {
            let rejected = Error {
                fields,
                ..error(ErrorCode::ErrorConfigRejected, "error.config.rejected")
            };
            self.deps.notifier.config_result(&ConfigResult {
                version: next.version,
                accepted: false,
                error: Some(rejected.clone()),
                ..Default::default()
            });
            return Err(rejected);
        }
        if self.config.version > 0 && Some(next.version) != self.config.version.checked_add(1) {
            return Err(error(
                ErrorCode::ErrorConfigVersionMismatch,
                "error.config.version_mismatch",
            ));
        }
        if self.state.phase != Phase::Idle
            && !self.state.active.is_empty()
            && find(&next.servers, &self.state.active).is_none()
        {
            return Err(server_error("error.server.active_cannot_be_deleted"));
        }
        let changed_connection =
            self.config.servers.iter().any(|old| {
                find(&next.servers, &old.id).is_some_and(|new| !same_connection(old, new))
            });
        if changed_connection {
            return Err(server_error("error.server.connection_fields_readonly"));
        }

        let (applies_now, applies_next_connect) = diff(&self.config, &next);
        let lan = |c: &Config| c.settings.as_ref().is_some_and(|s| s.allow_local_network);
        let lan_changed = lan(&self.config) != lan(&next);
        if let Err(e) = self.deps.store.save_config(&next) {
            self.deps
                .notifier
                .log(&format!("store: saving the config failed: {e}"));
            return Err(error(ErrorCode::ErrorInternal, "error.store.save_failed"));
        }
        self.config = next;
        self.state.servers = self.config.servers.clone().into();
        if self.state.phase == Phase::Idle {
            self.state.chosen = self.config.chosen_server_id.clone();
            self.chosen_pending = false;
        } else if self.config.chosen_server_id != self.state.chosen {
            self.chosen_pending = true;
        }
        let armed = self.state.gate == GateState::Armed;
        self.quotas.prune(&self.config.servers);

        // Safety switches apply at once, through the state machine.
        self.handle(Event {
            settings: Some(self.config.settings.clone().unwrap_or_default()),
            ..Event::new(Kind::SettingsChanged)
        });
        // The local network rule is part of the Armed filters: replace them now.
        if lan_changed && armed {
            let active = find(&self.state.servers, &self.state.active);
            if let Err(e) = self.deps.gate.arm(&self.config, active) {
                self.deps.notifier.log(&format!("gate: arm failed: {e}"));
                self.handle(Event::new(Kind::GateFailed));
            }
        }

        let result = ConfigResult {
            version: self.config.version,
            accepted: true,
            applies_now,
            applies_next_connect,
            ..Default::default()
        };
        self.deps.notifier.config_result(&result);
        Ok(result)
    }

    /// Ends the session at once, without asking the machine. Android uses it when
    /// the system takes the VPN away or killed the process.
    pub fn force_session_end(&mut self, end: SessionEnd) {
        self.verify_ticket += 1;
        let was_running = !matches!(self.state.phase, Phase::Idle | Phase::Blocked);
        for timer in [
            Timer::Retry,
            Timer::Verify,
            Timer::Debounce,
            Timer::NetworkWait,
        ] {
            self.deps.clock.cancel_timer(timer);
        }
        let s = &mut self.state;
        s.phase = Phase::Idle;
        s.phase_since_ms = self.deps.clock.now_ms();
        s.gate = GateState::Disarmed;
        s.active.clear();
        s.on_backup = false;
        s.auto_switch = false;
        s.ever_up = false;
        s.wake_wait = false;
        s.waking = false;
        s.probe = Probe::Unspecified;
        s.ending = SessionEnd::Unspecified;
        s.last_end = end;
        s.attempt = 0;
        s.next_try_at_ms = 0;
        s.verify_timer = false;
        s.retry_timer = false;
        s.saved = Saved::default();

        if was_running {
            self.deps.tunnel.stop();
        }
        if let Err(e) = self.deps.gate.disarm() {
            self.deps.notifier.log(&format!("gate: disarm failed: {e}"));
        }
        self.save_saved(&Saved::default());
        let status = self.status();
        self.deps.notifier.status(&status);
    }

    fn run(&mut self, effect: &Effect, now_ms: i64, queue: &mut VecDeque<Event>) {
        let deps = &mut self.deps;
        match effect {
            Effect::SetGate { gate } => {
                let active = find(&self.state.servers, &self.state.active);
                let (what, done) = match gate {
                    GateState::Armed => ("arm", deps.gate.arm(&self.config, active)),
                    GateState::Held => ("hold", deps.gate.hold(&self.config)),
                    GateState::Disarmed => ("disarm", deps.gate.disarm()),
                    GateState::Unspecified => return,
                };
                if let Err(e) = done {
                    deps.notifier.log(&format!("gate: {what} failed: {e}"));
                    // Fail closed. A failed removal is only logged: ending the
                    // session would not remove the filters either, and the user
                    // still has Release and the standalone release tool.
                    if *gate != GateState::Disarmed {
                        queue.push_back(Event::new(Kind::GateFailed));
                    }
                }
            }
            Effect::StartXray { server_id } => {
                if let Some(server) = find(&self.config.servers, server_id) {
                    deps.tunnel.start(server, &self.config);
                }
            }
            Effect::StopXray { .. } => {
                self.verify_ticket += 1;
                deps.tunnel.stop();
            }
            Effect::StartVerify { server_id } => {
                self.verify_ticket += 1;
                if let Some(server) = find(&self.config.servers, server_id) {
                    deps.verifier
                        .start(self.verify_ticket, server, &self.config);
                }
            }
            Effect::SetTimer { name, after_ms } => deps.clock.set_timer(*name, *after_ms),
            Effect::CancelTimer { name } => {
                if *name == Timer::Verify {
                    self.verify_ticket += 1;
                }
                deps.clock.cancel_timer(*name);
            }
            Effect::SaveLastSession {
                connected,
                active_server_id,
            } => self.save_saved(&Saved {
                connected: *connected,
                active_server_id: active_server_id.clone(),
            }),
            Effect::Notify { kind, server_id } => deps.notifier.notice(&Notice {
                kind: *kind as i32,
                server_id: server_id.clone(),
                at_ms: now_ms,
            }),
        }
    }

    fn save_saved(&mut self, saved: &Saved) {
        if let Err(e) = self.deps.store.save_saved(saved) {
            self.deps
                .notifier
                .log(&format!("store: saving the session failed: {e}"));
        }
    }

    fn apply_pending_chosen(&mut self) {
        if self.chosen_pending && self.state.phase == Phase::Idle {
            self.state.chosen = self.config.chosen_server_id.clone();
            self.chosen_pending = false;
        }
    }
}

fn find<'a>(servers: &'a [Server], id: &str) -> Option<&'a Server> {
    servers.iter().find(|s| s.id == id)
}

fn error(code: ErrorCode, key: &str) -> Error {
    Error {
        code: code as i32,
        message_key: key.to_owned(),
        ..Default::default()
    }
}

fn server_error(key: &str) -> Error {
    Error {
        fields: vec![FieldError {
            path: "servers".to_owned(),
            message_key: key.to_owned(),
        }],
        ..error(ErrorCode::ErrorConfigRejected, key)
    }
}

/// The fields of a saved server that are read only.
fn same_connection(a: &Server, b: &Server) -> bool {
    (
        a.protocol,
        &a.address,
        a.port,
        &a.uuid,
        &a.flow,
        &a.transport,
    ) == (
        b.protocol,
        &b.address,
        b.port,
        &b.uuid,
        &b.flow,
        &b.transport,
    ) && a.reality.clone().unwrap_or_default() == b.reality.clone().unwrap_or_default()
}

/// Which changes apply at once and which on the next connect.
fn diff(old: &Config, new: &Config) -> (Vec<String>, Vec<String>) {
    let (o, n) = (
        old.settings.clone().unwrap_or_default(),
        new.settings.clone().unwrap_or_default(),
    );
    let list = |changes: &[(bool, &str)]| {
        changes
            .iter()
            .filter(|c| c.0)
            .map(|c| c.1.to_owned())
            .collect()
    };
    let now = list(&[
        (o.kill_switch != n.kill_switch, "kill_switch"),
        (o.auto_reconnect != n.auto_reconnect, "auto_reconnect"),
        (
            o.allow_local_network != n.allow_local_network,
            "allow_local_network",
        ),
        // The update agent reads the live Settings.
        (
            (
                o.update_check_off,
                o.background_download_off,
                o.previous_core_off,
            ) != (
                n.update_check_off,
                n.background_download_off,
                n.previous_core_off,
            ),
            "update_rules",
        ),
    ]);
    let next_connect = list(&[
        (
            old.chosen_server_id != new.chosen_server_id || old.servers != new.servers,
            "servers",
        ),
        (old.split != new.split, "split_tunnel"),
        // The resolver goes into the Xray config, which is built on connect.
        (o.custom_dns != n.custom_dns, "dns"),
    ]);
    (now, next_connect)
}

#[cfg(test)]
mod tests;
