//! The Telemetry screen, placed as on the TelemetryDesktop board: the graph and
//! the logs on the left, session, month and history on the right. What it says
//! is decided in [`crate::telemetry_view`].

use crate::client::Logs;
use crate::home::quota_colors;
use crate::home_view::{HomeView, QuotaTone};
use crate::paint::{self, bold, label, line, mono, sans, semibold, wrapped};
use crate::shell::{area, rect, text};
use crate::telemetry_view::{self as tv, WINDOW};
use crate::theme::{Colors, rgba};
use crate::{flags, pixel};
use charon_core::proto::{LogLevel, LogLine, LogSource};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2,
    vec2,
};

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub view: HomeView<'a>,
    pub edge: Color32,
    /// The animation clock, for the caret.
    pub ms: u64,
}

pub enum Act {
    Diagnostics,
}

/// Where a log stands for the "new lines" pill.
#[derive(Default)]
struct Follow {
    /// The last line that was seen at the bottom.
    seen: u64,
    paused: bool,
    jump: bool,
}

#[derive(Default)]
pub struct Telemetry {
    table: bool,
    core: bool,
    raw: bool,
    follow: [Follow; 2],
    /// How many lines were copied, and until when to say so.
    copied: Option<(usize, f64)>,
}

const LEFT: f32 = 96.0;
/// Where the right column starts (board: 286 px wide, 16 px gap).
const SIDE: f32 = 714.0;
const ROW: f32 = 16.0;

impl Telemetry {
    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();

        let title = format!("> {}", tv::head_title(&f.view));
        label(&p, LEFT, 61.0, &title, c.text3);
        let at = pos2(LEFT, 86.0);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            l.telemetry_title(),
            semibold(22.0),
            c.text,
            -0.33,
        );
        let at = pos2(1000.0, 89.0);
        text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            l.telemetry_subtitle(),
            mono(11.0),
            c.text3,
            0.0,
        );

        self.throughput(ui, f);
        let act = self.log(ui, f);
        session_card(&p, f);
        traffic_card(&p, f);
        history_card(&p, f);
        act
    }

    fn throughput(&mut self, ui: &mut Ui, f: &Frame) {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();
        let card = rect(LEFT, 113.0, 602.0, 353.0);
        paint::card(&p, card, c, f.edge, &[]);

        let at = pos2(112.0, 144.0);
        let shown = text(
            &p,
            at,
            Align2::LEFT_CENTER,
            l.telemetry_throughput(),
            semibold(15.0),
            c.text,
            0.0,
        );
        let live = tv::live(&f.view);
        let tone = if live { c.connected } else { c.idle };
        let chip = tv::chip(&f.view);
        let w = paint::pill_width(&p, &chip, bold(10.0), 9.0) + 12.0 + chip.len() as f32 * 0.6;
        let pill = rect(shown.right() + 10.0, 133.0, w, 22.0);
        p.rect_filled(pill, 11.0, tone.soft);
        p.rect_filled(rect(pill.left() + 9.0, 141.0, 6.0, 6.0), 0.0, tone.dot);
        label(&p, pill.left() + 21.0, 144.0, &chip, tone.text);

        let tabs = [l.telemetry_view_chart(), l.telemetry_view_table()];
        let track = rect(554.0, 127.0, 128.0, 34.0);
        let picked = segments(ui, c, track, 60.0, tabs, usize::from(self.table), "view");
        if let Some(i) = picked {
            self.table = i == 1;
        }

        let keys = [c.accent_text, c.text, Color32::TRANSPARENT];
        for (i, (read, key)) in tv::reads(&f.view).into_iter().zip(keys).enumerate() {
            let x = 112.0 + 194.0 * i as f32;
            p.rect_filled(rect(x, 179.0, 12.0, 2.0), 0.0, key);
            label(&p, x + 18.0, 180.0, &read.label, c.text3);
            let ink = if read.dim { c.text2 } else { c.text };
            let at = pos2(x, 219.0);
            let anchor = Align2::LEFT_BOTTOM;
            let shown = text(&p, at, anchor, &read.value, bold(24.0), ink, -0.48);
            let at = pos2(shown.right(), 216.0);
            text(&p, at, anchor, read.unit, mono(12.0), c.text3, 0.0);
        }

        let body = rect(112.0, 232.0, 570.0, 184.0);
        if self.table {
            table(ui, f, body);
        } else {
            chart(ui, f, body);
        }

        p.hline(112.0..=682.0, 428.5, Stroke::new(1.0, c.divider));
        let y = 447.0;
        let swatch = rect(112.0, y - 4.0, 14.0, 8.0);
        p.rect_filled(swatch, 0.0, c.accent_text.gamma_multiply(0.35));
        p.rect_filled(rect(112.0, y - 4.0, 14.0, 2.0), 0.0, c.accent_text);
        let at = pos2(134.0, y);
        let anchor = Align2::LEFT_CENTER;
        let down = l.telemetry_legend_down();
        let shown = text(&p, at, anchor, down, sans(12.0), c.text2, 0.0);
        let x = shown.right() + 18.0;
        p.rect_filled(rect(x, y - 1.0, 14.0, 2.0), 0.0, c.text);
        let at = pos2(x + 22.0, y);
        let up = l.telemetry_legend_up();
        let shown = text(&p, at, anchor, up, sans(12.0), c.text2, 0.0);
        let room = 682.0 - shown.right() - 16.0;
        let note = l.telemetry_axis_note();
        let galley = wrapped(&p, note, mono(10.0), c.text3, room, 1, 14.0, 0.0);
        let at = pos2(682.0 - galley.size().x, y - 7.0);
        p.galley(at, galley, c.text3);
    }

    fn log(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();
        let card = rect(LEFT, 480.0, 602.0, 268.0);
        paint::card(&p, card, c, f.edge, &[]);

        let head = format!("> {}", l.telemetry_log_head());
        let shown = label(&p, 112.0, 505.0, &head, c.text2);
        let tabs = [l.telemetry_tab_access(), l.telemetry_tab_core()];
        let width = tabs
            .map(|t| paint::pill_width(&p, t, bold(9.0), 10.0))
            .into_iter()
            .fold(0.0, f32::max)
            + 6.0;
        let track = rect(shown.right() + 10.0, 490.0, 2.0 * width + 8.0, 30.0);
        if let Some(i) = segments(ui, c, track, width, tabs, usize::from(self.core), "source") {
            self.core = i == 1;
        }

        let logs: &Logs = &f.view.snapshot.logs;
        let (source, lines, dropped) = if self.core {
            (LogSource::CharonCore, &logs.core, logs.core_dropped)
        } else {
            (LogSource::XrayAccess, &logs.access, logs.access_dropped)
        };

        let copy = l.telemetry_copy_btn();
        let w = paint::pill_width(&p, copy, bold(10.0), 10.0) + 19.0;
        let r = rect(686.0 - w, 491.0, w, 28.0);
        let on = !lines.is_empty();
        if small_pill(ui, c, r, copy, Some(pixel::COPY), false, on) {
            let all: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            ui.ctx().copy_text(all.join("\n"));
            self.copied = Some((all.len(), ui.input(|i| i.time) + 2.0));
        }
        let raw = l.telemetry_raw_mode();
        let w = paint::pill_width(&p, raw, bold(10.0), 10.0) + 4.0;
        let r = rect(r.left() - 6.0 - w, 491.0, w, 28.0);
        if small_pill(ui, c, r, raw, None, self.raw, true) {
            self.raw = !self.raw;
        }

        let view = rect(112.0, 526.0, 574.0, 190.0);
        p.rect_filled(view, 10.0, c.bg);
        self.lines(ui, f, view, lines.iter(), dropped);

        let mut act = None;
        let y = 731.0;
        let mut right = 686.0;
        if self.core {
            let words = l.telemetry_export_diagnostics_btn();
            let at = pos2(right, y);
            let anchor = Align2::RIGHT_CENTER;
            let shown = text(&p, at, anchor, words, bold(10.0), c.accent_text, 0.0);
            if area(ui, shown.expand(4.0), "diagnostics", words).clicked() {
                act = Some(Act::Diagnostics);
            }
            right = shown.left() - 12.0;
        }
        let now = ui.input(|i| i.time);
        self.copied = self.copied.filter(|(_, until)| *until > now);
        let note = match self.copied {
            Some((n, _)) => l.telemetry_copied_toast(n),
            None => tv::note(&f.view, source).to_owned(),
        };
        let note = format!("> {note}");
        line(&p, 112.0, y, &note, mono(10.0), c.text3, right - 112.0);
        act
    }

    fn lines<'a>(
        &mut self,
        ui: &mut Ui,
        f: &Frame,
        view: Rect,
        lines: impl Iterator<Item = &'a LogLine> + Clone,
        dropped: u32,
    ) {
        let c = f.c;
        let l = f.view.lang;
        let inner = view.shrink2(vec2(12.0, 8.0));
        let advance = ui
            .painter()
            .layout_no_wrap("0".repeat(20), mono(11.0), c.text)
            .size()
            .x
            / 20.0;
        let core = self.core;
        let chars = ((inner.width() - 144.0) / advance).floor() as usize;

        // One entry per drawn row: the line, its part of the message, and
        // whether it is the line's first.
        let mut rows: Vec<(Option<&LogLine>, &str, bool)> = Vec::new();
        for entry in lines.clone() {
            if core && !self.raw {
                for (i, part) in tv::wrap(&entry.text, chars).into_iter().enumerate() {
                    rows.push((Some(entry), part, i == 0));
                }
            } else {
                rows.push((Some(entry), &entry.text, true));
            }
        }
        let skipped = usize::from(dropped > 0);
        let total = skipped + rows.len() + 1;

        let follow = &mut self.follow[usize::from(core)];
        let new = if follow.paused {
            lines.clone().filter(|e| e.seq > follow.seen).count()
        } else {
            0
        };
        let raw = self.raw;
        let out = ui
            .scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.set_clip_rect(view.shrink2(vec2(4.0, 2.0)));
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(("log", core))
                    .auto_shrink(false)
                    .stick_to_bottom(true);
                if std::mem::take(&mut follow.jump) {
                    scroll = scroll.vertical_scroll_offset(f32::MAX / 2.0);
                }
                scroll.show_rows(ui, ROW, total, |ui, range| {
                    for i in range {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                        let p = ui.painter().clone();
                        if i < skipped {
                            let words = l.telemetry_lines_skipped_pill(dropped as u64);
                            let ink = c.text;
                            let mid = r.center();
                            text(&p, mid, Align2::CENTER_CENTER, &words, bold(10.0), ink, 0.0);
                            continue;
                        }
                        let Some(&(Some(entry), part, first)) = rows.get(i - skipped) else {
                            // The caret after the last line.
                            if (f.ms / 500).is_multiple_of(2) {
                                let at = rect(r.left(), r.top() + 2.0, 6.0, 12.0);
                                p.rect_filled(at, 0.0, c.accent_text);
                            }
                            continue;
                        };
                        log_row(&p, f, r, entry, part, first, core, raw);
                    }
                })
            })
            .inner;

        let at_bottom =
            out.state.clamped_offset().y >= out.content_size.y - out.inner_rect.height() - 30.0;
        follow.paused = !at_bottom;
        if at_bottom {
            follow.seen = lines.clone().last().map_or(0, |e| e.seq);
        }
        if new > 0 {
            let p = ui.painter().clone();
            let words = l.telemetry_new_lines_pill(new as u64);
            let w = paint::pill_width(&p, &words, bold(11.0), 14.0) + 20.0;
            let pill = rect(view.center().x - w / 2.0, view.bottom() - 38.0, w, 26.0);
            p.rect_filled(pill, 13.0, c.accent);
            let ink_at = rect(pill.left() + 14.0, pill.top() + 6.0, 14.0, 14.0);
            pixel::icon(&p, ink_at, pixel::ARROW_DOWN, c.on_accent);
            let at = pos2(pill.left() + 34.0, pill.center().y);
            let anchor = Align2::LEFT_CENTER;
            text(&p, at, anchor, &words, bold(11.0), c.on_accent, 0.0);
            if area(ui, pill, "newest", &words).clicked() {
                follow.jump = true;
            }
        }
    }
}

fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "INFO",
        LogLevel::Warn => "WARN",
        LogLevel::Error => "ERROR",
        LogLevel::Unspecified => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn log_row(
    p: &Painter,
    f: &Frame,
    r: Rect,
    entry: &LogLine,
    part: &str,
    first: bool,
    core: bool,
    raw: bool,
) {
    let c = f.c;
    let y = r.center().y;
    let x = r.left();
    let anchor = Align2::LEFT_CENTER;
    let at_time = jiff::Timestamp::from_millisecond(entry.at_ms)
        .ok()
        .map(|t| f.view.zone.to_datetime(t));
    let time = at_time.map_or_else(
        || "00:00:00.000".into(),
        |t| {
            format!(
                "{:02}:{:02}:{:02}.{:03}",
                t.hour(),
                t.minute(),
                t.second(),
                t.millisecond()
            )
        },
    );
    let level = entry.level();
    if raw {
        let whole = if core {
            let date = at_time.map_or_else(String::new, |t| {
                format!("{}/{:02}/{:02} ", t.year(), t.month(), t.day())
            });
            format!("{date}{time} [{}] {}", level_name(level), entry.text)
        } else {
            entry.text.clone()
        };
        text(p, pos2(x, y), anchor, &whole, mono(11.0), c.text2, 0.0);
        return;
    }
    let dim = c.control_border;
    if first {
        text(p, pos2(x, y), anchor, &time, mono(11.0), dim, 0.0);
    }
    if core {
        let warn = matches!(level, LogLevel::Warn | LogLevel::Error);
        if first {
            let ink = match level {
                LogLevel::Warn => c.transition.text,
                LogLevel::Error => c.critical.text,
                _ => c.text3,
            };
            let name = level_name(level);
            text(p, pos2(x + 90.0, y), anchor, name, bold(11.0), ink, 0.0);
        }
        let ink = if warn { c.text } else { c.text2 };
        text(p, pos2(x + 144.0, y), anchor, part, mono(11.0), ink, 0.0);
        return;
    }
    let Some(a) = tv::access(&entry.text) else {
        // Not an access line (Xray prints a few others): shown as it is.
        line(p, x + 90.0, y, part, mono(11.0), c.text, r.width() - 90.0);
        return;
    };
    let badge = rect(x + 90.0, y - 7.5, 30.0, 15.0);
    let (fill, ink, proto) = if a.udp {
        (c.surface2, c.text2, "UDP")
    } else {
        (c.connected.soft, c.connected.text, "TCP")
    };
    p.rect_filled(badge, 4.0, fill);
    let mid = badge.center();
    text(p, mid, Align2::CENTER_CENTER, proto, bold(9.0), ink, 0.0);
    line(p, x + 130.0, y, a.from, mono(11.0), dim, 118.0);
    text(p, pos2(x + 258.0, y), anchor, "→", mono(11.0), dim, 0.0);
    let (status, ink) = if a.accepted {
        ("accepted", c.text3)
    } else {
        ("rejected", c.critical.text)
    };
    let at = pos2(r.right() - 4.0, y);
    let end = Align2::RIGHT_CENTER;
    let shown = text(p, at, end, status, mono(11.0), ink, 0.0);
    let room = shown.left() - 10.0 - (x + 276.0);
    line(p, x + 276.0, y, a.to, bold(11.0), c.text, room);
}

/// A segmented control: the picked part is filled with the text colour.
fn segments(
    ui: &Ui,
    c: &Colors,
    track: Rect,
    width: f32,
    labels: [&str; 2],
    picked: usize,
    id: &str,
) -> Option<usize> {
    let p = ui.painter();
    p.rect_filled(track, 10.0, c.surface2);
    let mut pressed = None;
    for (i, name) in labels.into_iter().enumerate() {
        let x = track.left() + 3.0 + i as f32 * (width + 2.0);
        let r = rect(x, track.top() + 3.0, width, track.height() - 6.0);
        let response = area(ui, r, (id, i), name);
        let ink = if i == picked {
            p.rect_filled(r, 7.0, c.text);
            c.bg
        } else if response.hovered() {
            c.text
        } else {
            c.text2
        };
        let size = if track.height() > 30.0 { 10.0 } else { 9.0 };
        let at = r.center();
        text(p, at, Align2::CENTER_CENTER, name, bold(size), ink, 0.6);
        if response.clicked() {
            pressed = Some(i);
        }
    }
    pressed
}

/// RAW and Copy: a small outlined pill.
fn small_pill(
    ui: &Ui,
    c: &Colors,
    r: Rect,
    name: &str,
    icon: Option<&str>,
    pressed: bool,
    on: bool,
) -> bool {
    let p = ui.painter();
    let dim = if on { 1.0 } else { 0.4 };
    let response = if on {
        area(ui, r, name, name)
    } else {
        ui.interact(r, ui.scope_id().with(name), Sense::hover())
    };
    let ink = if pressed {
        p.rect_filled(r, r.height() / 2.0, c.text);
        c.bg
    } else {
        if response.hovered() && on {
            p.rect_filled(r, r.height() / 2.0, c.surface2);
        }
        let stroke = Stroke::new(1.0, c.divider);
        p.rect_stroke(r, r.height() / 2.0, stroke, StrokeKind::Inside);
        c.text2
    }
    .gamma_multiply(dim);
    let mut x = r.left() + if icon.is_some() { 8.0 } else { 10.0 };
    if let Some(icon) = icon {
        let at = rect(x, r.center().y - 6.5, 13.0, 13.0);
        pixel::icon(p, at, icon, ink);
        x += 19.0;
    }
    let at = pos2(x, r.center().y);
    text(p, at, Align2::LEFT_CENTER, name, bold(10.0), ink, 0.6);
    on && response.clicked()
}

fn chart(ui: &mut Ui, f: &Frame, body: Rect) {
    let c = f.c;
    let l = f.view.lang;
    let p = ui.painter().clone();
    let history = &f.view.snapshot.history;
    let has = tv::live(&f.view) && !history.is_empty();
    let plot = rect(body.left() + 34.0, body.top() + 6.0, 472.0, 160.0);
    let max = if has { tv::y_max(history) } else { 30.0 };
    let y_of = |v: f32| plot.top() + ((160.0 - v.min(max) / max * 160.0) / 2.0).round() * 2.0;
    let x_of = |slot: usize| plot.left() + slot as f32 * plot.width() / (WINDOW - 1) as f32;

    let ticks: &[f32] = if has {
        &[0.0, 1.0, 2.0, 3.0]
    } else {
        &[0.0, 3.0]
    };
    for &t in ticks {
        let v = max * t / 3.0;
        let at = pos2(body.left() + 26.0, y_of(v));
        let value = format!("{}", v.round());
        text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            &value,
            mono(10.0),
            c.text3,
            0.0,
        );
    }
    for (name, slot) in [
        ("5m", 0),
        ("4m", 60),
        ("3m", 120),
        ("2m", 180),
        ("1m", 240),
        ("now", 299),
    ] {
        let at = pos2(x_of(slot), body.top() + 176.0);
        text(
            &p,
            at,
            Align2::CENTER_CENTER,
            name,
            mono(10.0),
            c.text3,
            0.0,
        );
    }

    if !has {
        let dot = if c.light {
            rgba(0xE4E4E4, 1.0)
        } else {
            rgba(0x2A2A2A, 1.0)
        };
        paint::dots(&p, plot, dot);
        p.hline(
            plot.x_range(),
            plot.bottom() - 0.5,
            Stroke::new(1.0, c.divider),
        );
        let mid = plot.center().x;
        let ghost = pos2(mid - 16.0, plot.top() + 34.0);
        pixel::ghost(&p, ghost, 2.0, pixel::WORRIED, c.light);
        for (y, words, font, ink) in [
            (86.0, l.telemetry_no_samples(), bold(12.0), c.text),
            (110.0, l.telemetry_no_samples_desc(), sans(12.0), c.text2),
        ] {
            let at = pos2(mid, plot.top() + y);
            let galley = p.layout_no_wrap(words.to_owned(), font.clone(), ink);
            let back = Rect::from_center_size(at, galley.size() + vec2(16.0, 4.0));
            p.rect_filled(back, 0.0, c.surface);
            text(&p, at, Align2::CENTER_CENTER, words, font, ink, 0.0);
        }
        return;
    }

    let grid = Stroke::new(1.0, c.divider);
    for t in 0..4 {
        p.hline(plot.x_range(), y_of(max * t as f32 / 3.0) + 0.5, grid);
    }

    let samples: Vec<(f32, f32)> = history.iter().copied().collect();
    let first = WINDOW - samples.len();
    let start = x_of(first);
    let last = samples.len() - 1;

    // Halftone under Down: 2 px dots on a 4 px grid.
    let mut dots = Vec::new();
    let shade = c.accent_text.gamma_multiply(0.55);
    let mut x = ((start - plot.left()) / 4.0).floor() * 4.0 + 1.0;
    while x < plot.width() {
        let slot = (x / plot.width() * (WINDOW - 1) as f32) as usize;
        if let Some((down, _)) = slot.checked_sub(first).and_then(|i| samples.get(i)) {
            let top = y_of(*down);
            let mut y = plot.top() + 1.0;
            while y < plot.bottom() {
                if y >= top {
                    let dot = rect(plot.left() + x - 1.0, y - 1.0, 2.0, 2.0);
                    dots.push((dot, shade));
                }
                y += 4.0;
            }
        }
        x += 4.0;
    }
    pixel::blocks(&p, dots);

    // Two step lines, 2 px, hard edged.
    let step = |pick: fn(&(f32, f32)) -> f32, color: Color32| {
        let samples = &samples;
        let parts = (1..samples.len()).flat_map(move |i| {
            let (a, b) = (x_of(first + i - 1), x_of(first + i));
            let (from, to) = (y_of(pick(&samples[i - 1])), y_of(pick(&samples[i])));
            let flat = Rect::from_min_max(pos2(a - 1.0, from - 1.0), pos2(b + 1.0, from + 1.0));
            let rise = Rect::from_min_max(
                pos2(b - 1.0, from.min(to) - 1.0),
                pos2(b + 1.0, from.max(to) + 1.0),
            );
            [(flat, color), (rise, color)]
        });
        pixel::blocks(&p, parts.collect::<Vec<_>>());
    };
    step(|s| s.1, c.text);
    step(|s| s.0, c.accent_text);

    if samples.len() < WINDOW {
        p.vline(
            start,
            plot.y_range(),
            Stroke::new(1.0, c.control_border.gamma_multiply(0.6)),
        );
        let room = start - plot.left() - 8.0;
        if room > 70.0 {
            let words = l.telemetry_no_samples_before();
            let galley = wrapped(&p, words, mono(11.0), c.text3, room, 3, 14.0, 0.0);
            let at = pos2(
                plot.left() + (room - galley.size().x) / 2.0,
                plot.top() + 70.0,
            );
            p.galley(at, galley, c.text3);
        }
    }

    let head = |x: f32, v: f32, color: Color32| {
        let mid = pos2(x, y_of(v));
        let outer = Rect::from_center_size(mid, vec2(12.0, 12.0));
        p.rect_filled(outer, 0.0, c.surface);
        p.rect_filled(outer.shrink(2.0), 0.0, color);
    };
    let (down, up) = samples[last];
    head(x_of(WINDOW - 1), down, c.accent_text);
    head(x_of(WINDOW - 1), up, c.text);

    // The end values, at least 16 px apart and clear of the time labels.
    let (mut a, mut b) = (y_of(down), y_of(up));
    if (a - b).abs() < 16.0 {
        if a < b {
            b = a + 16.0;
        } else {
            a = b + 16.0;
        }
    }
    let over = (a.max(b) - (plot.bottom() - 4.0)).max(0.0);
    (a, b) = (a - over, b - over);
    for (y, v) in [(a, down), (b, up)] {
        let at = pos2(plot.right() + 10.0, y);
        let value = tv::fmt(v);
        text(&p, at, Align2::LEFT_CENTER, &value, bold(11.0), c.text, 0.0);
    }

    let hover = ui
        .interact(plot, ui.scope_id().with("plot"), Sense::hover())
        .on_hover_cursor(CursorIcon::Crosshair);
    let Some(at) = hover.hover_pos() else { return };
    let slot = ((at.x - plot.left()) / plot.width() * (WINDOW - 1) as f32).round() as usize;
    let i = slot.saturating_sub(first).min(last);
    let x = x_of(first + i);
    let (down, up) = samples[i];
    p.vline(x, plot.y_range(), Stroke::new(1.0, c.control_border));
    head(x, down, c.accent_text);
    head(x, up, c.text);
    let left = if x - plot.left() > 300.0 {
        x - 168.0
    } else {
        x + 12.0
    };
    let tip = rect(left, plot.top() + 6.0, 156.0, 70.0);
    p.rect_filled(tip, 4.0, c.text);
    let x = tip.left() + 12.0;
    let when = tv::ago(&f.view, last - i);
    label(&p, x, tip.top() + 17.0, &when, c.bg.gamma_multiply(0.7));
    for (y, key, name, v) in [
        (36.0, c.accent_text, l.telemetry_tip_down(), down),
        (54.0, c.bg, l.telemetry_tip_up(), up),
    ] {
        let y = tip.top() + y;
        p.rect_filled(rect(x, y - 1.0, 10.0, 2.0), 0.0, key);
        let at = pos2(x + 16.0, y);
        text(&p, at, Align2::LEFT_CENTER, name, mono(12.0), c.bg, 0.0);
        let at = pos2(tip.right() - 12.0, y);
        let value = format!("{} Mbps", tv::fmt(v));
        text(&p, at, Align2::RIGHT_CENTER, &value, bold(12.0), c.bg, 0.0);
    }
}

/// The last 60 samples, newest first.
fn table(ui: &mut Ui, f: &Frame, body: Rect) {
    let c = f.c;
    let l = f.view.lang;
    let p = ui.painter().clone();
    p.rect_filled(body, 10.0, c.bg);
    let head = rect(body.left(), body.top(), body.width(), 28.0);
    let corners = egui::CornerRadius {
        nw: 10,
        ne: 10,
        sw: 0,
        se: 0,
    };
    p.rect_filled(head, corners, c.surface2);
    let columns = [
        (body.left() + 14.0, Align2::LEFT_CENTER),
        (body.left() + 14.0 + 361.0, Align2::RIGHT_CENTER),
        (body.right() - 14.0, Align2::RIGHT_CENTER),
    ];
    let names = [
        l.telemetry_col_time(),
        l.telemetry_col_down(),
        l.telemetry_col_up(),
    ];
    for ((x, anchor), name) in columns.into_iter().zip(names) {
        let at = pos2(x, head.center().y);
        text(&p, at, anchor, name, bold(10.0), c.text2, 0.8);
    }
    let history = &f.view.snapshot.history;
    if history.is_empty() {
        let at = pos2(body.left() + 14.0, head.bottom() + 30.0);
        let words = l.telemetry_table_empty();
        text(&p, at, Align2::LEFT_CENTER, words, mono(12.0), c.text3, 0.0);
        return;
    }
    let rows = history.len().min(60);
    let space = Rect::from_min_max(pos2(body.left(), head.bottom()), body.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui.set_clip_rect(space);
        egui::ScrollArea::vertical()
            .id_salt("samples")
            .auto_shrink(false)
            .show_rows(ui, 24.0, rows, |ui, range| {
                for i in range {
                    let size = vec2(ui.available_width(), 24.0);
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    let (down, up) = history[history.len() - 1 - i];
                    let values = [tv::ago(&f.view, i), tv::fmt(down), tv::fmt(up)];
                    let inks = [c.text3, c.text, c.text];
                    for (((x, anchor), value), ink) in columns.into_iter().zip(values).zip(inks) {
                        let at = pos2(x, r.center().y);
                        text(ui.painter(), at, anchor, &value, mono(12.0), ink, 0.0);
                    }
                }
            });
    });
}

fn session_card(p: &Painter, f: &Frame) {
    let c = f.c;
    let l = f.view.lang;
    let card = rect(SIDE, 113.0, 286.0, 176.0);
    paint::card(p, card, c, f.edge, &[]);
    let head = format!("> {}", l.home_read_session());
    label(p, SIDE + 16.0, 134.0, &head, c.text2);

    let live = tv::live(&f.view);
    let dim = if live { 1.0 } else { 0.5 };
    let server = f.view.active();
    let code = server.map_or("—", |s| s.id.as_str());
    let at = pos2(card.right() - 16.0, 134.0);
    let ink = c.text3.gamma_multiply(dim);
    let shown = text(p, at, Align2::RIGHT_CENTER, code, mono(10.0), ink, 0.0);
    if let Some(server) = server {
        let at = pos2(shown.left() - 30.0, 126.0);
        flags::flag(p, at, 2.0, &server.country_code);
    }

    for (i, row) in tv::session(&f.view).into_iter().enumerate() {
        let top = 153.0 + 44.0 * i as f32;
        label(p, SIDE + 16.0, top + 7.0, &row.label, c.text3);
        let ink = if row.dim {
            c.text3
        } else if row.accent {
            c.accent_text
        } else {
            c.text
        };
        let size = if row.small { 14.0 } else { 20.0 };
        let anchor = Align2::RIGHT_BOTTOM;
        let at = pos2(card.right() - 16.0, top + 31.0);
        let unit = text(p, at, anchor, row.unit, mono(11.0), c.text3, 0.0);
        let at = pos2(unit.left(), top + 33.0);
        let shown = text(p, at, anchor, &row.value, bold(size), ink, -0.2);
        let room = shown.left() - 10.0 - (SIDE + 16.0);
        let dim = c.control_border;
        line(p, SIDE + 16.0, top + 24.0, &row.note, mono(10.0), dim, room);
    }
}

fn traffic_card(p: &Painter, f: &Frame) {
    let c = f.c;
    let l = f.view.lang;
    let card = rect(SIDE, 303.0, 286.0, 176.0);
    paint::card(p, card, c, f.edge, &[]);
    let t = tv::traffic(&f.view);
    let (fill, soft, ink) = quota_colors(c, t.tone);
    let x = SIDE + 16.0;
    let end = card.right() - 16.0;

    let head = format!("> {}", l.home_quota_title());
    label(p, x, 324.0, &head, c.text2);
    let at = pos2(end, 324.0);
    let anchor = Align2::RIGHT_CENTER;
    text(p, at, anchor, &t.resets, bold(10.0), c.text3, 0.8);

    let number = if t.tone == QuotaTone::Ok { c.text } else { ink };
    let at = pos2(x, 368.0);
    let shown = text(
        p,
        at,
        Align2::LEFT_BOTTOM,
        &t.used,
        bold(28.0),
        number,
        -0.56,
    );
    let room = end - shown.right() - 6.0;
    line(
        p,
        shown.right() + 6.0,
        359.0,
        &t.of,
        mono(12.0),
        c.text2,
        room,
    );

    let block = (end - x - 19.0 * 2.0) / 20.0;
    for i in 0..20 {
        let r = rect(x + i as f32 * (block + 2.0), 378.0, block, 14.0);
        let color = if i < t.filled {
            fill
        } else if i == t.filled && t.partial {
            fill.gamma_multiply(0.5)
        } else {
            soft
        };
        p.rect_filled(r, 0.0, color);
    }

    let y = 409.0;
    let anchor = Align2::LEFT_CENTER;
    let mut at = x;
    for (arrow, value) in [("↓", &t.down), ("↑", &t.up)] {
        if let Some(value) = value {
            let words = format!("{arrow} {value} GB");
            let shown = text(p, pos2(at, y), anchor, &words, mono(11.0), c.text2, 0.0);
            at = shown.right() + 12.0;
        }
    }
    if t.block > 0 {
        let words = format!("= {} GB", t.block);
        let at = pos2(end, y);
        let shown = text(
            p,
            at,
            Align2::RIGHT_CENTER,
            &words,
            mono(11.0),
            c.text3,
            0.0,
        );
        p.rect_filled(rect(shown.left() - 11.0, y - 5.5, 6.0, 11.0), 0.0, fill);
    }

    for (y, words) in [
        (434.0, t.cap_from.as_str()),
        (449.0, l.telemetry_quota_counted_here()),
    ] {
        let words = format!("> {words}");
        line(p, x, y, &words, mono(10.0), c.text3, end - x);
    }
}

/// Charon keeps no session history, so this card stays empty on purpose.
fn history_card(p: &Painter, f: &Frame) {
    let c = f.c;
    let l = f.view.lang;
    let card = rect(SIDE, 493.0, 286.0, 255.0);
    let fill = if c.light {
        rgba(0xFFFFFF, 0.54)
    } else {
        rgba(0x161616, 0.4)
    };
    p.rect_filled(card, 16.0, fill);
    let edge = card.shrink(0.5);
    let mut points = Vec::new();
    for (corner, start) in [
        (edge.left_top() + vec2(16.0, 16.0), 180.0f32),
        (edge.right_top() + vec2(-16.0, 16.0), 270.0),
        (edge.right_bottom() + vec2(-16.0, -16.0), 0.0),
        (edge.left_bottom() + vec2(16.0, -16.0), 90.0),
    ] {
        for i in 0..=6 {
            let angle = (start + 15.0 * i as f32).to_radians();
            points.push(corner + 16.0 * vec2(angle.cos(), angle.sin()));
        }
    }
    points.push(points[0]);
    p.extend(Shape::dashed_line(
        &points,
        Stroke::new(1.0, c.divider),
        4.0,
        4.0,
    ));

    let x = SIDE + 16.0;
    let end = card.right() - 16.0;
    let head = format!("> {}", l.telemetry_history_card_title());
    label(p, x, 517.0, &head, c.text2);
    let later = l.telemetry_history_later_badge();
    let w = paint::pill_width(p, later, bold(9.0), 7.0) + 3.0;
    let badge = rect(end - w, 507.0, w, 20.0);
    p.rect_filled(badge, 6.0, c.surface2);
    let mid = badge.center();
    let anchor = Align2::CENTER_CENTER;
    text(p, mid, anchor, later, bold(9.0), c.text3, 0.7);

    pixel::ghost(p, pos2(x, 578.0), 3.0, pixel::ASLEEP, c.light);
    let words = x + 62.0;
    let title = l.telemetry_history_title();
    line(p, words, 588.0, title, semibold(14.0), c.text, end - words);
    let about = l.telemetry_history_empty_desc();
    let galley = wrapped(p, about, sans(12.0), c.text2, end - words, 4, 17.0, 0.0);
    p.galley(pos2(words, 601.0), galley, c.text2);

    p.hline(x..=end, 685.5, Stroke::new(1.0, c.divider));
    for (y, name) in [
        (703.0, l.telemetry_history_uptime()),
        (727.0, l.telemetry_history_past_sessions()),
    ] {
        label(p, x, y, name, c.text3);
        let at = pos2(end, y);
        let dots = "· · ·";
        let ink = c.text3.gamma_multiply(0.6);
        text(p, at, Align2::RIGHT_CENTER, dots, mono(12.0), ink, 2.4);
    }
}
