//! The pages behind About: privacy and network, licences and the diagnostics
//! export (boards: Trust*). Also the header those pages and Updates share.

use crate::client::Snapshot;
use crate::form;
use crate::paint::{self, bold, label, line, mono, sans, semibold, wrapped};
use crate::pixel;
use crate::shell::{area, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use charon_core::proto::{LogLine, Phase, SplitMode};
use eframe::egui::{
    self, Align2, Color32, Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use jiff::tz::TimeZone;

/// "> CRUMB" and the page title. True when the crumb was pressed to go back.
pub fn header(ui: &Ui, c: &Colors, crumb: &str, title: &str) -> bool {
    let p = ui.painter();
    let words = format!("> {crumb}");
    let shown = label(p, 96.0, 61.0, &words, c.text3);
    let anchor = Align2::LEFT_CENTER;
    let at = pos2(96.0, 86.0);
    text(p, at, anchor, title, semibold(22.0), c.text, -0.33);
    area(ui, shown.expand(4.0), "back", crumb).clicked()
}

/// A scrolling column under the header. `body` gets the top and gives where it
/// ended.
fn page(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui, f32) -> f32) {
    let view = rect(96.0, 113.0, 918.0, 635.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(view), |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        ui.set_clip_rect(view);
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .show(ui, |ui| {
                let top = ui.cursor().top();
                let end = body(ui, top);
                let all = Rect::from_min_max(pos2(96.0, top), pos2(1000.0, end));
                ui.allocate_rect(all, Sense::hover());
            });
    });
}

/// Wrapped words at `at`. Gives their height.
fn words(p: &Painter, at: egui::Pos2, s: &str, font: egui::FontId, color: Color32, w: f32) -> f32 {
    let galley = wrapped(p, s, font, color, w, 6, 18.0, 0.0);
    let height = galley.size().y;
    p.galley(at, galley, color);
    height
}

/// An outlined link pill at `at`. Gives its width and whether it was pressed.
fn link_pill(ui: &Ui, c: &Colors, at: egui::Pos2, name: &str) -> (f32, bool) {
    let p = ui.painter();
    let w = paint::pill_width(p, name, bold(12.0), 14.0);
    let r = Rect::from_min_size(at, vec2(w, 34.0));
    let response = area(ui, r, name, name);
    if response.hovered() {
        p.rect_filled(r, 17.0, c.surface2);
    }
    let stroke = Stroke::new(1.0, c.control_border);
    p.rect_stroke(r, 17.0, stroke, StrokeKind::Inside);
    let mid = r.center();
    text(p, mid, Align2::CENTER_CENTER, name, bold(12.0), c.text, 0.0);
    (w, response.clicked())
}

/// A text link. Gives its right edge and whether it was pressed.
fn link(ui: &Ui, c: &Colors, x: f32, y: f32, name: &str) -> (f32, bool) {
    let p = ui.painter();
    let at = pos2(x, y);
    let anchor = Align2::LEFT_CENTER;
    let shown = text(p, at, anchor, name, bold(11.0), c.accent_text, 0.0);
    let pressed = area(ui, shown.expand(4.0), (name, y as i32), name).clicked();
    (shown.right(), pressed)
}

fn meta_line(p: &Painter, c: &Colors, meta: &str) {
    let at = pos2(1000.0, 89.0);
    let anchor = Align2::RIGHT_CENTER;
    text(p, at, anchor, meta, mono(11.0), c.text3, 0.0);
}

pub enum Act {
    Back,
    Url(&'static str),
    /// The report was copied.
    Copied,
}

pub fn privacy(ui: &mut Ui, c: &Colors, l: Lang) -> Option<Act> {
    let mut act = None;
    let crumb = format!("{} · {}", l.trust_crumb_prefix(), l.trust_net_crumb());
    if header(ui, c, &crumb, l.trust_net_title()) {
        act = Some(Act::Back);
    }
    meta_line(ui.painter(), c, l.trust_net_meta());
    page(ui, "privacy", |ui, top| {
        let p = ui.painter().clone();
        let mut y = top;
        let intro = l.trust_net_intro();
        y += words(&p, pos2(96.0, y), intro, sans(13.0), c.text2, 904.0) + 12.0;

        let rows = [
            (
                l.trust_conn_servers_tag(),
                l.trust_conn_servers_what(),
                l.trust_conn_servers_when(),
            ),
            (
                l.trust_conn_sync_tag(),
                l.trust_conn_sync_what(),
                l.trust_conn_sync_when(),
            ),
            (
                l.trust_conn_github_tag(),
                l.trust_conn_github_what(),
                l.trust_conn_github_when(),
            ),
        ];
        let height = 62.0 * rows.len() as f32 + 8.0;
        paint::card(
            &p,
            rect(96.0, y, 904.0, height),
            c,
            Color32::TRANSPARENT,
            &[],
        );
        for (i, (tag, what, when)) in rows.into_iter().enumerate() {
            let row = y + 4.0 + 62.0 * i as f32;
            if i > 0 {
                p.hline(110.0..=986.0, row + 0.5, Stroke::new(1.0, c.divider));
            }
            let w = (paint::pill_width(&p, tag, bold(10.0), 8.0) + 8.0).max(112.0);
            let tile = rect(110.0, row + 14.0, w, 22.0);
            // The first is the only one Charon makes on its own.
            let (fill, ink) = if i == 0 {
                (c.connected.soft, c.connected.text)
            } else {
                (c.surface2, c.text2)
            };
            p.rect_filled(tile, 6.0, fill);
            let mid = tile.center();
            let anchor = Align2::CENTER_CENTER;
            text(&p, mid, anchor, tag, bold(10.0), ink, 0.6);
            let x = tile.right() + 12.0;
            line(&p, x, row + 22.0, what, sans(13.0), c.text, 986.0 - x);
            let when = format!("> {when}");
            line(&p, x, row + 42.0, &when, mono(10.0), c.text3, 986.0 - x);
        }
        y += height + 12.0;

        let facts = [
            l.trust_fact_analytics(),
            l.trust_fact_crash(),
            l.trust_fact_location(),
            l.trust_fact_account(),
        ];
        for (i, fact) in facts.into_iter().enumerate() {
            let x = 96.0 + 456.0 * (i % 2) as f32;
            let r = rect(x, y + 66.0 * (i / 2) as f32, 448.0, 58.0);
            p.rect_filled(r, 12.0, c.surface);
            let tile = rect(x + 12.0, r.center().y - 9.0, 18.0, 18.0);
            p.rect_filled(tile, 0.0, c.connected.soft);
            pixel::icon(&p, tile.shrink(3.0), pixel::CHECK, c.connected.text);
            let galley = wrapped(&p, fact, sans(12.0), c.text, 396.0, 3, 16.0, 0.0);
            let at = pos2(x + 40.0, r.center().y - galley.size().y / 2.0);
            p.galley(at, galley, c.text);
        }
        y += 132.0 + 4.0;

        let threat = format!("{} ↗", l.trust_link_threat());
        let (w, pressed) = link_pill(ui, c, pos2(96.0, y), &threat);
        if pressed {
            act = Some(Act::Url(THREAT_MODEL));
        }
        let (_, pressed) = link_pill(ui, c, pos2(104.0 + w, y), "SECURITY.md ↗");
        if pressed {
            act = Some(Act::Url(SECURITY));
        }
        y += 46.0;
        let note = format!("> {}", l.trust_net_note());
        y + words(&p, pos2(96.0, y), &note, mono(10.0), c.text3, 904.0)
    });
    act
}

macro_rules! blob {
    ($file:literal) => {
        concat!("https://github.com/hidnira-lab/charon/blob/main/v2/", $file)
    };
}
const THREAT_MODEL: &str = blob!("THREAT_MODEL.md");
const SECURITY: &str = blob!("SECURITY.md");
const NOTICES: &str = blob!("THIRD_PARTY_NOTICES.md");
const LICENSE: &str = blob!("LICENSE");

/// [`pixel::CHEV`] upside down.
const CHEV_UP: &str = "M6 14h2v2H6zm2-2h2v2H8zm2-2h2v2h-2zm2 0h2v2h-2zm2 2h2v2h-2zm2 2h2v2h-2z";

struct Licence {
    name: &'static str,
    /// None while the terms are still to be confirmed.
    chip: Option<&'static str>,
    sub: &'static str,
    text: &'static str,
    link: &'static str,
    text_url: &'static str,
    link_url: &'static str,
}

const GPL: &str = "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n\n\
Copyright (C) 2007 Free Software Foundation, Inc.\nEveryone is permitted to copy and distribute \
verbatim copies of this license document, but changing it is not allowed.";
const MPL: &str = "Mozilla Public License Version 2.0\n\n1. Definitions\n1.1. \"Contributor\" \
means each individual or legal entity that creates, contributes to the creation of, or owns \
Covered Software.";
const DBIP: &str = "This product includes the IP to Country Lite database by DB-IP, available \
from https://db-ip.com.\n\nLicence: Creative Commons Attribution 4.0 International (CC BY 4.0).";
const GEONAMES: &str = "This product includes the GeoNames geographical database, available from \
https://www.geonames.org.\n\nLicence: Creative Commons Attribution 4.0 International (CC BY 4.0). \
The data was only packed: cities of 15,000 people or more, ASCII names, positions rounded to 0.01 \
degree.";
const OFL: &str = "SIL OPEN FONT LICENSE Version 1.1\n\nThe fonts can be bundled, embedded and \
redistributed with any software.";

fn licences_list(l: Lang) -> [Licence; 8] {
    let cc = "https://creativecommons.org/licenses/by/4.0/";
    [
        Licence {
            name: "Charon",
            chip: Some("GPL 3.0"),
            sub: l.trust_lic_sub_app(),
            text: GPL,
            link: l.trust_link_source(),
            text_url: LICENSE,
            link_url: "https://github.com/hidnira-lab/charon",
        },
        Licence {
            name: "Xray core",
            chip: Some("MPL 2.0"),
            sub: l.trust_lic_sub_xray(),
            text: MPL,
            link: l.trust_link_bundled(),
            text_url: "https://www.mozilla.org/en-US/MPL/2.0/",
            link_url: "https://github.com/XTLS/Xray-core",
        },
        Licence {
            name: "wintun",
            chip: None,
            sub: l.trust_lic_sub_wintun(),
            text: l.trust_lic_text_wintun(),
            link: l.trust_link_project(),
            text_url: "https://www.wintun.net/",
            link_url: "https://www.wintun.net/",
        },
        Licence {
            name: "Go modules",
            chip: Some(l.trust_chip_mixed()),
            sub: l.trust_lic_sub_go(),
            text: l.trust_lic_text_go(),
            link: l.trust_link_modules(),
            text_url: NOTICES,
            link_url: NOTICES,
        },
        Licence {
            name: "Rust crates",
            chip: Some(l.trust_chip_mixed()),
            sub: l.trust_lic_sub_crates(),
            text: l.trust_lic_text_crates(),
            link: l.trust_link_packages(),
            text_url: NOTICES,
            link_url: NOTICES,
        },
        Licence {
            name: "DB-IP",
            chip: Some("CC BY 4.0"),
            sub: l.trust_lic_sub_geo(),
            text: DBIP,
            link: l.trust_link_geo(),
            text_url: cc,
            link_url: "https://db-ip.com/db/download/ip-to-country-lite",
        },
        Licence {
            name: "GeoNames",
            chip: Some("CC BY 4.0"),
            sub: l.trust_lic_sub_cities(),
            text: GEONAMES,
            link: l.trust_link_geo(),
            text_url: cc,
            link_url: "https://www.geonames.org",
        },
        Licence {
            name: "Fonts",
            chip: Some("OFL 1.1"),
            sub: l.trust_lic_sub_fonts(),
            text: OFL,
            link: l.trust_link_fonts(),
            text_url: "https://openfontlicense.org/",
            link_url: "https://github.com/rsms/inter",
        },
    ]
}

/// `open` is the row that shows its text.
pub fn licences(ui: &mut Ui, c: &Colors, l: Lang, open: &mut Option<usize>) -> Option<Act> {
    let mut act = None;
    let crumb = format!("{} · {}", l.trust_crumb_prefix(), l.trust_lic_crumb());
    if header(ui, c, &crumb, l.trust_lic_title()) {
        act = Some(Act::Back);
    }
    let version = format!("v{}", env!("CARGO_PKG_VERSION"));
    meta_line(ui.painter(), c, &l.trust_lic_meta(version));
    let items = licences_list(l);
    page(ui, "licences", |ui, top| {
        let p = ui.painter().clone();
        let mut y = top;
        let intro = l.trust_lic_intro();
        y += words(&p, pos2(96.0, y), intro, sans(13.0), c.text2, 904.0) + 12.0;

        let body = items
            .get(open.unwrap_or(usize::MAX))
            .map(|item| wrapped(&p, item.text, mono(10.0), c.text, 852.0, 12, 15.0, 0.0));
        let extra = body.as_ref().map_or(0.0, |g| g.size().y + 58.0);
        let height = 46.0 * items.len() as f32 + extra + 12.0;
        paint::card(
            &p,
            rect(96.0, y, 904.0, height),
            c,
            Color32::TRANSPARENT,
            &[],
        );
        let mut row = y + 6.0;
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                p.hline(110.0..=986.0, row + 0.5, Stroke::new(1.0, c.divider));
            }
            let head = rect(110.0, row, 876.0, 46.0);
            let response = area(ui, head, ("licence", i), item.name);
            let is_open = *open == Some(i);
            let anchor = Align2::LEFT_CENTER;
            let at = pos2(112.0, row + 16.0);
            let font = semibold(13.0);
            let shown = text(&p, at, anchor, item.name, font, c.text, 0.0);
            let (chip, fill, ink) = match item.chip {
                Some(chip) => (chip, c.surface2, c.text2),
                None => (l.trust_chip_confirm(), c.transition.soft, c.transition.text),
            };
            let w = paint::pill_width(&p, chip, bold(9.0), 6.0) + 6.0;
            let tag = rect(shown.right() + 8.0, row + 7.0, w, 18.0);
            p.rect_filled(tag, 5.0, fill);
            let mid = tag.center();
            text(&p, mid, Align2::CENTER_CENTER, chip, bold(9.0), ink, 0.5);
            line(&p, 112.0, row + 33.0, item.sub, mono(10.0), c.text3, 830.0);
            let arrow = rect(962.0, row + 14.0, 18.0, 18.0);
            let chevron = if is_open { CHEV_UP } else { pixel::CHEV };
            pixel::icon(&p, arrow, chevron, c.text3);
            if response.clicked() {
                *open = (!is_open).then_some(i);
                ui.ctx().request_repaint();
            }
            row += 46.0;
            if is_open && let Some(galley) = &body {
                let h = galley.size().y;
                p.rect_filled(rect(112.0, row, 872.0, h + 46.0), 10.0, c.bg);
                p.galley(pos2(124.0, row + 10.0), galley.clone(), c.text);
                let y = row + h + 28.0;
                let (right, pressed) = link(ui, c, 124.0, y, l.trust_lic_full_text());
                if pressed {
                    act = Some(Act::Url(item.text_url));
                }
                let (_, pressed) = link(ui, c, right + 16.0, y, item.link);
                if pressed {
                    act = Some(Act::Url(item.link_url));
                }
                row += h + 58.0;
            }
        }
        y += height + 12.0;
        let note = format!("> {}", l.trust_lic_note());
        y + words(&p, pos2(96.0, y), &note, mono(10.0), c.text3, 904.0)
    });
    act
}

/// What goes into the report: versions, system, state changes, the core log,
/// servers, settings and (off unless asked) the access log.
pub const DEFAULT_PARTS: [bool; 7] = [true, true, true, true, true, true, false];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InkKind {
    Normal,
    Dim,
    Warn,
}

/// "14:03:09", or dashes when the time is unknown.
fn clock(zone: &TimeZone, ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms)
        .ok()
        .filter(|_| ms > 0)
        .map_or_else(
            || "--:--:--".into(),
            |t| {
                let t = zone.to_datetime(t);
                format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
            },
        )
}

fn phase(p: Phase) -> String {
    p.as_str_name()
        .trim_start_matches("PHASE_")
        .to_ascii_lowercase()
}

/// The report, line by line. Server addresses, ids of users and keys are never
/// written.
pub fn report(s: &Snapshot, parts: [bool; 7], os: &str, zone: &TimeZone) -> Vec<(String, InkKind)> {
    let [versions, system, events, log, servers, settings, access] = parts;
    let mut out = Vec::new();
    if versions {
        let xray = match s.xray_version.trim_start_matches('v') {
            "" => "—",
            v => v,
        };
        let app = env!("CARGO_PKG_VERSION");
        out.push((format!("charon {app} · xray {xray}"), InkKind::Normal));
    }
    if system {
        out.push((os.to_owned(), InkKind::Normal));
    }
    if events {
        for (at, from, to) in &s.events {
            let at = clock(zone, *at);
            let words = format!("{at} state {} > {}", phase(*from), phase(*to));
            out.push((words, InkKind::Dim));
        }
    }
    let entry = |name: &str, l: &LogLine| format!("{} {name} {}", clock(zone, l.at_ms), l.text);
    if log {
        out.extend(s.logs.core.iter().map(|l| (entry("core", l), InkKind::Dim)));
    }
    if servers {
        for server in &s.config.servers {
            let sni = server
                .reality
                .as_ref()
                .map_or("", |r| r.server_name.as_str());
            let words = format!("{} vless reality sni={sni} pbk=****", server.id);
            out.push((words, InkKind::Dim));
        }
    }
    if settings {
        let set = s.config.settings.clone().unwrap_or_default();
        let on = |b: bool| if b { "on" } else { "off" };
        let split = s.config.split.clone().unwrap_or_default();
        let rules = split.all_except_listed.len() + split.only_listed.len();
        let mode = if split.mode() == SplitMode::SplitOnlyListed {
            "only-listed"
        } else {
            "all-except-listed"
        };
        let dns = if set.custom_dns.is_empty() {
            "default"
        } else {
            "custom"
        };
        let words = format!(
            "killswitch={} autoreconnect={} lan={} dns={dns} split={mode} rules={rules}",
            on(set.kill_switch),
            on(set.auto_reconnect),
            on(set.allow_local_network),
        );
        out.push((words, InkKind::Dim));
    }
    if access {
        out.extend(s.logs.access.iter().map(|l| {
            let words = format!("access {} {}", clock(zone, l.at_ms), l.text);
            (words, InkKind::Warn)
        }));
    }
    out
}

fn joined(lines: &[(String, InkKind)]) -> String {
    let words: Vec<&str> = lines.iter().map(|(l, _)| l.as_str()).collect();
    words.join("\n")
}

pub struct Diagnostics<'a> {
    pub snapshot: &'a Snapshot,
    /// "microsoft windows [version ..]".
    pub os: &'a str,
    pub zone: &'a TimeZone,
}

pub fn diagnostics(
    ui: &mut Ui,
    c: &Colors,
    l: Lang,
    d: &Diagnostics,
    parts: &mut [bool; 7],
) -> Option<Act> {
    let mut act = None;
    let crumb = format!("{} · {}", l.trust_crumb_prefix(), l.trust_diag_crumb());
    if header(ui, c, &crumb, l.trust_diag_title()) {
        act = Some(Act::Back);
    }
    let p = ui.painter().clone();
    meta_line(&p, c, l.trust_diag_meta());
    let intro = l.trust_diag_intro();
    words(&p, pos2(96.0, 113.0), intro, sans(13.0), c.text2, 904.0);

    let lines = report(d.snapshot, *parts, d.os, d.zone);
    let version = d.snapshot.xray_version.trim_start_matches('v');
    let versions = format!(
        "Charon v{} · xray {}",
        env!("CARGO_PKG_VERSION"),
        if version.is_empty() {
            "—".to_owned()
        } else {
            format!("v{version}")
        }
    );
    let items = [
        (l.trust_diag_item_versions(), versions.as_str()),
        (l.trust_diag_item_os_windows(), l.trust_diag_desc_os()),
        (l.trust_diag_item_events(), l.trust_diag_desc_events()),
        (l.trust_diag_item_log(), l.trust_diag_desc_log()),
        (l.trust_diag_item_servers(), l.trust_diag_desc_servers()),
        (l.trust_diag_item_settings(), l.trust_diag_desc_settings()),
        (l.trust_diag_item_access(), l.trust_diag_desc_access()),
    ];
    let top = 160.0;
    paint::card(
        &p,
        rect(96.0, top, 494.0, 508.0),
        c,
        Color32::TRANSPARENT,
        &[],
    );
    for (i, (name, desc)) in items.into_iter().enumerate() {
        let row = rect(110.0, top + 6.0 + 70.0 * i as f32, 466.0, 70.0);
        if i > 0 {
            p.hline(row.x_range(), row.top() + 0.5, Stroke::new(1.0, c.divider));
        }
        let response = area(ui, row, ("part", i), name);
        let tick = rect(112.0, row.center().y - 9.0, 18.0, 18.0);
        if parts[i] {
            p.rect_filled(tick, 0.0, c.accent_text);
            pixel::icon(&p, tick.shrink(2.0), pixel::CHECK, c.bg);
        } else {
            let stroke = Stroke::new(2.0, c.control_border);
            p.rect_stroke(tick, 0.0, stroke, StrokeKind::Inside);
        }
        let y = row.center().y;
        line(&p, 142.0, y - 10.0, name, sans(13.0), c.text, 430.0);
        let ink = if i == 6 && parts[i] {
            c.transition.text
        } else {
            c.text3
        };
        line(&p, 142.0, y + 10.0, desc, mono(10.0), ink, 430.0);
        if response.clicked() {
            parts[i] = !parts[i];
            ui.ctx().request_repaint();
        }
    }

    let preview = rect(604.0, top, 396.0, 508.0);
    p.rect_filled(preview, 16.0, c.bg);
    let edge = Stroke::new(1.0, c.surface2);
    p.rect_stroke(preview, 16.0, edge, StrokeKind::Inside);
    let title = format!("> {}", l.trust_diag_preview());
    label(&p, 618.0, top + 20.0, &title, c.text2);
    let kilobytes = joined(&lines).len().div_ceil(1024).max(1);
    let size = l.trust_diag_size(kilobytes);
    let at = pos2(986.0, top + 20.0);
    text(
        &p,
        at,
        Align2::RIGHT_CENTER,
        &size,
        mono(10.0),
        c.text3,
        0.0,
    );
    let body = rect(618.0, top + 36.0, 376.0, 460.0);
    if lines.is_empty() {
        let at = pos2(618.0, top + 46.0);
        let none = l.trust_diag_none();
        text(&p, at, Align2::LEFT_CENTER, none, mono(10.0), c.text3, 0.0);
    } else {
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.set_clip_rect(body);
            egui::ScrollArea::vertical()
                .id_salt("report")
                .auto_shrink(false)
                .show_rows(ui, 18.0, lines.len(), |ui, range| {
                    for (words, kind) in &lines[range] {
                        let size = vec2(ui.available_width(), 18.0);
                        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                        let ink = match kind {
                            InkKind::Normal => c.text,
                            InkKind::Dim => c.text2,
                            InkKind::Warn => c.transition.text,
                        };
                        let y = r.center().y;
                        line(ui.painter(), r.left(), y, words, mono(10.0), ink, r.width());
                    }
                });
        });
    }

    let foot = rect(96.0, 680.0, 904.0, 60.0);
    p.rect_filled(foot, 14.0, c.surface);
    p.rect_filled(rect(110.0, 706.0, 8.0, 8.0), 0.0, c.accent_text);

    let copy = l.trust_diag_copy_btn();
    let can = parts.contains(&true);
    let w = paint::pill_width(&p, copy, bold(12.0), 18.0);
    let primary = rect(986.0 - w, 692.0, w, 36.0);
    let response = if can {
        area(ui, primary, "copy", copy)
    } else {
        form::off_button(ui, primary, "copy", copy)
    };
    let dim = if can { 1.0 } else { 0.4 };
    p.rect_filled(primary, 18.0, c.text.gamma_multiply(dim));
    let mid = primary.center();
    text(&p, mid, Align2::CENTER_CENTER, copy, bold(12.0), c.bg, 0.0);
    if can && response.clicked() {
        ui.ctx().copy_text(joined(&lines));
        act = Some(Act::Copied);
    }

    let cancel = l.upd_btn_cancel();
    let w = paint::pill_width(&p, cancel, bold(12.0), 16.0);
    let r = rect(primary.left() - 10.0 - w, 692.0, w, 36.0);
    let response = area(ui, r, "cancel", cancel);
    if response.hovered() {
        p.rect_filled(r, 18.0, c.surface2);
    }
    let stroke = Stroke::new(1.0, c.control_border);
    p.rect_stroke(r, 18.0, stroke, StrokeKind::Inside);
    let mid = r.center();
    text(
        &p,
        mid,
        Align2::CENTER_CENTER,
        cancel,
        bold(12.0),
        c.text,
        0.0,
    );
    if response.clicked() {
        act = Some(Act::Back);
    }
    let note = l.trust_diag_note();
    let galley = wrapped(&p, note, sans(12.0), c.text, r.left() - 148.0, 3, 16.0, 0.0);
    let at = pos2(128.0, foot.center().y - galley.size().y / 2.0);
    p.galley(at, galley, c.text);
    act
}

#[cfg(test)]
mod tests {
    use super::*;
    use charon_core::proto::{Config, Reality, Server};

    #[test]
    fn the_report_holds_no_address_and_no_key() {
        let s = Snapshot {
            config: Config {
                servers: vec![Server {
                    id: "SRV-01".into(),
                    address: "203.0.113.7".into(),
                    uuid: "00000000-0000-0000-0000-000000000001".into(),
                    reality: Some(Reality {
                        public_key: "FIXTURE_PUBLIC_KEY".into(),
                        server_name: "example.com".into(),
                        short_id: "abcd".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            },
            events: [(0, Phase::Idle, Phase::Starting)].into(),
            ..Default::default()
        };
        let lines = report(&s, [true; 7], "test os", &TimeZone::UTC);
        let text = joined(&lines);
        assert!(text.contains("--:--:-- state idle > starting"));
        assert!(text.contains("SRV-01 vless reality sni=example.com pbk=****"));
        for secret in ["203.0.113.7", "00000000-0000", "FIXTURE", "abcd"] {
            assert!(!text.contains(secret), "{secret} in the report");
        }
    }
}
