//! What Home says in each state, from the HomeDesktop board (`STATES`, `READ`,
//! `BN`, `armedLine`). Pure: every number comes from what the service reported,
//! and what it has not said is a dash, never a sample value.

use crate::client::Snapshot;
use crate::tr::Lang;
use crate::ui_state::UiState;
use charon_core::proto::{FailureReason, Quota, QuotaLevel, Server};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// What a button on Home does.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Do {
    Connect,
    Disconnect,
    Cancel,
    RetryNow,
    /// Lifts the kill switch hold; asked again before it is sent.
    Release,
    SwitchNow,
    MoveTo(String),
    TryServer(String),
    TurnOnAutoReconnect,
    /// Opens the sheet of servers to try.
    ChooseServer,
    OpenServers,
    OpenTelemetry,
    OpenSettings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spark {
    Down,
    Up,
}

/// One of the four readout cards.
#[derive(Debug)]
pub struct Readout {
    pub label: &'static str,
    pub value: String,
    pub unit: &'static str,
    pub note: String,
    /// Words such as "off" and "wait", in the quiet ink.
    pub dim: bool,
    /// The little line beside the number.
    pub spark: Option<Spark>,
}

#[derive(Debug)]
pub struct Hero {
    pub title: String,
    pub badge: String,
    pub line2: String,
    pub cta: String,
    pub primary: bool,
    pub act: Option<Do>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChipTone {
    Quiet,
    On,
    Hold,
    Amber,
}

#[derive(Debug)]
pub struct Chip {
    pub label: String,
    pub tone: ChipTone,
    pub pulse: bool,
}

#[derive(Debug)]
pub struct Failsafe {
    pub kill_switch: Chip,
    pub auto_reconnect: Chip,
    pub line: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum QuotaTone {
    #[default]
    Ok,
    Warn,
    Crit,
}

#[derive(Debug)]
pub struct Month {
    pub tone: QuotaTone,
    /// Gigabytes counted for the server, `None` when the service has not said.
    pub used: Option<f64>,
    pub cap: u32,
    /// Whole blocks of twenty, and whether the next one is begun.
    pub filled: usize,
    pub partial: bool,
    /// "82%" or "CAP" beside the title.
    pub chip: Option<String>,
    pub note: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

#[derive(Debug)]
pub struct Button {
    pub act: Do,
    pub label: String,
    pub primary: bool,
}

fn button(act: Do, label: impl Into<String>, primary: bool) -> Button {
    Button {
        act,
        label: label.into(),
        primary,
    }
}

#[derive(Debug)]
pub struct Banner {
    pub severity: Severity,
    pub tag: String,
    pub text: String,
    pub todo: Option<&'static str>,
    pub buttons: Vec<Button>,
    /// The "How to fix this" guide, by file name under `guides/<lang>/`.
    pub guide: Option<&'static str>,
}

pub struct HomeView<'a> {
    pub lang: Lang,
    pub snapshot: &'a Snapshot,
    pub state: UiState,
    /// The service's clock now.
    pub now_ms: i64,
    pub zone: TimeZone,
}

/// `mm:ss`, or `hh:mm:ss` from an hour on.
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    let tail = format!("{:02}:{:02}", s / 60 % 60, s % 60);
    if s >= 3600 {
        format!("{:02}:{tail}", s / 3600)
    } else {
        tail
    }
}

pub fn country_name(lang: Lang, code: &str) -> String {
    match code.to_ascii_uppercase().as_str() {
        "SG" => lang.home_country_s_g(),
        "JP" => lang.home_country_j_p(),
        "KR" => lang.home_country_k_r(),
        "FI" => lang.home_country_f_i(),
        "ID" => lang.home_country_i_d(),
        "CN" => lang.home_country_c_n(),
        "HK" => lang.home_country_h_k(),
        "TW" => lang.home_country_t_w(),
        "MY" => lang.home_country_m_y(),
        "IN" => lang.home_country_i_n(),
        "US" => lang.home_country_u_s(),
        "CA" => lang.home_country_c_a(),
        "DE" => lang.home_country_d_e(),
        "NL" => lang.home_country_n_l(),
        "GB" => lang.home_country_g_b(),
        "FR" => lang.home_country_f_r(),
        "RU" => lang.home_country_r_u(),
        "AU" => lang.home_country_a_u(),
        _ => return code.to_ascii_uppercase(),
    }
    .to_owned()
}

impl<'a> HomeView<'a> {
    pub fn servers(&self) -> &'a [Server] {
        &self.snapshot.config.servers
    }

    pub(crate) fn index_of_active(&self) -> Option<usize> {
        let st = &self.snapshot.status;
        let id = [
            &st.active_server_id,
            &st.chosen_server_id,
            &self.snapshot.config.chosen_server_id,
        ]
        .into_iter()
        .find(|id| !id.is_empty());
        self.servers()
            .iter()
            .position(|s| Some(&s.id) == id)
            .or_else(|| (!self.servers().is_empty()).then_some(0))
    }

    /// The server the screen is about.
    pub fn active(&self) -> Option<&'a Server> {
        self.index_of_active().map(|i| &self.servers()[i])
    }

    /// The server after the active one in failover order.
    fn next(&self) -> Option<&'a Server> {
        let i = self.index_of_active()?;
        self.servers().get(i + 1)
    }

    /// The server whose tries ran out, when the service moved on by itself. A
    /// move the user asked for has none.
    pub(crate) fn failed_before(&self) -> Option<&'a Server> {
        let i = self.index_of_active()?;
        (self.snapshot.status.on_backup && i > 0).then(|| &self.servers()[i - 1])
    }

    fn code(&self) -> &'a str {
        self.active().map_or("—", |s| s.id.as_str())
    }

    fn next_code(&self) -> Option<&'a str> {
        self.next().map(|s| s.id.as_str())
    }

    fn max(&self) -> u32 {
        match self.snapshot.status.max_attempts {
            0 => 5,
            n => n,
        }
    }

    fn attempt(&self) -> u32 {
        self.snapshot.status.attempt
    }

    /// Seconds in the current phase.
    pub fn elapsed(&self) -> Option<i64> {
        let since = self.snapshot.status.phase_since_ms;
        (since > 0).then(|| (self.now_ms - since).max(0) / 1000)
    }

    fn seconds_to_next_try(&self) -> i64 {
        let at = self.snapshot.status.next_try_at_ms;
        if at <= 0 {
            return 0;
        }
        ((at - self.now_ms).max(0) + 999) / 1000
    }

    fn civil(&self, ms: i64) -> Option<jiff::civil::DateTime> {
        let at = Timestamp::from_millisecond(ms).ok()?;
        Some(self.zone.to_datetime(at))
    }

    /// Hour and minute of the current phase's start.
    fn since(&self) -> Option<String> {
        let ms = self.snapshot.status.phase_since_ms;
        let t = self.civil((ms > 0).then_some(ms)?)?;
        Some(format!("{:02}:{:02}", t.hour(), t.minute()))
    }

    /// "1 Dec", "1 Des", "12 月 1 日", as on the boards.
    fn date(&self, ms: i64) -> Option<String> {
        const EN: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        const ID: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
        ];
        let t = self.civil((ms > 0).then_some(ms)?)?;
        let m = (t.month() - 1) as usize;
        Some(match self.lang {
            Lang::En => format!("{} {}", t.day(), EN[m]),
            Lang::Id => format!("{} {}", t.day(), ID[m]),
            Lang::Zh => format!("{} 月 {} 日", t.month(), t.day()),
        })
    }

    fn country(&self) -> String {
        country_name(
            self.lang,
            self.active().map_or("", |s| s.country_code.as_str()),
        )
    }

    pub fn hero(&self) -> Hero {
        use UiState::*;
        let l = self.lang;
        let st = &self.snapshot.status;
        let code = self.code();
        // No address is shown until a verification has reported one.
        let egress = match st.egress_address.as_str() {
            "" => "—",
            a => a,
        };
        let spec = |title: String,
                    badge: String,
                    line2: String,
                    cta: &str,
                    primary: bool,
                    act: Option<Do>| Hero {
            title,
            badge,
            line2,
            cta: cta.to_owned(),
            primary,
            act,
        };
        match self.state {
            Connected => spec(
                l.state_connected_title().into(),
                l.state_connected_badge().into(),
                l.state_connected_line2(egress),
                l.action_disconnect(),
                false,
                Some(Do::Disconnect),
            ),
            Verifying => spec(
                l.state_verifying_title().into(),
                l.state_verifying_badge().into(),
                l.state_verifying_line2(clock(self.elapsed().unwrap_or(0))),
                l.action_cancel(),
                false,
                Some(Do::Cancel),
            ),
            Disconnected => spec(
                l.state_disconnected_title().into(),
                l.state_disconnected_badge().into(),
                l.state_disconnected_line2().into(),
                l.action_connect(),
                true,
                Some(Do::Connect),
            ),
            Blocked => spec(
                l.state_blocked_title().into(),
                l.state_blocked_badge().into(),
                l.state_blocked_line2().into(),
                l.action_retry_now(),
                true,
                Some(Do::RetryNow),
            ),
            NoServer => spec(
                l.state_no_server_title().into(),
                l.state_no_server_badge().into(),
                l.state_no_server_line2().into(),
                l.action_add_server(),
                true,
                Some(Do::OpenServers),
            ),
            Reconnecting => spec(
                l.state_reconnecting_title().into(),
                l.state_reconnecting_badge(self.attempt(), self.max()),
                l.state_reconnecting_line2(code, self.seconds_to_next_try()),
                l.action_cancel(),
                false,
                Some(Do::Cancel),
            ),
            ReconnectingHeld => spec(
                l.state_reconnecting_held_title().into(),
                l.state_reconnecting_held_badge(self.attempt(), self.max()),
                l.state_reconnecting_held_line2(
                    self.attempt(),
                    self.max(),
                    self.seconds_to_next_try(),
                ),
                l.action_release(),
                false,
                Some(Do::Release),
            ),
            Switching => spec(
                l.state_switching_title(code),
                l.state_switching_badge().into(),
                match self.failed_before() {
                    Some(failed) => l.state_switching_line2(&failed.id, code),
                    None => l.state_switching_line2_chosen(code),
                },
                l.action_cancel(),
                false,
                Some(Do::Cancel),
            ),
            OnBackup => spec(
                l.state_on_backup_title().into(),
                l.state_on_backup_badge().into(),
                l.state_on_backup_line2(egress, code),
                l.action_disconnect(),
                false,
                Some(Do::Disconnect),
            ),
            CouldNotReach => spec(
                l.state_could_not_reach_title(code),
                l.state_could_not_reach_badge().into(),
                self.failure_short().into(),
                l.action_retry(),
                false,
                Some(Do::Connect),
            ),
            TunnelLost => spec(
                l.state_tunnel_lost_title().into(),
                l.state_tunnel_lost_badge().into(),
                l.state_tunnel_lost_line2().into(),
                l.action_connect(),
                true,
                Some(Do::Connect),
            ),
            WakingUp => spec(
                l.state_waking_up_title().into(),
                l.state_waking_up_badge().into(),
                l.state_waking_up_line2(code),
                l.action_cancel(),
                false,
                Some(Do::Cancel),
            ),
            CheckingNetwork => spec(
                l.state_checking_network_title().into(),
                l.state_checking_network_badge().into(),
                l.state_checking_network_line2().into(),
                l.action_disconnect(),
                false,
                Some(Do::Disconnect),
            ),
            Disconnecting => spec(
                l.state_disconnecting_title().into(),
                l.state_disconnecting_badge().into(),
                l.state_disconnecting_line2().into(),
                "...",
                false,
                None,
            ),
        }
    }

    pub fn readouts(&self) -> [Readout; 4] {
        use UiState::*;
        let l = self.lang;
        let st = &self.snapshot.status;
        let code = self.code();
        let session_clock = self.elapsed().map_or_else(|| "—".to_owned(), clock);

        let lat = l.home_read_latency();
        let down = l.home_read_down();
        let up = l.home_read_up();
        let ses = l.home_read_session();

        let card = |label: &'static str, value: String, unit: &'static str, note: String| Readout {
            label,
            value,
            unit,
            note,
            dim: false,
            spark: None,
        };
        let word = |label, value: &str, note: &str| Readout {
            dim: true,
            ..card(label, value.to_owned(), "", note.to_owned())
        };
        let wait = |label, note| word(label, l.home_value_wait(), note);
        let off = |label, note| word(label, l.home_value_off(), note);
        let direct = |label| {
            word(
                label,
                l.home_value_direct(),
                l.home_note_not_through_charon(),
            )
        };
        let held = |label| {
            card(
                label,
                "0.0".into(),
                "Mbps",
                l.home_note_held_by_kill_switch().into(),
            )
        };
        let speed = |label, bps: Option<u64>, series| {
            let (value, unit) = match bps {
                Some(bps) => (format!("{:.1}", bps as f64 / 1e6), "Mbps"),
                None => ("—".into(), ""),
            };
            Readout {
                spark: Some(series),
                ..card(label, value, unit, l.home_note_last60().into())
            }
        };
        let session = |note: String| card(ses, session_clock.clone(), "", note);
        let tunnel = |note: &str| {
            [
                wait(lat, l.home_note_measured_after_verify()),
                wait(down, l.home_note_no_tunnel_yet()),
                wait(up, l.home_note_no_tunnel_yet()),
                session(note.to_owned()),
            ]
        };

        match self.state {
            Connected | CheckingNetwork | OnBackup => {
                let backup = self.state == OnBackup;
                let note = if backup {
                    l.home_note_latency_server(code)
                } else {
                    l.home_note_latency_live().into()
                };
                let latency = match st.latency_ms {
                    0 => card(lat, "—".into(), "", note),
                    ms => card(lat, ms.to_string(), "ms", note),
                };
                let tp = self.snapshot.throughput.as_ref();
                let note = match self.since() {
                    None => String::new(),
                    Some(t) if backup => l.home_note_on_server_since(code, t),
                    Some(t) => l.home_note_connected_since(t),
                };
                [
                    latency,
                    speed(down, tp.map(|t| t.down_bps), Spark::Down),
                    speed(up, tp.map(|t| t.up_bps), Spark::Up),
                    session(note),
                ]
            }
            Verifying => tunnel(l.home_note_connecting_for()),
            WakingUp => tunnel(l.home_note_waking_up_for()),
            Switching => tunnel(l.home_note_without_tunnel()),
            Reconnecting | ReconnectingHeld => {
                let lost = word(lat, l.home_value_lost(), &l.home_note_no_reply(code));
                let again = session(l.home_note_reconnecting_for().into());
                if self.state == Reconnecting {
                    [lost, direct(down), direct(up), again]
                } else {
                    [lost, held(down), held(up), again]
                }
            }
            Blocked => [
                off(lat, l.home_note_tunnel_down()),
                held(down),
                held(up),
                session(l.home_note_traffic_held_for().into()),
            ],
            TunnelLost => [
                off(lat, l.home_note_tunnel_stopped()),
                direct(down),
                direct(up),
                off(ses, l.home_note_auto_reconnect_off()),
            ],
            CouldNotReach => [
                off(lat, self.failure_short()),
                off(down, l.home_note_no_tunnel()),
                off(up, l.home_note_no_tunnel()),
                off(ses, l.home_note_nothing_sent()),
            ],
            NoServer => [
                off(lat, l.home_note_no_server_yet()),
                off(down, l.home_note_no_server_yet()),
                off(up, l.home_note_no_server_yet()),
                off(ses, l.home_note_no_sessions_yet()),
            ],
            Disconnected | Disconnecting => [
                off(lat, l.home_note_no_tunnel()),
                off(down, l.home_note_no_tunnel()),
                off(up, l.home_note_no_tunnel()),
                off(ses, l.home_note_last_session_not_stored()),
            ],
        }
    }

    /// The note under the active node, empty when the board says nothing.
    pub fn node_note(&self) -> String {
        use UiState::*;
        let l = self.lang;
        let code = self.code();
        match self.state {
            Connected | CheckingNetwork => l.home_node_switch_disconnect().into(),
            Verifying | WakingUp => l.home_node_switch_cancel().into(),
            Disconnected | TunnelLost => l.home_node_tap_connect().into(),
            CouldNotReach => l.home_node_nothing_sent().into(),
            Blocked => l.home_node_pick_or_release().into(),
            Reconnecting | ReconnectingHeld => self
                .next_code()
                .map_or_else(String::new, |n| l.home_node_after_failed(self.max(), n)),
            Switching => match (self.failed_before(), self.index_of_active()) {
                (Some(_), Some(i)) => l.home_node_failover_picked(i + 1),
                _ => l.home_node_you_picked(code),
            },
            OnBackup => l.home_node_stays_on_backup(code),
            NoServer | Disconnecting => String::new(),
        }
    }

    /// The line under the greeting.
    pub fn crossing(&self) -> String {
        use UiState::*;
        let l = self.lang;
        match self.state {
            Connected | CheckingNetwork | OnBackup => l.home_cross_crosses(self.country()),
            Verifying | WakingUp => l.home_cross_getting_ready(self.country()),
            Reconnecting => l.home_cross_waiting_direct().into(),
            ReconnectingHeld => l.home_cross_waiting_held().into(),
            Switching => l.home_cross_changing(self.country()),
            Blocked => l.home_cross_held_choose().into(),
            CouldNotReach => l.home_cross_never_left().into(),
            NoServer => l.home_cross_no_server().into(),
            Disconnected | TunnelLost | Disconnecting => l.home_cross_stays().into(),
        }
    }

    pub fn failsafe(&self) -> Failsafe {
        use UiState::*;
        let l = self.lang;
        let ui = self.state;
        let settings = self.snapshot.config.settings.as_ref();
        let ks_on = settings.map_or(self.snapshot.status.kill_switch_on, |s| s.kill_switch);
        let ar_on = settings.is_none_or(|s| s.auto_reconnect);
        let armed = u8::from(ks_on) + u8::from(ar_on);

        let chip = |label: &str, tone| Chip {
            label: label.to_owned(),
            tone,
            pulse: false,
        };
        let switch = |on| {
            if on {
                chip(l.home_chip_on(), ChipTone::On)
            } else {
                chip(l.home_chip_off(), ChipTone::Quiet)
            }
        };
        let kill_switch = if matches!(ui, Blocked | ReconnectingHeld) {
            chip(l.home_chip_holding(), ChipTone::Hold)
        } else {
            switch(ks_on)
        };
        let auto_reconnect = match ui {
            Reconnecting | ReconnectingHeld => Chip {
                label: l.home_chip_try(self.attempt(), self.max()),
                tone: ChipTone::Amber,
                pulse: true,
            },
            Switching => Chip {
                pulse: true,
                ..chip(l.home_chip_next(), ChipTone::Amber)
            },
            _ => switch(ar_on),
        };
        let line = match (ui, self.since()) {
            (TunnelLost, _) => l.home_armed_direct(armed),
            (Blocked | ReconnectingHeld, _) => l.home_armed_holding(armed),
            (Reconnecting, _) => l.home_armed_retry(armed, self.attempt(), self.max()),
            (Switching, _) => l.home_armed_tries_failed(self.max()),
            (OnBackup, Some(t)) => l.home_armed_failed_over(armed, t),
            _ => l.home_armed(armed),
        };
        Failsafe {
            kill_switch,
            auto_reconnect,
            line,
        }
    }

    /// The active server's counters, when the service has sent them.
    fn quota(&self) -> Option<&'a Quota> {
        self.snapshot.quotas.get(&self.active()?.id)
    }

    /// The day the quota starts again.
    pub fn resets_on(&self) -> Option<String> {
        self.date(self.quota()?.resets_at_ms)
    }

    pub fn month(&self) -> Month {
        let l = self.lang;
        let cap = self
            .active()
            .and_then(|s| s.quota.as_ref())
            .map_or(0, |q| q.cap_gb);
        // Decimal gigabytes: 1 GB is 1,000,000,000 bytes.
        let used = self.quota().map(|q| q.counted_bytes as f64 / 1e9);
        let tone = match self.quota().map(|q| q.level()) {
            Some(QuotaLevel::QuotaRed) => QuotaTone::Crit,
            Some(QuotaLevel::QuotaAmber) => QuotaTone::Warn,
            _ => QuotaTone::Ok,
        };
        let blocks = match used {
            Some(used) if cap > 0 => used / (f64::from(cap) / 20.0),
            _ => 0.0,
        };
        let filled = (blocks.floor().max(0.0) as usize).min(20);
        let date = self.resets_on();
        let block = cap / 20;
        let note = match (cap, tone, date) {
            (0, _, _) => l.home_quota_no_cap().into(),
            (_, QuotaTone::Crit, Some(d)) => l.home_quota_note_cap(d),
            (_, QuotaTone::Crit, None) => l.home_quota_chip_cap().into(),
            (_, QuotaTone::Warn, Some(d)) => l.home_quota_note_amber(d),
            (_, QuotaTone::Ok, Some(d)) => l.home_quota_note(d, block),
            (_, _, None) => l.home_quota_block(block),
        };
        let chip = match (tone, used) {
            (QuotaTone::Crit, _) => Some(l.home_quota_chip_cap().to_owned()),
            (QuotaTone::Warn, Some(used)) if cap > 0 => {
                Some(format!("{:.0}%", used / f64::from(cap) * 100.0))
            }
            _ => None,
        };
        Month {
            tone,
            used,
            cap,
            filled,
            partial: filled < 20 && blocks - filled as f64 > 0.1,
            chip,
            note,
        }
    }

    /// The one banner the board would show: held and critical first, then amber,
    /// then the information line.
    pub fn banner(&self) -> Option<Banner> {
        use UiState::*;
        let l = self.lang;
        let code = self.code();
        let next = self.next_code();
        let month = self.month();
        let banner = |severity, tag: String, text: String, buttons| {
            Some(Banner {
                severity,
                tag,
                text,
                todo: None,
                buttons,
                guide: None,
            })
        };

        match self.state {
            Blocked => {
                return banner(
                    Severity::Critical,
                    l.home_banner_blocked_tag().into(),
                    l.blocked_banner_body().into(),
                    vec![
                        button(Do::RetryNow, l.action_retry_now(), true),
                        button(Do::ChooseServer, l.blocked_action_choose_server(), false),
                        button(Do::Release, l.action_release(), false),
                    ],
                );
            }
            ReconnectingHeld => {
                let mut buttons = Vec::new();
                if next.is_some() {
                    buttons.push(button(Do::SwitchNow, l.action_switch_now(), false));
                }
                buttons.push(button(Do::Release, l.action_release(), false));
                let text = match next {
                    Some(n) => l.home_banner_held_text(code, n),
                    None => l.home_banner_held_text_last(code),
                };
                let tag = l.home_banner_held_tag(self.attempt(), self.max());
                return banner(Severity::Critical, tag, text, buttons);
            }
            _ => {}
        }
        if month.tone == QuotaTone::Crit && self.active().is_some() {
            let buttons = next
                .map(|n| button(Do::MoveTo(n.to_owned()), l.home_action_move_to(n), false))
                .into_iter()
                .collect();
            return banner(
                Severity::Critical,
                l.home_banner_cap_tag(code),
                l.home_banner_cap_text(format!("{:.0}", month.used.unwrap_or(0.0))),
                buttons,
            );
        }
        match self.state {
            CouldNotReach => return Some(self.could_not_reach()),
            Reconnecting => {
                let buttons = next
                    .map(|_| button(Do::SwitchNow, l.action_switch_now(), false))
                    .into_iter()
                    .collect();
                let text = match next {
                    Some(n) => l.home_banner_reconnect_text(code, n),
                    None => l.home_banner_reconnect_text_last(code),
                };
                let tag = l.home_banner_reconnect_tag(self.attempt(), self.max());
                return banner(Severity::Warning, tag, text, buttons);
            }
            Switching => {
                if let Some(failed) = self.failed_before() {
                    return banner(
                        Severity::Warning,
                        l.home_banner_failover_tag(&failed.id),
                        l.home_banner_failover_text(&failed.id, self.max(), self.max() * 5, code),
                        Vec::new(),
                    );
                }
            }
            TunnelLost => {
                return banner(
                    Severity::Warning,
                    l.home_banner_tunnel_lost_tag().into(),
                    l.reason_tunnel_lost_desc().into(),
                    vec![
                        button(Do::Connect, l.action_connect(), true),
                        button(
                            Do::TurnOnAutoReconnect,
                            l.home_action_turn_on_auto_reconnect(),
                            false,
                        ),
                    ],
                );
            }
            _ => {}
        }
        if month.tone == QuotaTone::Warn
            && month.cap > 0
            && let Some(used) = month.used
        {
            let percent = format!("{:.0}", used / f64::from(month.cap) * 100.0);
            let used = format!("{used:.1}");
            let text = match self.resets_on() {
                Some(d) => l.home_banner_quota_text(used, month.cap, d),
                None => l.home_banner_quota_text_no_date(used, month.cap),
            };
            return banner(
                Severity::Warning,
                l.home_banner_quota_tag(percent, code),
                text,
                vec![button(Do::OpenTelemetry, l.home_action_see_usage(), false)],
            );
        }
        if self.state == OnBackup
            && let Some(primary) = self.failed_before()
        {
            let since = self.since().unwrap_or_else(|| "—".into());
            return banner(
                Severity::Info,
                l.home_banner_backup_tag(code),
                l.home_banner_backup_text(&primary.id, since, code),
                vec![button(
                    Do::TryServer(primary.id.clone()),
                    l.home_action_try(&primary.id),
                    false,
                )],
            );
        }
        None
    }

    fn failure_short(&self) -> &'static str {
        use FailureReason::*;
        let l = self.lang;
        match self.snapshot.status.last_failure() {
            FailureRealityHandshake => l.reason_handshake_failed(),
            FailureEgressMismatch => l.reason_egress_mismatch(),
            FailureDnsNotTunnelled => l.reason_dns_not_tunnelled(),
            FailureAdapterFailed | FailureAdapterLost => l.reason_adapter_failed(),
            FailurePortInUse => l.reason_port_in_use(),
            FailureConfigRejected => l.reason_config_rejected(),
            FailureXrayExited => l.reason_xray_exited(),
            FailureGateFailed => l.reason_gate_failed(),
            FailureLikelyBlocked => l.reason_likely_blocked(),
            FailurePortRefused => l.reason_port_refused(),
            FailureNameUnresolved => l.reason_name_unresolved(),
            _ => l.reason_no_answer(),
        }
    }

    fn could_not_reach(&self) -> Banner {
        use FailureReason::*;
        let l = self.lang;
        let code = self.code();
        let port = match self.active().map_or(0, |s| s.port) {
            0 => 443,
            p => p,
        };
        let edit = || button(Do::OpenServers, l.home_action_edit_server(), false);
        let choose = || button(Do::ChooseServer, l.blocked_action_choose_server(), false);
        const A4: &str = "a4-reality-keys-and-sni.md";
        const A5: &str = "a5-could-not-reach.md";
        const A7: &str = "a7-kill-switch-and-boot.md";
        const B10: &str = "b10-troubleshooting.md";

        let (cause, todo, other, guide) = match self.snapshot.status.last_failure() {
            FailureRealityHandshake => (
                l.home_cause_handshake().to_owned(),
                Some(l.home_todo_handshake()),
                Some(edit()),
                A4,
            ),
            FailureEgressMismatch => (
                l.home_cause_egress(code),
                Some(l.home_todo_egress()),
                None,
                B10,
            ),
            FailureDnsNotTunnelled => (
                l.home_cause_dns().to_owned(),
                Some(l.home_todo_dns()),
                Some(button(
                    Do::OpenSettings,
                    l.home_action_dns_settings(),
                    false,
                )),
                B10,
            ),
            FailureAdapterFailed | FailureAdapterLost => (
                l.home_cause_adapter().to_owned(),
                Some(l.home_todo_adapter()),
                None,
                B10,
            ),
            FailurePortInUse => (
                l.home_cause_port().to_owned(),
                Some(l.home_todo_port()),
                None,
                B10,
            ),
            FailureConfigRejected => (
                l.home_cause_config(code),
                Some(l.home_todo_config()),
                Some(edit()),
                B10,
            ),
            // The boards do not name these two. Say what the core said.
            FailureXrayExited => (l.reason_xray_exited().to_owned(), None, None, B10),
            FailureGateFailed => (l.reason_gate_failed().to_owned(), None, None, A7),
            // Check 1 says why: ping but no TCP (likely blocked), the port
            // refused, or the name did not resolve.
            FailureLikelyBlocked => (
                l.home_cause_blocked(code, port),
                Some(l.home_todo_blocked()),
                Some(choose()),
                A5,
            ),
            FailurePortRefused => (
                l.home_cause_refused(code, port),
                Some(l.home_todo_refused()),
                None,
                A5,
            ),
            FailureNameUnresolved => (
                l.home_cause_unresolved(code),
                Some(l.home_todo_unresolved()),
                Some(edit()),
                A5,
            ),
            _ => (
                l.home_cause_no_answer(code),
                Some(l.home_todo_no_answer()),
                Some(choose()),
                A5,
            ),
        };
        let mut buttons = vec![button(Do::Connect, l.action_retry(), true)];
        buttons.extend(other);
        Banner {
            severity: Severity::Warning,
            tag: l.home_banner_reach_tag(code),
            text: cause,
            todo,
            buttons,
            guide: Some(guide),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use charon_core::machine::{State, step};
    use charon_core::scenario;

    fn view(snapshot: &Snapshot, state: UiState, now_ms: i64) -> HomeView<'_> {
        HomeView {
            lang: Lang::En,
            snapshot,
            state,
            now_ms,
            zone: TimeZone::UTC,
        }
    }

    /// Calls every part of the screen for every step of every scenario.
    fn each_step(mut see: impl FnMut(&str, &HomeView)) {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let sc = scenario::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let mut state = State::new(&sc.config, sc.saved.clone());
            for s in &sc.steps {
                state = step(&state, &s.input, s.at_ms).0;
                let snapshot = Snapshot {
                    status: state.status(s.at_ms),
                    config: sc.config.clone(),
                    ..Default::default()
                };
                let ui = UiState::project(&snapshot.status, !sc.config.servers.is_empty());
                see(&name, &view(&snapshot, ui, s.at_ms));
            }
        }
    }

    #[test]
    fn every_scenario_state_has_a_coherent_screen() {
        each_step(|name, v| {
            let hero = v.hero();
            assert!(!hero.title.is_empty() && !hero.badge.is_empty(), "{name}");
            assert_eq!(hero.act.is_none(), v.state == UiState::Disconnecting);
            for r in v.readouts() {
                assert!(!r.value.is_empty(), "{name} {r:?}");
            }
            v.failsafe();
            v.month();
            v.crossing();
            v.node_note();
            // Held traffic is always explained, with a way to let it go.
            if matches!(v.state, UiState::Blocked | UiState::ReconnectingHeld) {
                let b = v.banner().expect("a banner while held");
                assert_eq!(b.severity, Severity::Critical, "{name}");
                assert!(b.buttons.iter().any(|x| x.act == Do::Release), "{name}");
            }
            // Nothing is claimed as measured while there is no tunnel.
            if v.state.family() != crate::ui_state::Family::Connected {
                assert!(v.readouts()[0].unit.is_empty(), "{name}");
            }
        });
    }

    fn two_servers() -> Snapshot {
        let server = |id: &str| Server {
            id: id.into(),
            country_code: "SG".into(),
            quota: Some(charon_core::proto::QuotaPlan {
                cap_gb: 2000,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut s = Snapshot::default();
        s.config.servers = vec![server("SRV-01"), server("SRV-02")];
        s
    }

    #[test]
    fn a_near_cap_month_warns_and_fills_its_blocks() {
        let mut s = two_servers();
        s.quotas.insert(
            "SRV-01".into(),
            Quota {
                server_id: "SRV-01".into(),
                counted_bytes: 1_640_000_000_000,
                level: QuotaLevel::QuotaAmber as i32,
                // 1 December 2026, 00:00 UTC.
                resets_at_ms: 1_796_083_200_000,
                ..Default::default()
            },
        );
        let v = view(&s, UiState::Disconnected, 0);
        let m = v.month();
        assert_eq!((m.tone, m.filled, m.partial), (QuotaTone::Warn, 16, true));
        assert_eq!(m.chip.as_deref(), Some("82%"));
        assert_eq!(v.resets_on().as_deref(), Some("1 Dec"));
        let b = v.banner().unwrap();
        assert_eq!(b.severity, Severity::Warning);
        assert_eq!(b.buttons[0].act, Do::OpenTelemetry);
    }

    #[test]
    fn a_failed_primary_is_offered_again_from_the_backup() {
        let mut s = two_servers();
        s.status.on_backup = true;
        s.status.active_server_id = "SRV-02".into();
        let v = view(&s, UiState::OnBackup, 0);
        let b = v.banner().unwrap();
        assert_eq!(b.severity, Severity::Info);
        assert_eq!(b.buttons[0].act, Do::TryServer("SRV-01".into()));
    }

    #[test]
    fn the_clock_shows_hours_only_when_there_are_some() {
        assert_eq!(clock(-3), "00:00");
        assert_eq!(clock(65), "01:05");
        assert_eq!(clock(3 * 3600 + 7), "03:00:07");
    }
}
