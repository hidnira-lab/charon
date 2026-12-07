//! The Charon connection state machine: one pure function, [`step`], that takes
//! a state and an event and returns the next state and a list of effects. It
//! never reads a clock, a file, the network or a process. The caller passes the
//! time in and runs the effects. Ported from `v2/core/machine`; the behaviour is
//! defined by the scenario files and `docs/charon_state_machine.md` of v2.

use crate::proto::{
    Config, FailureReason, Gate, NoticeKind, Phase, Probe, QuotaLevel, Server, SessionEnd,
    Settings, Status,
};
use serde::Deserialize;
use std::sync::Arc;

// Constants from the state machine document, section 7.
pub const MAX_ATTEMPTS: u32 = 5;
pub const RETRY_INTERVAL_MS: i64 = 5000;
pub const VERIFY_TIMEOUT_MS: i64 = 15000;
pub const DEBOUNCE_MS: i64 = 2000;
pub const WAKE_WAIT_MS: i64 = 20000;

/// A `SetTimer` effect carries one of these and the driver later feeds back
/// `TimerFired` with the same name.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
pub enum Timer {
    #[serde(rename = "retry")]
    Retry,
    #[serde(rename = "verify_timeout")]
    Verify,
    #[serde(rename = "network_debounce")]
    Debounce,
    #[serde(rename = "network_ready_wait")]
    NetworkWait,
}

/// Names an input. User commands come from the IPC contract, system events from
/// the state machine document.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
pub enum Kind {
    Connect,
    Disconnect,
    Cancel,
    SwitchNow,
    MoveTo,
    TrySrv,
    Release,
    RetryNow,
    ServiceStarted,
    XrayStarted,
    XrayExited,
    XrayStopped,
    TunAdapterLost,
    VerifyOk,
    VerifyFailed,
    VerifyTimeout,
    TimerFired,
    NetworkChanged,
    SystemResumed,
    SettingsChanged,
    QuotaUpdated,
    /// One fresh measurement of the TCP connect to the server, taken by the
    /// platform every few seconds while Up. 0 ms means the measurement failed.
    LatencyMeasured,
    /// The platform could not arm or hold the traffic gate. Decided on
    /// 10 November 2026: fail closed, the session ends instead of claiming a
    /// gate that is not there.
    GateFailed,
}

/// One input. Only the fields that belong to its kind are read.
#[derive(Clone, Debug)]
pub struct Event {
    pub kind: Kind,
    pub server_id: String,          // MoveTo, TrySrv, QuotaUpdated
    pub reason: FailureReason,      // XrayExited, VerifyFailed
    pub egress_address: String,     // VerifyOk
    pub latency_ms: u32,            // VerifyOk, LatencyMeasured
    pub timer: Option<Timer>,       // TimerFired
    pub counted_bytes: u64,         // QuotaUpdated
    pub settings: Option<Settings>, // SettingsChanged
}

impl Event {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            server_id: String::new(),
            reason: FailureReason::FailureUnspecified,
            egress_address: String::new(),
            latency_ms: 0,
            timer: None,
            counted_bytes: 0,
            settings: None,
        }
    }
}

/// Something the driver must do. The JSON form is the one scenario files use.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Effect {
    SetGate {
        gate: Gate,
    },
    StartXray {
        server_id: String,
    },
    StopXray {
        server_id: String,
    },
    StartVerify {
        server_id: String,
    },
    SetTimer {
        name: Timer,
        after_ms: i64,
    },
    CancelTimer {
        name: Timer,
    },
    SaveLastSession {
        connected: bool,
        active_server_id: String,
    },
    Notify {
        kind: NoticeKind,
        server_id: String,
    },
}

/// What the service persists between runs.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Saved {
    pub connected: bool,
    pub active_server_id: String,
}

/// Everything the machine knows.
#[derive(Clone, PartialEq, Debug)]
pub struct State {
    pub phase: Phase,
    pub gate: Gate,
    pub active: String, // server carrying traffic, or being tried
    pub chosen: String, // server the user picked
    pub on_backup: bool,
    pub attempt: u32,
    pub next_try_at_ms: i64,
    pub quota_level: QuotaLevel,
    pub last_failure: FailureReason,
    pub phase_since_ms: i64,
    pub egress_address: String,
    pub latency_ms: u32,
    /// Why an Up session is being verified again, and how the last session
    /// ended. Both exist only so the app can show the right state.
    pub probe: Probe,
    pub last_end: SessionEnd,

    pub kill_switch: bool,
    pub auto_reconnect: bool,
    pub servers: Arc<[Server]>,

    pub ever_up: bool,      // the current session has been Up, so retries apply
    pub auto_switch: bool,  // the current Switching came from automatic failover
    pub wake_wait: bool,    // waiting for the network after a wake
    pub waking: bool,       // the next probe follows a wake, not a plain network change
    pub ending: SessionEnd, // how the Stopping now under way will be recorded
    pub verify_timer: bool, // a verify_timeout timer is pending
    pub retry_timer: bool,  // a retry timer is pending

    pub saved: Saved,
}

impl State {
    /// The starting state for a Config: Idle with the gate Disarmed.
    /// `ServiceStarted` then applies the boot matrix to `saved`.
    pub fn new(cfg: &Config, saved: Saved) -> Self {
        let settings = cfg.settings.clone().unwrap_or_default();
        Self {
            phase: Phase::Idle,
            gate: Gate::Disarmed,
            active: String::new(),
            chosen: cfg.chosen_server_id.clone(),
            on_backup: false,
            attempt: 0,
            next_try_at_ms: 0,
            quota_level: QuotaLevel::QuotaNormal,
            last_failure: FailureReason::FailureUnspecified,
            phase_since_ms: 0,
            egress_address: String::new(),
            latency_ms: 0,
            probe: Probe::Unspecified,
            last_end: SessionEnd::Unspecified,
            kill_switch: settings.kill_switch,
            auto_reconnect: settings.auto_reconnect,
            servers: cfg.servers.clone().into(),
            ever_up: false,
            auto_switch: false,
            wake_wait: false,
            waking: false,
            ending: SessionEnd::Unspecified,
            verify_timer: false,
            retry_timer: false,
            saved,
        }
    }

    /// The snapshot the UI receives. `now_ms` is the service clock, sent along
    /// so the UI can draw a countdown.
    pub fn status(&self, now_ms: i64) -> Status {
        Status {
            phase: self.phase as i32,
            gate: self.gate as i32,
            active_server_id: self.active.clone(),
            chosen_server_id: self.chosen.clone(),
            on_backup: self.on_backup,
            attempt: self.attempt,
            max_attempts: MAX_ATTEMPTS,
            next_try_at_ms: self.next_try_at_ms,
            service_now_ms: now_ms,
            quota_level: self.quota_level as i32,
            last_failure: self.last_failure as i32,
            phase_since_ms: self.phase_since_ms,
            kill_switch_on: self.kill_switch,
            egress_address: self.egress_address.clone(),
            latency_ms: self.latency_ms,
            config_version: 0, // the driver's to fill in
            probe: self.probe as i32,
            last_end: self.last_end as i32,
        }
    }

    fn server(&self, id: &str) -> Option<&Server> {
        self.servers.iter().find(|s| s.id == id)
    }

    /// The server after the active one in list order. The machine never wraps
    /// around and never goes back.
    fn next_server(&self) -> Option<String> {
        let at = self.servers.iter().position(|s| s.id == self.active)?;
        self.servers.get(at + 1).map(|s| s.id.clone())
    }
}

/// The working copy of one [`step`] call. Methods change `s` and collect `fx`.
struct Run {
    s: State,
    fx: Vec<Effect>,
    now: i64,
}

/// One row of the transition table: in these phases (empty means any), on this
/// event, if the guard allows it, do this.
struct Rule {
    on: Kind,
    phases: &'static [Phase],
    when: fn(&State, &Event) -> bool,
    run: fn(&mut Run, &Event),
}

const fn rule(on: Kind, phases: &'static [Phase], run: fn(&mut Run, &Event)) -> Rule {
    Rule {
        on,
        phases,
        when: |_, _| true,
        run,
    }
}

impl Rule {
    const fn when(mut self, guard: fn(&State, &Event) -> bool) -> Rule {
        self.when = guard;
        self
    }
}

use Phase::{Blocked, Idle, Retrying, Starting, Stopping, Switching, Up, Verifying};

/// The transition table. The first matching row wins. An event that matches no
/// row changes nothing, which is how the machine ignores inputs that make no
/// sense in the current phase.
static RULES: &[Rule] = &[
    // User commands.
    rule(Kind::Connect, &[Idle], Run::connect).when(has_chosen),
    rule(
        Kind::Disconnect,
        &[Starting, Verifying, Switching, Up, Retrying, Blocked],
        Run::begin_stop,
    ),
    rule(
        Kind::Cancel,
        &[Starting, Verifying, Switching],
        Run::begin_stop,
    ),
    rule(Kind::Release, &[Retrying, Blocked], Run::begin_stop),
    rule(Kind::SwitchNow, &[Retrying], Run::switch_now),
    rule(Kind::MoveTo, &[Up, Blocked], Run::user_switch).when(can_move_to),
    rule(Kind::TrySrv, &[Up], Run::user_switch).when(can_move_to),
    rule(Kind::RetryNow, &[Blocked], Run::retry_now).when(has_chosen),
    // Service start.
    rule(Kind::ServiceStarted, &[Idle], Run::boot),
    // Xray and the tunnel.
    rule(Kind::XrayStarted, &[Starting], Run::xray_started_first),
    rule(Kind::XrayStarted, &[Retrying, Switching], Run::send_verify),
    rule(Kind::XrayExited, &[Up], Run::lost_while_up),
    rule(Kind::TunAdapterLost, &[Up], Run::lost_while_up),
    rule(
        Kind::XrayExited,
        &[Starting, Verifying, Retrying, Switching],
        Run::failed_check,
    ),
    rule(
        Kind::TunAdapterLost,
        &[Starting, Verifying, Retrying, Switching],
        Run::failed_check,
    ),
    rule(Kind::XrayStopped, &[Stopping], Run::stopped),
    rule(
        Kind::GateFailed,
        &[Starting, Verifying, Switching, Up, Retrying, Blocked],
        Run::gate_failed,
    ),
    // Verification.
    rule(
        Kind::VerifyOk,
        &[Verifying, Retrying, Switching],
        Run::verify_ok,
    ),
    rule(
        Kind::VerifyFailed,
        &[Verifying, Retrying, Switching],
        Run::failed_check,
    ),
    // Timers.
    rule(Kind::TimerFired, &[Retrying], Run::retry_timer_fired)
        .when(|_, e| e.timer == Some(Timer::Retry)),
    rule(Kind::TimerFired, &[Up], Run::probe)
        .when(|_, e| matches!(e.timer, Some(Timer::Debounce | Timer::NetworkWait))),
    // Network and sleep.
    rule(Kind::NetworkChanged, &[Up], Run::network_changed),
    rule(Kind::SystemResumed, &[Up], Run::resumed),
    // Settings and quota apply in any phase.
    rule(Kind::SettingsChanged, &[], Run::settings_changed),
    rule(Kind::QuotaUpdated, &[], Run::quota_updated),
    // A fresh latency counts only while Up: in any other phase it belongs to a
    // session that is gone or not verified yet.
    rule(Kind::LatencyMeasured, &[Up], Run::latency_measured),
];

/// The whole machine: current state plus an event gives the next state plus the
/// effects the driver must run, in order. `now_ms` is the service clock.
pub fn step(s: &State, e: &Event, now_ms: i64) -> (State, Vec<Effect>) {
    let mut run = Run {
        s: s.clone(),
        fx: Vec::new(),
        now: now_ms,
    };
    let mut e = e.clone();
    // The two timeout spellings fold into VerifyFailed, so the table has one row
    // for a failed check. A verify timer that fires is no longer pending.
    if e.kind == Kind::VerifyTimeout
        || (e.kind == Kind::TimerFired && e.timer == Some(Timer::Verify))
    {
        run.s.verify_timer = false;
        e.kind = Kind::VerifyFailed;
        if e.reason == FailureReason::FailureUnspecified {
            e.reason = FailureReason::FailureTcpTimeout;
        }
    }
    let found = RULES.iter().find(|r| {
        r.on == e.kind
            && (r.phases.is_empty() || r.phases.contains(&run.s.phase))
            && (r.when)(&run.s, &e)
    });
    match found {
        Some(rule) => {
            (rule.run)(&mut run, &e);
            (run.s, run.fx)
        }
        None => (s.clone(), Vec::new()),
    }
}

// Guards.

fn has_chosen(s: &State, _: &Event) -> bool {
    s.server(&s.chosen).is_some()
}

fn can_move_to(s: &State, e: &Event) -> bool {
    s.server(&e.server_id).is_some() && (s.phase == Blocked || e.server_id != s.active)
}

/// The reason of a lost tunnel, when the platform did not name one.
fn lost_reason(e: &Event) -> FailureReason {
    match (e.reason, e.kind) {
        (FailureReason::FailureUnspecified, Kind::TunAdapterLost) => {
            FailureReason::FailureAdapterLost
        }
        (FailureReason::FailureUnspecified, _) => FailureReason::FailureXrayExited,
        (named, _) => named,
    }
}

impl Run {
    // Small building blocks that also record the effect.

    fn enter(&mut self, phase: Phase) {
        self.s.phase = phase;
        self.s.phase_since_ms = self.now;
        // The latency belongs to the session that measured it.
        if phase == Idle {
            self.s.latency_ms = 0;
        }
    }

    fn start(&mut self) {
        self.fx.push(Effect::StartXray {
            server_id: self.s.active.clone(),
        });
    }

    fn stop(&mut self) {
        self.fx.push(Effect::StopXray {
            server_id: self.s.active.clone(),
        });
    }

    fn notify(&mut self, kind: NoticeKind) {
        self.fx.push(Effect::Notify {
            kind,
            server_id: self.s.active.clone(),
        });
    }

    fn save(&mut self, connected: bool, id: String) {
        self.fx.push(Effect::SaveLastSession {
            connected,
            active_server_id: id.clone(),
        });
        self.s.saved = Saved {
            connected,
            active_server_id: id,
        };
    }

    /// Moves the gate and records the effect. With the kill switch off the gate
    /// is always Disarmed. Reports whether the gate changed.
    fn set_gate(&mut self, gate: Gate) -> bool {
        let gate = if self.s.kill_switch {
            gate
        } else {
            Gate::Disarmed
        };
        if self.s.gate == gate {
            return false;
        }
        self.s.gate = gate;
        self.fx.push(Effect::SetGate { gate });
        true
    }

    fn send_verify(&mut self, _: &Event) {
        self.fx.push(Effect::StartVerify {
            server_id: self.s.active.clone(),
        });
        self.fx.push(Effect::SetTimer {
            name: Timer::Verify,
            after_ms: VERIFY_TIMEOUT_MS,
        });
        self.s.verify_timer = true;
    }

    fn cancel_verify(&mut self) {
        if self.s.verify_timer {
            self.fx.push(Effect::CancelTimer {
                name: Timer::Verify,
            });
            self.s.verify_timer = false;
        }
    }

    fn set_retry_timer(&mut self) {
        self.fx.push(Effect::SetTimer {
            name: Timer::Retry,
            after_ms: RETRY_INTERVAL_MS,
        });
        self.s.retry_timer = true;
        self.s.next_try_at_ms = self.now + RETRY_INTERVAL_MS;
    }

    fn cancel_retry(&mut self) {
        if self.s.retry_timer {
            self.fx.push(Effect::CancelTimer { name: Timer::Retry });
            self.s.retry_timer = false;
        }
        self.s.next_try_at_ms = 0;
    }

    // User commands.

    fn connect(&mut self, _: &Event) {
        let s = &mut self.s;
        s.active = s.chosen.clone();
        s.on_backup = false;
        s.auto_switch = false;
        s.ever_up = false;
        s.attempt = 0;
        s.last_failure = FailureReason::FailureUnspecified;
        s.last_end = SessionEnd::Unspecified;
        s.ending = SessionEnd::Unspecified;
        s.probe = Probe::Unspecified;
        s.waking = false;
        self.set_gate(Gate::Armed);
        self.start();
        self.enter(Starting);
    }

    /// Disconnect, Cancel and Release. A manual end never holds traffic: the
    /// gate is lifted when Xray has stopped.
    fn begin_stop(&mut self, _: &Event) {
        self.cancel_retry();
        self.cancel_verify();
        self.s.wake_wait = false;
        self.s.waking = false;
        self.s.probe = Probe::Unspecified;
        // A failed first connect set its own ending before calling this.
        if self.s.ending == SessionEnd::Unspecified {
            self.s.ending = SessionEnd::Manual;
        }
        self.stop();
        self.enter(Stopping);
    }

    fn switch_now(&mut self, _: &Event) {
        self.cancel_retry();
        self.cancel_verify();
        self.stop();
        self.failover_next();
    }

    /// MoveTo and TrySrv. The target is the user's own choice, so it becomes the
    /// chosen server and `on_backup` is false.
    fn user_switch(&mut self, e: &Event) {
        if self.s.phase == Up {
            self.stop();
        }
        self.s.chosen = e.server_id.clone();
        self.s.active = e.server_id.clone();
        self.s.on_backup = false;
        self.s.auto_switch = false;
        self.s.attempt = 0;
        self.s.next_try_at_ms = 0;
        self.start();
        self.enter(Switching);
    }

    /// A fresh run of attempts on the chosen server, at once.
    fn retry_now(&mut self, _: &Event) {
        self.s.active = self.s.chosen.clone();
        self.s.on_backup = false;
        self.s.auto_switch = false;
        self.s.attempt = 1;
        self.s.next_try_at_ms = 0;
        self.start();
        self.enter(Retrying);
    }

    /// Boot, section 6 of the state machine document.
    fn boot(&mut self, _: &Event) {
        let s = &mut self.s;
        if !s.saved.connected || (!s.kill_switch && !s.auto_reconnect) {
            return; // last session was manual, or nothing is allowed to happen
        }
        let mut id = s.saved.active_server_id.clone();
        if s.server(&id).is_none() {
            id = s.chosen.clone();
        }
        if s.server(&id).is_none() {
            return;
        }
        s.on_backup = id != s.chosen;
        s.active = id;
        s.ever_up = true; // a resumed session counts as one that has been Up
        if s.auto_reconnect {
            self.set_gate(Gate::Held);
            self.s.attempt = 1;
            self.start();
            self.enter(Retrying);
        } else {
            // Kill switch on, auto reconnect off: armed, then held, waiting.
            self.set_gate(Gate::Armed);
            self.set_gate(Gate::Held);
            self.enter(Blocked);
            self.notify(NoticeKind::NoticeTrafficHeld);
        }
    }

    // Xray and the tunnel.

    fn xray_started_first(&mut self, e: &Event) {
        self.enter(Verifying);
        self.send_verify(e);
    }

    /// Xray exiting or the TUN adapter vanishing in a session that is Up. A lost
    /// adapter is treated exactly like Xray exiting (SM1), with the one
    /// difference that Xray may still be running and must be stopped.
    fn lost_while_up(&mut self, e: &Event) {
        self.s.last_failure = lost_reason(e);
        let still_running = e.kind == Kind::TunAdapterLost;
        if self.s.auto_reconnect {
            self.enter_retrying(1, still_running);
            return;
        }
        if still_running {
            self.stop();
        }
        if self.s.kill_switch {
            let held = self.set_gate(Gate::Held);
            self.s.attempt = 0;
            self.enter(Blocked);
            if held {
                self.notify(NoticeKind::NoticeTrafficHeld);
            }
        } else {
            // Both off: traffic goes direct and the user is told.
            self.notify(NoticeKind::NoticeTunnelLost);
            self.set_gate(Gate::Disarmed);
            self.save(false, String::new());
            self.reset();
            self.s.last_end = SessionEnd::TunnelLost;
            self.enter(Idle);
        }
    }

    /// The platform could not arm or hold the gate. Charon never claims a gate
    /// it does not have, so the session ends: the state says Disarmed at once, a
    /// session that has been Up tells the user the tunnel is lost, and Xray is
    /// stopped. A first connect ends as "Could not reach".
    fn gate_failed(&mut self, e: &Event) {
        self.s.last_failure = FailureReason::FailureGateFailed;
        self.s.ending = SessionEnd::CouldNotReach;
        if self.s.ever_up {
            self.s.ending = SessionEnd::TunnelLost;
            self.notify(NoticeKind::NoticeTunnelLost);
        }
        self.set_gate(Gate::Disarmed);
        // Xray is not running in Blocked, there is nothing to wait for.
        if self.s.phase == Blocked {
            self.stopped(e);
        } else {
            self.begin_stop(e);
        }
    }

    /// Xray is gone after a Stopping. Filters come off here.
    fn stopped(&mut self, _: &Event) {
        self.set_gate(Gate::Disarmed);
        self.save(false, String::new());
        self.s.last_end = self.s.ending;
        self.reset();
        self.enter(Idle);
    }

    /// Clears the per session fields. Chosen, the last failure and the quota
    /// level stay, the UI still shows them.
    fn reset(&mut self) {
        let s = &mut self.s;
        s.active.clear();
        s.on_backup = false;
        s.auto_switch = false;
        s.ever_up = false;
        s.wake_wait = false;
        s.waking = false;
        s.probe = Probe::Unspecified;
        s.ending = SessionEnd::Unspecified;
        s.attempt = 0;
        s.next_try_at_ms = 0;
        s.verify_timer = false;
        s.retry_timer = false;
    }

    // Verification.

    fn verify_ok(&mut self, e: &Event) {
        self.cancel_verify();
        let previous = self.s.phase;
        self.set_gate(Gate::Armed);
        if previous != Verifying {
            if self.s.on_backup && self.s.active != self.s.saved.active_server_id {
                self.notify(NoticeKind::NoticeMovedToBackup);
            } else if previous == Retrying {
                self.notify(NoticeKind::NoticeReconnected);
            }
        }
        if !self.s.saved.connected || self.s.saved.active_server_id != self.s.active {
            self.save(true, self.s.active.clone());
        }
        let s = &mut self.s;
        s.ever_up = true;
        s.auto_switch = false;
        s.probe = Probe::Unspecified;
        s.waking = false;
        s.attempt = 0;
        s.next_try_at_ms = 0;
        s.egress_address = e.egress_address.clone();
        s.latency_ms = e.latency_ms;
        self.enter(Up);
    }

    /// VerifyFailed, VerifyTimeout and Xray exiting while a connection is being
    /// brought up or retried. Each is one failed try.
    fn failed_check(&mut self, e: &Event) {
        let reason = lost_reason(e);
        let newly_blocked =
            reason == FailureReason::FailureLikelyBlocked && self.s.last_failure != reason;
        self.s.last_failure = reason;
        match self.s.phase {
            // First connect, never Up: stop, "Could not reach", no retry loop (S4).
            Starting => return self.give_up(e),
            Verifying if !self.s.ever_up => return self.give_up(e),
            // A failed probe, or the first check on a switch target, is attempt 1.
            Verifying | Switching => self.enter_retrying(2, true),
            Retrying => self.retry_failed(),
            _ => {}
        }
        // The session was Up, so this try ran on its own: say once that the
        // server may be blocked here. A first connect shows it on the screen.
        if newly_blocked {
            self.notify(NoticeKind::NoticeLikelyBlocked);
        }
    }

    fn give_up(&mut self, e: &Event) {
        self.s.ending = SessionEnd::CouldNotReach;
        self.begin_stop(e);
    }

    /// Enters Retrying on the active server, holds traffic when the kill switch
    /// is on, and waits for the retry timer. `attempt` is the next try.
    fn enter_retrying(&mut self, attempt: u32, stop_xray: bool) {
        self.s.probe = Probe::Unspecified;
        self.s.waking = false;
        self.cancel_verify();
        if stop_xray {
            self.stop();
        }
        let held = self.set_gate(Gate::Held);
        self.s.attempt = attempt;
        self.set_retry_timer();
        self.enter(Retrying);
        if held {
            self.notify(NoticeKind::NoticeTrafficHeld);
        }
    }

    /// One failed try in Retrying. Five tries per server, then the next server
    /// in list order, or Blocked if there is none.
    fn retry_failed(&mut self) {
        self.cancel_verify();
        self.stop();
        if self.s.attempt < MAX_ATTEMPTS {
            self.s.attempt += 1;
            self.set_retry_timer();
        } else {
            self.failover_next();
        }
    }

    /// The next server in list order. The move is automatic, so `on_backup` is
    /// true when the target is not the chosen server.
    fn failover_next(&mut self) {
        let next = self.s.next_server();
        self.s.attempt = 0;
        self.s.next_try_at_ms = 0;
        let Some(next) = next else {
            self.set_gate(Gate::Held);
            self.enter(Blocked);
            return;
        };
        self.s.on_backup = next != self.s.chosen;
        self.s.active = next;
        self.s.auto_switch = true;
        self.start();
        self.enter(Switching);
    }

    // Timers, network and sleep.

    fn retry_timer_fired(&mut self, _: &Event) {
        self.s.retry_timer = false;
        self.s.next_try_at_ms = 0;
        self.start();
    }

    /// The short verification after a network change or a wake. A real round
    /// trip, and it never fails over by itself.
    fn probe(&mut self, e: &Event) {
        self.s.wake_wait = false;
        self.s.probe = if self.s.waking {
            Probe::Wake
        } else {
            Probe::NetworkChange
        };
        self.enter(Verifying);
        self.send_verify(e);
    }

    fn network_changed(&mut self, _: &Event) {
        if self.s.wake_wait {
            self.fx.push(Effect::CancelTimer {
                name: Timer::NetworkWait,
            });
            self.s.wake_wait = false;
        }
        self.fx.push(Effect::SetTimer {
            name: Timer::Debounce,
            after_ms: DEBOUNCE_MS,
        });
    }

    fn resumed(&mut self, _: &Event) {
        self.s.wake_wait = true;
        self.s.waking = true;
        self.fx.push(Effect::SetTimer {
            name: Timer::NetworkWait,
            after_ms: WAKE_WAIT_MS,
        });
    }

    // Settings and quota.

    /// The safety switches apply at once (spec): the gate follows the new kill
    /// switch setting in any phase. Auto reconnect is only read the next time
    /// something fails.
    fn settings_changed(&mut self, e: &Event) {
        let Some(settings) = &e.settings else {
            return;
        };
        self.s.kill_switch = settings.kill_switch;
        self.s.auto_reconnect = settings.auto_reconnect;
        match self.s.phase {
            Up | Starting | Verifying | Switching => self.set_gate(Gate::Armed),
            Retrying | Blocked => self.set_gate(Gate::Held),
            Idle => self.set_gate(Gate::Disarmed),
            _ => false,
        };
    }

    /// Replaces the number on Home. It changes nothing else.
    fn latency_measured(&mut self, e: &Event) {
        self.s.latency_ms = e.latency_ms;
    }

    /// The level of the active server. It never changes the phase: at the cap
    /// Charon only tells the user.
    fn quota_updated(&mut self, e: &Event) {
        if self.s.active.is_empty() || e.server_id != self.s.active {
            return;
        }
        let cap_gb = self
            .s
            .server(&e.server_id)
            .and_then(|s| s.quota.as_ref())
            .map_or(0, |q| q.cap_gb);
        // u128: a huge cap or counter must not overflow.
        let cap = u128::from(cap_gb) * 1_000_000_000;
        let counted = u128::from(e.counted_bytes);
        let level = if cap == 0 {
            QuotaLevel::QuotaNormal
        } else if counted >= cap {
            QuotaLevel::QuotaRed
        } else if counted * 100 >= cap * 80 {
            QuotaLevel::QuotaAmber
        } else {
            QuotaLevel::QuotaNormal
        };
        if level == self.s.quota_level {
            return;
        }
        let rose = level as i32 > self.s.quota_level as i32;
        self.s.quota_level = level;
        if rose {
            self.notify(if level == QuotaLevel::QuotaRed {
                NoticeKind::NoticeQuotaCap
            } else {
                NoticeKind::NoticeQuotaAmber
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::QuotaPlan;

    fn config() -> Config {
        Config {
            servers: vec![
                Server {
                    id: "SRV-01".into(),
                    quota: Some(QuotaPlan {
                        cap_gb: 100,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Server {
                    id: "SRV-02".into(),
                    ..Default::default()
                },
            ],
            chosen_server_id: "SRV-01".into(),
            settings: Some(Settings {
                kill_switch: true,
                auto_reconnect: true,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn state(phase: Phase) -> State {
        let mut s = State::new(&config(), Saved::default());
        s.phase = phase;
        s.active = "SRV-01".into();
        s
    }

    /// An input that makes no sense in the current phase changes nothing.
    #[test]
    fn impossible_input_is_ignored() {
        let s = State::new(&config(), Saved::default());
        let (next, fx) = step(&s, &Event::new(Kind::VerifyOk), 0);
        assert!(next == s && fx.is_empty());
    }

    /// Connect with no chosen server starts nothing. The UI shows "No server".
    #[test]
    fn connect_without_server_does_nothing() {
        let s = State::new(&Config::default(), Saved::default());
        let (next, fx) = step(&s, &Event::new(Kind::Connect), 0);
        assert!(next.phase == Idle && fx.is_empty());
    }

    /// A latency result that arrives outside Up belongs to a session that is gone
    /// or not yet verified, and must not change what Home shows.
    #[test]
    fn latency_only_counts_while_up() {
        let fresh = Event {
            latency_ms: 300,
            ..Event::new(Kind::LatencyMeasured)
        };
        for phase in [
            Idle, Starting, Verifying, Retrying, Switching, Stopping, Blocked,
        ] {
            let mut s = state(phase);
            s.latency_ms = 77;
            let (next, fx) = step(&s, &fresh, 1000);
            assert!(next.latency_ms == 77 && fx.is_empty(), "{phase:?}");
        }
        let (next, fx) = step(&state(Up), &fresh, 1000);
        assert!(next.latency_ms == 300 && next.phase == Up && fx.is_empty());
    }

    #[test]
    fn latency_is_forgotten_when_the_session_ends() {
        let mut s = state(Up);
        s.ever_up = true;
        s.latency_ms = 140;
        let (s, _) = step(&s, &Event::new(Kind::Disconnect), 1000);
        let (s, _) = step(&s, &Event::new(Kind::XrayStopped), 1100);
        assert_eq!(s.phase, Idle);
        assert_eq!(s.status(1200).latency_ms, 0);
    }
}
