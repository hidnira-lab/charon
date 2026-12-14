//! The Updates screen, placed as on the UpdatesDesktop board: the core and the
//! app side by side, then the file update and the rules. What it says is decided
//! in [`crate::updates_view`].

use crate::client::Snapshot;
use crate::form;
use crate::paint::{self, bold, label, line, mono, sans, semibold, wrapped};
use crate::shell::{area, rect, text};
use crate::theme::{Colors, Tone as Ink};
use crate::tr::Lang;
use crate::updates_view::{self as uv, Button, Card, Do, Mark, Sent, Tone};
use crate::{pixel, trust};
use charon_core::proto::{
    ApplyUpdate, ApplyWhen, Config, Empty, Settings as Rules, UpdateKind, command::Kind as Cmd,
};
use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// SHA-256 of the primary release key.
const FINGERPRINT: &str =
    "SHA256: eb8ccdaedf05f04707c7bb4be99aadafc0f93ca801b89abd32b48700b2c97034";

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    pub snapshot: &'a Snapshot,
    pub edge: Color32,
    /// The animation clock, for the moving progress stripes.
    pub ms: u64,
}

pub enum Act {
    Back,
    Send(Cmd),
    Save(Box<Config>),
    /// Ask the service for the staged installer and run it.
    Install,
    ChooseFile,
    Releases,
    EditServers,
}

pub struct Updates {
    /// Core card, app card, file card, rules.
    heights: [f32; 4],
    /// The file the user chose.
    pub sent: Sent,
    /// How many answers the service had given when "Check now" was pressed.
    checking: Option<u32>,
    copied_until: f64,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            heights: [0.0; 4],
            sent: Sent::None,
            checking: None,
            copied_until: 0.0,
        }
    }
}

fn ink(c: &Colors, tone: Tone) -> Ink {
    match tone {
        Tone::Ok => c.connected,
        Tone::Warn => c.transition,
        Tone::Idle => c.idle,
    }
}

/// A status chip: a square and a word on a soft ground. Gives its width.
fn chip(ui: &Ui, c: &Colors, right: f32, y: f32, words: &str, tone: Tone) -> f32 {
    let p = ui.painter();
    let colors = ink(c, tone);
    let w = paint::pill_width(p, words, bold(10.0), 8.0) + 12.0 + words.len() as f32 * 0.4;
    let r = rect(right - w, y, w, 22.0);
    p.rect_filled(r, 4.0, colors.soft);
    p.rect_filled(rect(r.left() + 8.0, y + 8.0, 6.0, 6.0), 0.0, colors.text);
    let at = pos2(r.left() + 20.0, y + 11.0);
    text(
        p,
        at,
        Align2::LEFT_CENTER,
        words,
        bold(10.0),
        colors.text,
        0.6,
    );
    w
}

fn pill_w(ui: &Ui, b: &Button) -> f32 {
    paint::pill_width(ui.painter(), &b.label, bold(12.0), 16.0)
}

/// A button of a card, its left top corner at `at`.
fn pill(ui: &Ui, c: &Colors, at: egui::Pos2, b: &Button, id: &str) -> bool {
    let r = Rect::from_min_size(at, vec2(pill_w(ui, b), 36.0));
    let response = if b.on() {
        area(ui, r, (id, &b.label), &b.label)
    } else {
        form::off_button(ui, r, (id, &b.label), &b.label)
    };
    let p = ui.painter();
    let dim = if b.on() { 1.0 } else { 0.4 };
    let words = if b.primary {
        p.rect_filled(r, 18.0, c.text.gamma_multiply(dim));
        c.bg
    } else {
        if b.on() && response.hovered() {
            p.rect_filled(r, 18.0, c.surface2);
        }
        let stroke = Stroke::new(1.0, c.control_border.gamma_multiply(dim));
        p.rect_stroke(r, 18.0, stroke, StrokeKind::Inside);
        c.text.gamma_multiply(dim)
    };
    let mid = r.center();
    text(
        p,
        mid,
        Align2::CENTER_CENTER,
        &b.label,
        bold(12.0),
        words,
        0.0,
    );
    b.on() && response.clicked()
}

/// An 8 px bar with stripes that march.
fn bar(ui: &Ui, c: &Colors, r: Rect, percent: u32, ms: u64) {
    let p = ui.painter();
    p.rect_filled(r, 2.0, c.surface2);
    let full = rect(
        r.left(),
        r.top(),
        r.width() * percent as f32 / 100.0,
        r.height(),
    );
    p.rect_filled(full, 2.0, c.transition.dot);
    let clip = p.with_clip_rect(full.intersect(p.clip_rect()));
    let shine = Color32::from_white_alpha(46);
    let mut x = r.left() - 8.0 + (ms % 600 / 150) as f32 * 4.0;
    while x < full.right() {
        clip.rect_filled(rect(x, r.top(), 4.0, r.height()), 0.0, shine);
        x += 8.0;
    }
}

fn save_rule(s: &Snapshot, change: impl FnOnce(&mut Rules)) -> Act {
    let mut config = s.config.clone();
    change(config.settings.get_or_insert_default());
    Act::Save(Box::new(config))
}

fn run(act: Do) -> Option<Act> {
    let apply = |when| {
        Act::Send(Cmd::ApplyUpdate(ApplyUpdate {
            kind: UpdateKind::Core as i32,
            when: when as i32,
        }))
    };
    Some(match act {
        Do::ApplyNow => apply(ApplyWhen::ApplyNow),
        Do::ApplyLater => apply(ApplyWhen::Disconnected),
        Do::Rollback => Act::Send(Cmd::RollbackCore(Empty {})),
        Do::Check => Act::Send(Cmd::CheckUpdate(Empty {})),
        Do::EditServers => Act::EditServers,
        Do::Install => Act::Install,
        Do::Releases => Act::Releases,
        Do::Choose => Act::ChooseFile,
        Do::CopyLog | Do::Download | Do::Cancel => return None,
    })
}

impl Updates {
    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let c = f.c;
        let l = f.lang;
        let s = f.snapshot;
        let p = ui.painter().clone();
        let mut pressed: Option<Do> = None;
        let mut act = None;

        if trust::header(ui, c, l.updates_tag(), l.updates_title()) {
            act = Some(Act::Back);
        }
        if self.checking.is_some_and(|seen| seen != s.answers) {
            self.checking = None;
        }
        let words = l.upd_check_now();
        let w = paint::pill_width(&p, words, bold(12.0), 14.0);
        let r = rect(1000.0 - w, 70.0, w, 32.0);
        let ready = self.checking.is_none();
        let check = Button {
            label: words.into(),
            act: Do::Check,
            primary: false,
        };
        let response = if ready {
            area(ui, r, "check", words)
        } else {
            form::off_button(ui, r, "check", words)
        };
        if ready && response.hovered() {
            p.rect_filled(r, 16.0, c.surface2);
        }
        let dim = if ready { 1.0 } else { 0.4 };
        let stroke = Stroke::new(1.0, c.control_border.gamma_multiply(dim));
        p.rect_stroke(r, 16.0, stroke, StrokeKind::Inside);
        let ink_color = c.text.gamma_multiply(dim);
        let mid = r.center();
        let anchor = Align2::CENTER_CENTER;
        text(&p, mid, anchor, words, bold(12.0), ink_color, 0.0);
        if ready && response.clicked() {
            pressed = Some(check.act);
        }
        let now = ui.input(|i| i.time);
        let note = if now < self.copied_until {
            Some(l.upd_log_copied())
        } else {
            (!ready).then(|| l.upd_checking_line())
        };
        if let Some(note) = note {
            let at = pos2(r.left() - 12.0, mid.y);
            let anchor = Align2::RIGHT_CENTER;
            text(&p, at, anchor, note, mono(11.0), c.text3, 0.0);
        }

        let view = rect(96.0, 113.0, 918.0, 635.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(view), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.set_clip_rect(view);
            egui::ScrollArea::vertical()
                .id_salt("updates")
                .auto_shrink(false)
                .show(ui, |ui| {
                    let top = ui.cursor().top();
                    let before = self.heights;
                    let mut y = top;
                    let mut to_file = false;
                    if !uv::online(s) {
                        let (height, link) = offline(ui, f, y);
                        to_file = link;
                        y += height + 14.0;
                    }
                    let tall = before[0].max(before[1]);
                    let core = uv::core(l, s);
                    let app = uv::app(l, s);
                    let cards = [(96.0, core, "core"), (556.0, app, "app")];
                    for (i, (x, card, id)) in cards.into_iter().enumerate() {
                        self.heights[i] = self.card(ui, f, x, y, tall, &card, id, &mut pressed);
                    }
                    y += self.heights[0].max(self.heights[1]) + 14.0;
                    let file_top = y;
                    self.heights[2] = self.file(ui, f, y, &mut pressed);
                    y += self.heights[2] + 14.0;
                    self.heights[3] = self.rules(ui, f, y, &mut act);
                    y += self.heights[3];
                    let end = pos2(1000.0, y);
                    ui.allocate_rect(Rect::from_min_max(pos2(96.0, top), end), Sense::hover());
                    if to_file {
                        let file = rect(96.0, file_top, 904.0, self.heights[2]);
                        ui.scroll_to_rect(file, Some(egui::Align::Center));
                    }
                    if before != self.heights {
                        ui.ctx().request_repaint();
                    }
                });
        });

        match pressed {
            Some(Do::CopyLog) => {
                let lines: Vec<&str> = s.logs.core.iter().map(|l| l.text.as_str()).collect();
                ui.ctx().copy_text(lines.join("\n"));
                self.copied_until = now + 2.0;
            }
            Some(press) => {
                if press == Do::Check {
                    self.checking = Some(s.answers);
                    self.sent = Sent::None;
                }
                act = run(press).or(act);
            }
            None => {}
        }
        act
    }

    /// One of the two update cards. Gives the height its content needs.
    #[allow(clippy::too_many_arguments)]
    fn card(
        &self,
        ui: &mut Ui,
        f: &Frame,
        x: f32,
        top: f32,
        tall: f32,
        v: &Card,
        id: &str,
        pressed: &mut Option<Do>,
    ) -> f32 {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        if tall > 0.0 {
            paint::card(&p, rect(x, top, 444.0, tall), c, f.edge, &[]);
        }
        let left = x + 16.0;
        let right = x + 428.0;
        let width = right - left;
        let chip_w = chip(ui, c, right, top + 14.0, &v.chip, v.tone);
        let tag = format!("> {}", v.tag);
        let room = width - chip_w - 8.0;
        line(&p, left, top + 25.0, &tag, bold(10.0), c.text2, room);
        let mut y = top + 58.0;

        let at = pos2(left, y);
        let anchor = Align2::LEFT_CENTER;
        let shown = text(&p, at, anchor, &v.current, bold(22.0), c.text, -0.44);
        if let Some(next) = &v.next {
            let at = pos2(shown.right() + 10.0, y);
            let arrow = text(&p, at, anchor, "→", mono(13.0), c.text3, 0.0);
            let at = pos2(arrow.right() + 10.0, y);
            text(&p, at, anchor, next, bold(22.0), c.accent_text, -0.44);
        }
        y += 20.0;

        let block = |y: &mut f32, words: &str, color: Color32, rows: usize| {
            let galley = wrapped(&p, words, mono(10.0), color, width, rows, 15.0, 0.0);
            let height = galley.size().y;
            p.galley(pos2(left, *y), galley, color);
            *y += height + 8.0;
        };
        if let Some(meta) = &v.meta {
            block(&mut y, &format!("> {meta}"), c.text3, 3);
        }
        if let Some((percent, words)) = &v.progress {
            bar(ui, c, rect(left, y, width, 8.0), *percent, f.ms);
            y += 19.0;
            let anchor = Align2::LEFT_CENTER;
            text(&p, pos2(left, y), anchor, words, mono(10.0), c.text2, 0.0);
            let value = format!("{percent}%");
            let anchor = Align2::RIGHT_CENTER;
            text(&p, pos2(right, y), anchor, &value, mono(10.0), c.text2, 0.0);
            y += 14.0;
        }
        if !v.steps.is_empty() {
            let height = 16.0 + 22.0 * v.steps.len() as f32 - 6.0;
            p.rect_filled(rect(left, y, width, height), 10.0, c.bg);
            for (i, (name, sub, mark)) in v.steps.iter().enumerate() {
                let mid = y + 16.0 + 22.0 * i as f32;
                let tick = rect(left + 10.0, mid - 7.0, 14.0, 14.0);
                let edge = match mark {
                    Mark::Pend => c.control_border.gamma_multiply(0.6),
                    Mark::Done => c.accent_text,
                    Mark::Act | Mark::Fail => c.transition.dot,
                };
                if *mark == Mark::Done {
                    p.rect_filled(tick, 0.0, edge);
                    pixel::icon(&p, tick.shrink(2.5), pixel::CHECK, c.bg);
                } else {
                    let stroke = Stroke::new(2.0, edge);
                    p.rect_stroke(tick, 0.0, stroke, StrokeKind::Inside);
                }
                let color = if *mark == Mark::Pend { c.text3 } else { c.text };
                let sub_color = if *mark == Mark::Fail {
                    c.transition.text
                } else {
                    c.text3
                };
                // The step keeps its name; the note after it gives way.
                let at = pos2(left + 34.0, mid);
                let anchor = Align2::LEFT_CENTER;
                let shown = text(&p, at, anchor, name, semibold(12.0), color, 0.0);
                let room = right - 18.0 - shown.right();
                let w = paint::pill_width(&p, sub, mono(10.0), 0.0).min(room);
                let x = right - 10.0 - w;
                line(&p, x, mid, sub, mono(10.0), sub_color, w + 0.5);
            }
            y += height + 8.0;
        }
        if v.signed {
            pixel::icon(
                &p,
                rect(left, y + 1.0, 12.0, 12.0),
                pixel::SHIELD,
                c.accent_text,
            );
            let note = l.updates_core_trust_note();
            let galley = wrapped(&p, note, mono(10.0), c.text3, width - 20.0, 3, 14.0, 0.0);
            let height = galley.size().y;
            p.galley(pos2(left + 20.0, y), galley, c.text3);
            y += height + 6.0;
            label(&p, left, y + 6.0, l.upd_signing_key_label(), c.text3);
            y += 14.0;
            let key = egui::RichText::new(FINGERPRINT)
                .font(mono(9.0))
                .color(c.accent_text);
            let room = rect(left, y, width, 28.0);
            ui.put(room, egui::Label::new(key).selectable(true).wrap());
            y += 34.0;
        }
        if !v.buttons.is_empty() {
            let mut at = pos2(left, y);
            for b in &v.buttons {
                let w = pill_w(ui, b);
                if at.x > left && at.x + w > right {
                    at = pos2(left, at.y + 44.0);
                }
                if pill(ui, c, at, b, id) {
                    *pressed = Some(b.act);
                }
                at.x += w + 8.0;
            }
            y = at.y + 44.0;
        }
        if let Some(foot) = &v.foot {
            block(&mut y, &format!("> {foot}"), c.text3, 3);
        }
        y + 8.0 - top
    }

    fn file(&self, ui: &mut Ui, f: &Frame, top: f32, pressed: &mut Option<Do>) -> f32 {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let v = uv::file(l, f.snapshot, self.sent);
        let height = self.heights[2];
        if height > 0.0 {
            paint::card(&p, rect(96.0, top, 904.0, height), c, f.edge, &[]);
        }
        let tile = rect(112.0, top + 14.0, 36.0, 36.0);
        p.rect_filled(tile, 10.0, c.surface2);
        pixel::icon(&p, tile.shrink(8.0), pixel::FILE, c.text2);
        let button_w = v.button.as_ref().map_or(0.0, |b| pill_w(ui, b));
        let right = 984.0 - button_w - 16.0;
        let title = format!("> {}", l.updates_file_card_title());
        let shown = label(&p, 160.0, top + 22.0, &title, c.text2);
        if let Some(word) = v.chip {
            let w = paint::pill_width(&p, word, bold(10.0), 8.0) + 12.0;
            chip(ui, c, shown.right() + 8.0 + w, top + 11.0, word, v.tone);
        }
        let color = if v.tone == Tone::Warn {
            c.transition.text
        } else {
            c.text2
        };
        let width = right - 160.0;
        let galley = wrapped(&p, &v.text, sans(12.0), color, width, 3, 16.0, 0.0);
        let mut y = top + 36.0 + galley.size().y;
        p.galley(pos2(160.0, top + 34.0), galley, color);
        if let Some(percent) = v.progress {
            bar(
                ui,
                c,
                rect(160.0, y + 2.0, width - 44.0, 8.0),
                percent,
                f.ms,
            );
            let value = format!("{percent}%");
            let at = pos2(right, y + 6.0);
            let anchor = Align2::RIGHT_CENTER;
            text(&p, at, anchor, &value, mono(10.0), c.text2, 0.0);
            y += 16.0;
        }
        let height = (y + 12.0 - top).max(64.0);
        if let Some(b) = &v.button {
            let at = pos2(984.0 - button_w, top + height / 2.0 - 18.0);
            if pill(ui, c, at, b, "file") {
                *pressed = Some(b.act);
            }
        }
        height
    }

    fn rules(&self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        if self.heights[3] > 0.0 {
            let ground = rect(96.0, top, 904.0, self.heights[3]);
            paint::card(&p, ground, c, f.edge, &[]);
        }
        let title = format!("> {}", l.upd_rules_title());
        label(&p, 112.0, top + 20.0, &title, c.text2);
        let rules = f.snapshot.config.settings.clone().unwrap_or_default();
        let rows = [
            (
                l.upd_rule_check(),
                l.upd_rule_check_line(),
                !rules.update_check_off,
            ),
            (
                l.upd_rule_download(),
                l.upd_rule_download_line(),
                !rules.background_download_off,
            ),
            (
                l.upd_rule_keep_core(),
                l.upd_rule_keep_core_line(),
                !rules.previous_core_off,
            ),
        ];
        for (i, (name, words, on)) in rows.into_iter().enumerate() {
            let x = 112.0 + 450.0 * (i % 2) as f32;
            let y = top + 36.0 + 48.0 * (i / 2) as f32;
            let mut dash = x;
            while dash < x + 422.0 {
                p.hline(dash..=dash + 3.0, y + 0.5, Stroke::new(1.0, c.divider));
                dash += 6.0;
            }
            line(&p, x, y + 16.0, name, semibold(13.0), c.text, 360.0);
            line(&p, x, y + 34.0, words, mono(10.0), c.text3, 360.0);
            let switch = rect(x + 378.0, y + 12.0, 44.0, 24.0);
            if form::switch(ui, c, switch, name, on) {
                *act = Some(save_rule(f.snapshot, |r| match i {
                    0 => r.update_check_off = on,
                    1 => r.background_download_off = on,
                    _ => r.previous_core_off = on,
                }));
            }
        }
        36.0 + 96.0 + 8.0
    }
}

/// The banner shown without a tunnel. Gives its height and whether the link to
/// the file update was pressed.
fn offline(ui: &Ui, f: &Frame, top: f32) -> (f32, bool) {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter();
    let link = l.updates_offline_banner_action_file();
    let link_w = paint::pill_width(p, link, bold(11.0), 0.0);
    let width = 1000.0 - link_w - 32.0 - 126.0;
    let words = l.upd_offline_text();
    let galley = wrapped(p, words, sans(12.0), c.text, width, 3, 16.0, 0.0);
    let height = galley.size().y + 38.0;
    p.rect_filled(rect(96.0, top, 904.0, height), 16.0, c.transition.soft);
    // The checker strip down the left edge.
    let mut squares = Vec::new();
    let rows = ((height - 24.0) / 4.0) as usize;
    for row in 0..rows {
        for col in 0..3 {
            if (row + col) % 2 == 0 {
                let at = rect(
                    96.0 + 4.0 * col as f32,
                    top + 12.0 + 4.0 * row as f32,
                    4.0,
                    4.0,
                );
                squares.push((at, c.transition.dot));
            }
        }
    }
    pixel::blocks(p, squares);
    label(p, 126.0, top + 16.0, l.upd_offline_tag(), c.transition.text);
    p.galley(pos2(126.0, top + 28.0), galley, c.text);
    let at = pos2(984.0, top + height / 2.0);
    let anchor = Align2::RIGHT_CENTER;
    let shown = text(p, at, anchor, link, bold(11.0), c.text, 0.0);
    let under = Stroke::new(1.0, c.text);
    p.hline(shown.x_range(), shown.bottom(), under);
    let pressed = area(ui, shown.expand(4.0), "to-file", link).clicked();
    (height, pressed)
}
