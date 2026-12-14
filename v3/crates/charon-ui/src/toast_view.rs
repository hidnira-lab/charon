//! The Windows notifications of the NotifyWindows board as data and as the XML
//! Windows takes. Ported from v2 (`tray_toast.dart`, `windows_toast.dart`).
//!
//! A button hands its action straight back to the running window, so nothing
//! goes through a protocol link.

use crate::home_view::HomeView;
use crate::tray_view::next_server;
use crate::ui_state::UiState;
use charon_core::proto::{Notice, NoticeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Reconnecting,
    Reconnected,
    MovedToBackup,
    TrafficHeld,
    TunnelLost,
    LikelyBlocked,
    QuotaAmber,
    QuotaCap,
}

impl Kind {
    /// One notification per kind: the next one replaces it.
    pub fn tag(self) -> String {
        format!("{self:?}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    SwitchNow,
    Stop,
    /// Move to this server.
    Try(String),
    Open,
    RetryNow,
    Release,
    Connect,
    SeeUsage,
    Dismiss,
}

impl Act {
    pub fn argument(&self) -> String {
        match self {
            Self::Try(server) => format!("try:{server}"),
            other => format!("{other:?}"),
        }
    }

    pub fn from_argument(s: &str) -> Option<Self> {
        if let Some(server) = s.strip_prefix("try:") {
            return (server.len() <= 64).then(|| Self::Try(server.into()));
        }
        [
            Self::SwitchNow,
            Self::Stop,
            Self::Open,
            Self::RetryNow,
            Self::Release,
            Self::Connect,
            Self::SeeUsage,
            Self::Dismiss,
        ]
        .into_iter()
        .find(|a| a.argument() == s)
    }
}

#[derive(Debug)]
pub struct Spec {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// What the lock screen may show.
    pub public: &'static str,
    /// The words over and under the bar, and how full it is.
    pub progress: Option<(String, String, f32)>,
    pub buttons: Vec<(Act, String)>,
    /// Stays on screen until answered.
    pub stays: bool,
    pub sound: bool,
}

impl Spec {
    fn new(kind: Kind, title: String, body: String, public: &'static str) -> Self {
        Self {
            kind,
            title,
            body,
            public,
            progress: None,
            buttons: Vec::new(),
            stays: false,
            sound: false,
        }
    }
}

fn max_attempts(view: &HomeView) -> u32 {
    match view.snapshot.status.max_attempts {
        0 => 5,
        n => n,
    }
}

fn code<'a>(view: &HomeView<'a>) -> &'a str {
    view.active().map_or("—", |s| s.id.as_str())
}

/// The notification of a retry, which lasts as long as the retry does.
pub fn reconnecting(view: &HomeView) -> Option<Spec> {
    if view.state != UiState::Reconnecting {
        return None;
    }
    let l = view.lang;
    let st = &view.snapshot.status;
    let (code, max) = (code(view), max_attempts(view));
    let next = next_server(view);
    let wait = st.next_try_at_ms - view.now_ms;
    let value = if st.next_try_at_ms > 0 {
        l.toast_next_in((wait.max(0) + 999) / 1000)
    } else {
        String::new()
    };
    let mut spec = Spec::new(
        Kind::Reconnecting,
        l.toast_reconnecting_title(code),
        l.toast_reconnecting_body(code),
        l.toast_public_reconnecting(),
    );
    spec.progress = Some((
        l.toast_try_of(st.attempt, max),
        value,
        st.attempt as f32 / max as f32,
    ));
    if let Some(n) = next {
        spec.buttons
            .push((Act::SwitchNow, l.toast_switch_to(&n.id)));
    }
    spec.buttons.push((Act::Stop, l.toast_stop().into()));
    Some(spec)
}

pub fn for_notice(view: &HomeView, notice: &Notice) -> Option<Spec> {
    let l = view.lang;
    let code = code(view);
    let next = next_server(view);
    let server = view.active();
    let open = (Act::Open, l.tray_open_app().to_owned());
    let dismiss = (Act::Dismiss, l.toast_dismiss().to_owned());
    let spec = match notice.kind() {
        NoticeKind::NoticeReconnected => Spec::new(
            Kind::Reconnected,
            l.toast_back_title(code),
            l.toast_back_body_plain().into(),
            l.toast_public_connected(),
        ),
        NoticeKind::NoticeMovedToBackup => {
            let failed = view.failed_before();
            let mut spec = Spec::new(
                Kind::MovedToBackup,
                l.toast_moved_title(code),
                l.toast_moved_body(failed.map_or("—", |f| f.id.as_str()), max_attempts(view)),
                l.toast_public_connected(),
            );
            if let Some(f) = failed {
                spec.buttons
                    .push((Act::Try(f.id.clone()), l.toast_try(&f.id)));
            }
            spec.buttons.push(open);
            spec
        }
        NoticeKind::NoticeTrafficHeld => {
            let mut spec = Spec::new(
                Kind::TrafficHeld,
                l.tray_tip_held().into(),
                l.toast_held_body().into(),
                l.toast_public_held(),
            );
            (spec.stays, spec.sound) = (true, true);
            spec.buttons = vec![
                (Act::RetryNow, l.action_retry_now().into()),
                (Act::Release, l.tray_btn_release().into()),
            ];
            spec
        }
        NoticeKind::NoticeTunnelLost => {
            let mut spec = Spec::new(
                Kind::TunnelLost,
                l.state_tunnel_lost_title().into(),
                l.toast_lost_body().into(),
                l.toast_public_lost(),
            );
            spec.stays = true;
            spec.buttons = vec![(Act::Connect, l.action_connect().into()), open];
            spec
        }
        NoticeKind::NoticeLikelyBlocked => {
            let port = server.map_or(443, |s| s.port);
            let mut spec = Spec::new(
                Kind::LikelyBlocked,
                l.stp_fail_title_blocked(code),
                l.toast_blocked_body(code, port),
                l.toast_public_blocked(),
            );
            spec.stays = true;
            if let Some(n) = next {
                spec.buttons
                    .push((Act::Try(n.id.clone()), l.toast_move_to(&n.id)));
            }
            spec.buttons.push(open);
            spec
        }
        NoticeKind::NoticeQuotaAmber | NoticeKind::NoticeQuotaCap => {
            let cap = server
                .and_then(|s| s.quota.as_ref())
                .map_or(0, |q| q.cap_gb);
            if cap == 0 {
                return None;
            }
            let used = server
                .and_then(|s| view.snapshot.quotas.get(&s.id))
                .map(|q| q.counted_bytes as f64 / 1e9);
            let at_cap = notice.kind() == NoticeKind::NoticeQuotaCap;
            let fraction = match used {
                Some(u) if !at_cap => (u / f64::from(cap)).clamp(0.0, 1.0),
                _ => 1.0,
            };
            let mut spec = Spec::new(
                if at_cap {
                    Kind::QuotaCap
                } else {
                    Kind::QuotaAmber
                },
                if at_cap {
                    l.toast_cap_title(code, cap)
                } else {
                    l.toast_quota_title(code, (fraction * 100.0).round() as u32)
                },
                if at_cap {
                    l.toast_cap_body().into()
                } else {
                    l.toast_quota_body(cap)
                },
                l.toast_public_usage(),
            );
            (spec.stays, spec.sound) = (at_cap, at_cap);
            let shown = match used {
                _ if at_cap => cap.to_string(),
                Some(u) => format!("{u:.1}"),
                None => "—".into(),
            };
            spec.progress = Some((
                l.toast_this_month().into(),
                l.toast_usage(shown, cap),
                fraction as f32,
            ));
            spec.buttons = if at_cap {
                next.map(|n| (Act::Try(n.id.clone()), l.toast_move_to(&n.id)))
                    .into_iter()
                    .chain([dismiss])
                    .collect()
            } else {
                vec![(Act::SeeUsage, l.toast_see_usage().into()), dismiss]
            };
            spec
        }
        NoticeKind::NoticeUnspecified => return None,
    };
    Some(spec)
}

/// Text inside XML; characters XML does not allow are dropped.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c < ' ' || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// `locked` keeps to the public line: no names, no buttons.
pub fn xml(spec: &Spec, locked: bool) -> String {
    let (title, body) = if locked {
        ("Charon", spec.public)
    } else {
        (spec.title.as_str(), spec.body.as_str())
    };
    let buttons: &[(Act, String)] = if locked { &[] } else { &spec.buttons };
    let stays = if spec.stays && !buttons.is_empty() {
        " scenario=\"reminder\""
    } else {
        ""
    };
    let mut x = format!(
        "<toast launch=\"{}\"{stays}><visual><binding template=\"ToastGeneric\">\
         <text>{}</text><text>{}</text>",
        Act::Open.argument(),
        escape(title),
        escape(body),
    );
    if let Some((over, under, fraction)) = spec.progress.as_ref().filter(|_| !locked) {
        let under = if under.is_empty() { " " } else { under };
        x += &format!(
            "<progress title=\"{}\" value=\"{:.2}\" valueStringOverride=\"{}\" status=\" \"/>",
            escape(over),
            fraction.clamp(0.0, 1.0),
            escape(under),
        );
    }
    x += "</binding></visual>";
    if !buttons.is_empty() {
        x += "<actions>";
        for (act, label) in buttons {
            x += &format!(
                "<action content=\"{}\" arguments=\"{}\"/>",
                escape(label),
                escape(&act.argument()),
            );
        }
        x += "</actions>";
    }
    x += if spec.sound && !locked {
        "<audio src=\"ms-winsoundevent:Notification.Default\"/>"
    } else {
        "<audio silent=\"true\"/>"
    };
    x + "</toast>"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_screen_shows_only_the_public_line() {
        let mut spec = Spec::new(
            Kind::TrafficHeld,
            "Traffic held <SRV-01>".into(),
            "a & b".into(),
            "Charon needs attention",
        );
        spec.stays = true;
        spec.buttons = vec![(Act::Release, "Release".into())];
        let open = xml(&spec, false);
        assert!(open.contains("&lt;SRV-01&gt;") && open.contains("a &amp; b"));
        assert!(open.contains("scenario=\"reminder\"") && open.contains("Release"));
        let locked = xml(&spec, true);
        assert!(!locked.contains("SRV-01") && !locked.contains("<actions>"));
        assert!(locked.contains("Charon needs attention"));
    }

    #[test]
    fn arguments_come_back_as_actions() {
        for a in [Act::Open, Act::Stop, Act::Try("SRV-02".into())] {
            assert_eq!(Act::from_argument(&a.argument()), Some(a));
        }
        assert_eq!(Act::from_argument("charon://act"), None);
    }
}
