//! What the Telemetry screen says (TelemetryDesktop board). Every number comes
//! from the service; with no session the screen says "off", never a sample.

use crate::home_view::{HomeView, QuotaTone};
use charon_core::proto::{LogSource, Phase};
use std::collections::VecDeque;

/// Five minutes of one second samples.
pub const WINDOW: usize = 300;

/// One number of the throughput or session card.
pub struct Read {
    pub label: String,
    pub value: String,
    pub unit: &'static str,
    pub dim: bool,
}

pub struct Row {
    pub label: String,
    pub note: String,
    pub value: String,
    pub unit: &'static str,
    pub dim: bool,
    pub accent: bool,
    /// The egress address is set smaller than the two numbers.
    pub small: bool,
}

pub struct Traffic {
    pub tone: QuotaTone,
    pub resets: String,
    pub used: String,
    pub of: String,
    pub down: Option<String>,
    pub up: Option<String>,
    /// Gigabytes of one block; 0 without a cap.
    pub block: u32,
    pub filled: usize,
    pub partial: bool,
    pub cap_from: String,
}

/// A session is live while the graph has samples, or the tunnel is up.
pub fn live(v: &HomeView) -> bool {
    !v.snapshot.history.is_empty() || v.snapshot.status.phase() == Phase::Up
}

pub fn fmt(v: f32) -> String {
    format!("{v:.1}")
}

/// "0:42" for 42 seconds, the board's `m:ss`.
pub fn min_sec(seconds: usize) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// "01:24:09": the session card always shows hours.
fn hms(s: i64) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The top of the axis: the smallest scale that holds the window's peak.
pub fn y_max(history: &VecDeque<(f32, f32)>) -> f32 {
    let peak = peak(history);
    [10.0, 30.0, 100.0]
        .into_iter()
        .find(|s| *s >= peak)
        .unwrap_or(300.0)
}

fn peak(history: &VecDeque<(f32, f32)>) -> f32 {
    history.iter().fold(0.0, |m, s| m.max(s.0))
}

fn collecting(history: &VecDeque<(f32, f32)>) -> bool {
    !history.is_empty() && history.len() < WINDOW
}

/// "> TELEMETRY · LIVE" above the title.
pub fn head_title(v: &HomeView) -> String {
    let (l, h) = (v.lang, &v.snapshot.history);
    let tag = if !live(v) {
        l.telemetry_tag_no_session().to_owned()
    } else if h.len() < WINDOW {
        l.telemetry_tag_collecting(min_sec(h.len()), min_sec(WINDOW))
    } else {
        l.telemetry_tag_live().to_owned()
    };
    l.telemetry_head_title(tag)
}

fn code<'a>(v: &HomeView<'a>) -> &'a str {
    v.active().map_or("—", |s| s.id.as_str())
}

/// The pill next to "Throughput".
pub fn chip(v: &HomeView) -> String {
    if live(v) {
        v.lang.telemetry_live_chip(code(v))
    } else {
        v.lang.telemetry_chip_off().into()
    }
}

/// DOWN NOW, UP NOW and the peak.
pub fn reads(v: &HomeView) -> [Read; 3] {
    let (l, h) = (v.lang, &v.snapshot.history);
    let read = |label: &str, value: String, unit, dim| Read {
        label: label.into(),
        value,
        unit,
        dim,
    };
    let last = h.back().filter(|_| live(v));
    let Some(&(down, up)) = last else {
        let off = l.home_value_off();
        return [
            l.telemetry_read_down_now(),
            l.telemetry_read_up_now(),
            l.telemetry_read_peak(),
        ]
        .map(|label| read(label, off.into(), "", true));
    };
    let peak_label = if collecting(h) {
        l.telemetry_read_peak_so_far(min_sec(h.len()))
    } else {
        l.telemetry_read_peak().into()
    };
    [
        read(l.telemetry_read_down_now(), fmt(down), " Mbps", false),
        read(l.telemetry_read_up_now(), fmt(up), " Mbps", false),
        read(&peak_label, fmt(peak(h)), " Mbps", true),
    ]
}

/// Seconds before the newest sample, as the table and the tooltip say it.
pub fn ago(v: &HomeView, seconds: usize) -> String {
    if seconds == 0 {
        v.lang.telemetry_ago_now().into()
    } else {
        v.lang.telemetry_ago(min_sec(seconds))
    }
}

/// LATENCY, SESSION and EGRESS. Latency and egress only while Up: the service
/// keeps the last ones after that.
pub fn session(v: &HomeView) -> [Row; 3] {
    let l = v.lang;
    let row = |label: &str, note: String, value: String| Row {
        label: label.into(),
        note,
        value,
        unit: "",
        dim: false,
        accent: false,
        small: false,
    };
    if !live(v) {
        let off = l.home_value_off();
        let rows = [
            (l.home_read_latency(), l.telemetry_note_no_tunnel()),
            (l.home_read_session(), l.telemetry_note_last_not_stored()),
            (l.telemetry_sess_egress(), l.telemetry_note_checked_after()),
        ];
        let mut out = rows.map(|(a, b)| Row {
            dim: true,
            ..row(a, b.into(), off.into())
        });
        out[2].small = true;
        return out;
    }
    let st = &v.snapshot.status;
    let up = st.phase() == Phase::Up;
    let latency = (up && st.latency_ms > 0).then(|| st.latency_ms.to_string());
    let egress = (up && !st.egress_address.is_empty()).then(|| st.egress_address.clone());
    let dash = || "—".to_owned();
    [
        Row {
            unit: if latency.is_some() { " ms" } else { "" },
            ..row(
                l.home_read_latency(),
                l.telemetry_note_latency().into(),
                latency.unwrap_or_else(dash),
            )
        },
        row(
            l.home_read_session(),
            l.telemetry_note_since().into(),
            v.elapsed().map_or_else(dash, hms),
        ),
        Row {
            accent: true,
            small: true,
            ..row(
                l.telemetry_sess_egress(),
                l.telemetry_note_matches(code(v)),
                egress.unwrap_or_else(dash),
            )
        },
    ]
}

/// The Monthly traffic card.
pub fn traffic(v: &HomeView) -> Traffic {
    let l = v.lang;
    let m = v.month();
    let counted = v.active().and_then(|s| v.snapshot.quotas.get(&s.id));
    let of = match (m.cap, m.used) {
        (0, _) => l.home_quota_no_cap().into(),
        (cap, None) => l.home_quota_of(cap),
        (cap, Some(used)) => {
            let percent = used / f64::from(cap) * 100.0;
            l.telemetry_quota_of_pct(cap, format!("{percent:.1}"))
        }
    };
    let gigabytes = |b: u64| format!("{:.1}", b as f64 / 1e9);
    Traffic {
        tone: m.tone,
        resets: v
            .resets_on()
            .map(|d| l.telemetry_quota_resets(d).to_uppercase())
            .unwrap_or_default(),
        used: m.used.map_or_else(|| "—".into(), |u| format!("{u:.1}")),
        of,
        down: counted.map(|q| gigabytes(q.bytes_in)),
        up: counted.map(|q| gigabytes(q.bytes_out)),
        block: m.cap / 20,
        filled: m.filled,
        partial: m.partial,
        cap_from: l.telemetry_quota_cap_from(code(v)),
    }
}

/// The line under the log: what the lines are and what they show.
pub fn note(v: &HomeView, source: LogSource) -> &'static str {
    let l = v.lang;
    match source {
        LogSource::CharonCore => l.telemetry_note_core(),
        _ if live(v) => l.telemetry_note_xray(),
        _ => l.telemetry_note_xray_off(),
    }
}

/// One line of the Xray access log, split the way the board draws it:
/// `from tcp:127.0.0.1:60883 accepted tcp:192.0.2.10:443 [tun >> proxy]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Access<'a> {
    pub udp: bool,
    pub from: &'a str,
    pub to: &'a str,
    pub accepted: bool,
}

/// None when the line is not an access line; it is then shown as it is.
pub fn access(line: &str) -> Option<Access<'_>> {
    // The leading space lets a line start with "from".
    let rest = match line.strip_prefix("from ") {
        Some(rest) => rest,
        None => line.split_once(" from ")?.1,
    };
    let mut words = rest.split_whitespace();
    let (from, status, to) = (words.next()?, words.next()?, words.next()?);
    let accepted = match status {
        "accepted" => true,
        "rejected" => false,
        _ => return None,
    };
    let split = |s: &'_ str| -> (Option<bool>, usize) {
        match s.split_once(':') {
            Some(("tcp", _)) => (Some(false), 4),
            Some(("udp", _)) => (Some(true), 4),
            _ => (None, 0),
        }
    };
    let (from_udp, from_at) = split(from);
    let (to_udp, to_at) = split(to);
    Some(Access {
        udp: from_udp.or(to_udp).unwrap_or(false),
        from: &from[from_at..],
        to: &to[to_at..],
        accepted,
    })
}

/// Cuts `s` into rows of at most `width` characters, at a space when there is
/// one. The log is set in one width letters, so this is what a wrap would do.
pub fn wrap(s: &str, width: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut rest = s;
    let width = width.max(1);
    while let Some((end, _)) = rest.char_indices().nth(width) {
        let cut = match rest[..end].rfind(' ') {
            Some(space) if space > 0 => space,
            _ => end,
        };
        rows.push(&rest[..cut]);
        rest = rest[cut..].trim_start();
    }
    rows.push(rest);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_lines() {
        let line = "from tcp:127.0.0.1:60883 accepted tcp:192.0.2.10:443 [tun >> proxy]";
        assert_eq!(
            access(line),
            Some(Access {
                udp: false,
                from: "127.0.0.1:60883",
                to: "192.0.2.10:443",
                accepted: true,
            })
        );
        let udp = "2026/01/02 03:04:05 from 10.0.0.2:5353 rejected udp:192.0.2.1:53";
        let a = access(udp).unwrap();
        assert!(a.udp && !a.accepted);
        assert_eq!((a.from, a.to), ("10.0.0.2:5353", "192.0.2.1:53"));
        assert_eq!(access("core started"), None);
        assert_eq!(access("from here to there"), None);
    }

    #[test]
    fn wraps_at_words() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("", 3), [""]);
    }

    #[test]
    fn axis_scales() {
        let h = |v: f32| VecDeque::from([(v, 0.0)]);
        assert_eq!(y_max(&h(4.0)), 10.0);
        assert_eq!(y_max(&h(31.0)), 100.0);
        assert_eq!(y_max(&h(900.0)), 300.0);
        assert_eq!(min_sec(62), "1:02");
        assert_eq!(hms(3_725), "01:02:05");
    }
}
