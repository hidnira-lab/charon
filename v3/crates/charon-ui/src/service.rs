//! The screen shown while the window cannot use the service (board: Service*):
//! not running, starting, not startable, another protocol, being repaired, and
//! the short good news afterwards.

use crate::client::Link;
use crate::dial::{self, Eyes};
use crate::form;
use crate::paint::{self, bold, mono, sans, semibold, wrapped};
use crate::pixel;
use crate::shell::{area, rect, text};
use crate::theme::{Colors, rgba};
use crate::tr::Lang;
use eframe::egui::{
    self, Align, Align2, Color32, Painter, Rect, Stroke, StrokeKind, Ui, pos2, text::LayoutJob,
    vec2,
};

/// What the window itself is doing about the service.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Busy {
    #[default]
    Nothing,
    Starting,
    Repairing,
}

/// How the service came back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recovery {
    Back,
    Updated,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Stopped,
    Starting,
    StartFailed,
    NeedsUpdate(u32),
    Repairing,
    Running(Recovery),
}

/// What the screen remembers between frames.
#[derive(Default)]
pub struct Service {
    pub busy: Busy,
    pub failed: bool,
    pub recovered: Option<Recovery>,
    /// Until when the started service may take to answer.
    pub awaiting: Option<f64>,
    /// The window met a service that speaks another protocol.
    mismatched: bool,
}

/// How long a started service may take before it counts as failed.
const PATIENCE: f64 = 10.0;

impl Service {
    /// The screen to show, or none while everything works.
    pub fn kind(&self, link: Link) -> Option<Kind> {
        if let Some(how) = self.recovered {
            return Some(Kind::Running(how));
        }
        match self.busy {
            Busy::Starting => Some(Kind::Starting),
            Busy::Repairing => Some(Kind::Repairing),
            Busy::Nothing => match link {
                Link::Ready => None,
                Link::NeedsUpdate { service_protocol } => Some(Kind::NeedsUpdate(service_protocol)),
                Link::Connecting if self.failed => Some(Kind::StartFailed),
                Link::Connecting => Some(Kind::Stopped),
            },
        }
    }

    /// Follows the link each frame. `now` is the window's clock in seconds.
    pub fn follow(&mut self, link: Link, now: f64) {
        match link {
            Link::Ready => {
                self.failed = false;
                if std::mem::take(&mut self.mismatched) {
                    self.recovered = Some(Recovery::Updated);
                }
                if self.awaiting.take().is_some() {
                    self.busy = Busy::Nothing;
                    self.recovered = Some(Recovery::Back);
                }
            }
            Link::NeedsUpdate { .. } => self.mismatched = true,
            Link::Connecting => {}
        }
        if self.awaiting.is_some_and(|end| now > end) {
            self.awaiting = None;
            self.busy = Busy::Nothing;
            self.failed = true;
        }
    }

    /// The command to start or repair went through: now the service has to
    /// answer.
    pub fn launched(&mut self, now: f64) {
        self.awaiting = Some(now + PATIENCE);
    }

    /// It did not go through. A refused permission question is not a failure.
    pub fn gave_up(&mut self, failed: bool) {
        self.busy = Busy::Nothing;
        self.failed = failed;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Start,
    Repair,
    OpenGuide,
    /// Get the newer version.
    Update,
    OpenCharon,
    ReleaseTool,
}

struct Words {
    badge: &'static str,
    title: &'static str,
    body: String,
    line: Option<String>,
    note: Option<&'static str>,
}

fn words(l: Lang, kind: Kind, server: Option<&str>) -> Words {
    let w = |badge, title, body: &str| Words {
        badge,
        title,
        body: body.to_owned(),
        line: None,
        note: None,
    };
    match kind {
        Kind::Stopped => Words {
            line: Some(l.svc_retry_line().into()),
            ..w(
                l.svc_badge_stopped(),
                l.service_not_running_title(),
                l.service_not_running_body(),
            )
        },
        Kind::Starting => Words {
            line: Some(l.svc_starting_line().into()),
            ..w(
                l.svc_badge_starting(),
                l.svc_starting_title(),
                l.svc_starting_body(),
            )
        },
        Kind::StartFailed => Words {
            line: Some(l.svc_retry_line().into()),
            note: Some(l.svc_failed_note()),
            ..w(
                l.svc_badge_failed(),
                l.svc_failed_title(),
                l.svc_failed_body(),
            )
        },
        Kind::NeedsUpdate(service) => {
            let window = crate::client::PROTOCOL;
            Words {
                line: Some(if service > 0 {
                    l.svc_mismatch_line(window, service)
                } else {
                    l.svc_mismatch_line_window(window)
                }),
                note: Some(l.svc_mismatch_note()),
                ..w(
                    l.svc_badge_mismatch(),
                    l.service_needs_update_title(),
                    l.service_needs_update_body(),
                )
            }
        }
        Kind::Repairing => Words {
            line: Some(l.svc_install_line_admin().into()),
            ..w(
                l.svc_badge_repairing(),
                l.svc_repairing_title(),
                l.svc_repairing_body(),
            )
        },
        Kind::Running(how) => {
            let body = match (how, server) {
                (Recovery::Updated, Some(s)) => l.svc_running_body_updated(s),
                (Recovery::Updated, None) => l.svc_running_body_updated_none().into(),
                (Recovery::Back, _) => l.svc_running_body_back().into(),
            };
            Words {
                body,
                ..w(l.svc_badge_running(), l.svc_running_title(), "")
            }
        }
    }
}

/// Centred, wrapped text with its top at `y`. Gives its height.
fn centred(
    p: &Painter,
    y: f32,
    s: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
    line: f32,
) -> f32 {
    let mut job = LayoutJob::single_section(
        s.to_owned(),
        egui::TextFormat {
            font_id: font,
            color,
            line_height: Some(line),
            ..Default::default()
        },
    );
    job.wrap.max_width = width;
    job.halign = Align::Center;
    let galley = p.layout_job(job);
    let height = galley.size().y;
    p.galley(pos2(512.0, y), galley, color);
    height
}

struct Pill {
    label: &'static str,
    icon: &'static str,
    act: Option<Act>,
    primary: bool,
}

fn pill_w(p: &Painter, pill: &Pill) -> f32 {
    let icon = if pill.icon.is_empty() { 0.0 } else { 24.0 };
    paint::pill_width(p, pill.label, bold(13.0), 18.0) + icon
}

/// A row of pills centred at `y`. Gives the one pressed.
fn pills(ui: &Ui, c: &Colors, y: f32, list: &[Pill]) -> Option<Act> {
    let p = ui.painter();
    let total: f32 = list.iter().map(|b| pill_w(p, b) + 8.0).sum::<f32>() - 8.0;
    let mut x = (512.0 - total / 2.0).round();
    let mut pressed = None;
    for b in list {
        let r = Rect::from_min_size(pos2(x, y), vec2(pill_w(p, b), 40.0));
        x = r.right() + 8.0;
        let response = if b.act.is_some() {
            area(ui, r, b.label, b.label)
        } else {
            form::off_button(ui, r, b.label, b.label)
        };
        let dim = if b.act.is_some() { 1.0 } else { 0.4 };
        let ink = if b.primary {
            p.rect_filled(r, 20.0, c.text);
            c.bg
        } else {
            if b.act.is_some() && response.hovered() {
                p.rect_filled(r, 20.0, c.surface2);
            }
            let stroke = Stroke::new(1.0, c.control_border.gamma_multiply(dim));
            p.rect_stroke(r, 20.0, stroke, StrokeKind::Inside);
            c.text.gamma_multiply(dim)
        };
        let mut left = r.left() + 18.0;
        if !b.icon.is_empty() {
            pixel::icon(p, rect(left, y + 12.0, 16.0, 16.0), b.icon, ink);
            left += 24.0;
        }
        let at = pos2(left, r.center().y);
        text(p, at, Align2::LEFT_CENTER, b.label, bold(13.0), ink, 0.0);
        if response.clicked() {
            pressed = b.act;
        }
    }
    pressed
}

fn actions(l: Lang, kind: Kind) -> Vec<Pill> {
    let pill = |label, icon, act, primary| Pill {
        label,
        icon,
        act,
        primary,
    };
    let guide = || {
        pill(
            l.service_open_guide(),
            pixel::EXT,
            Some(Act::OpenGuide),
            false,
        )
    };
    match kind {
        Kind::Stopped => vec![
            pill(
                l.service_start_action(),
                pixel::POWER,
                Some(Act::Start),
                true,
            ),
            guide(),
        ],
        Kind::StartFailed => vec![
            pill(
                l.service_repair_installer(),
                pixel::WRENCH,
                Some(Act::Repair),
                true,
            ),
            guide(),
        ],
        Kind::NeedsUpdate(_) => vec![
            pill(
                l.service_update_action(),
                pixel::DOWNLOAD,
                Some(Act::Update),
                true,
            ),
            pill(l.service_update_from_file(), "", None, false),
        ],
        Kind::Running(_) => vec![pill(
            l.svc_open_charon(),
            pixel::CHEV_RIGHT,
            Some(Act::OpenCharon),
            true,
        )],
        Kind::Starting | Kind::Repairing => Vec::new(),
    }
}

/// The ghost on its dotted tile, asleep while nothing runs.
fn mascot(p: &Painter, c: &Colors, y: f32, kind: Kind, ms: u64) {
    let tile = rect(440.0, y, 144.0, 144.0);
    let fill = if c.light { 0xF3F3F3 } else { 0x181818 };
    p.rect_filled(tile, 24.0, rgba(fill, 1.0));
    paint::dots(p, tile.shrink(8.0), c.divider);
    let stroke = Stroke::new(1.0, c.surface2);
    p.rect_stroke(tile, 24.0, stroke, StrokeKind::Inside);
    let asleep = matches!(
        kind,
        Kind::Stopped | Kind::StartFailed | Kind::NeedsUpdate(_)
    );
    let eyes = match kind {
        Kind::Running(_) => Eyes::Open,
        Kind::Starting | Kind::Repairing => Eyes::Half,
        _ => Eyes::Sleep,
    };
    let bob = if asleep && ms % 3600 >= 1800 {
        3.0
    } else {
        0.0
    };
    let at = tile.min + vec2(23.0, 25.0 + bob);
    dial::big_ghost(p, at, 3.0, eyes, false, c.light);
    if asleep {
        for (x, y, scale, offset) in [(87.0, 49.0, 2.0, 0), (109.0, 23.0, 3.0, 1500)] {
            // The z rises and fades in five steps of a three second loop.
            let t = ((ms + offset) % 3000) / 600;
            let (alpha, dx, dy) = [
                (1.0, 0.0, 0.0),
                (1.0, 2.0, -4.0),
                (0.9, 4.0, -8.0),
                (0.7, 6.0, -12.0),
                (0.3, 8.0, -16.0),
            ][t as usize];
            let (alpha, dx, dy) = if ms == 0 {
                (1.0, 0.0, 0.0)
            } else {
                (alpha, dx, dy)
            };
            let ink = rgba(0xA3A3A3, alpha);
            let rows = ["zzzzz", "...z.", "..z..", ".z...", "zzzzz"];
            let at = tile.min + vec2(x + dx, y + dy);
            pixel::sprite(p, at, &rows, scale, |ch| (ch == 'z').then_some(ink));
        }
    }
}

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    /// The server the running tunnel used, when known.
    pub server: Option<&'a str>,
    /// The animation clock; zero when nothing should move.
    pub ms: u64,
}

/// The content height of the last frame keeps the column centred.
pub fn show(ui: &mut Ui, f: &Frame, kind: Kind, height: &mut f32) -> Option<Act> {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter().clone();
    let w = words(l, kind, f.server);
    let top = (396.0 - *height / 2.0).max(52.0).round();
    let mut y = top;
    let mut act = None;

    mascot(&p, c, y, kind, f.ms);
    y += 144.0 + 18.0;

    let running = matches!(kind, Kind::Running(_));
    let tone = if running { c.connected } else { c.transition };
    let spacing = 0.9 * w.badge.chars().count() as f32;
    let width = paint::pill_width(&p, w.badge, bold(11.0), 10.0) + 16.0 + spacing;
    let badge = rect((512.0 - width / 2.0).round(), y, width, 24.0);
    p.rect_filled(badge, 6.0, tone.soft);
    let square = rect(badge.left() + 10.0, y + 8.0, 8.0, 8.0);
    p.rect_filled(square, 0.0, tone.text);
    let at = pos2(badge.left() + 26.0, badge.center().y);
    text(
        &p,
        at,
        Align2::LEFT_CENTER,
        w.badge,
        bold(11.0),
        tone.text,
        0.9,
    );
    y += 24.0 + 14.0;

    y += centred(&p, y, w.title, semibold(24.0), c.text, 600.0, 30.0) + 14.0;
    y += centred(&p, y, &w.body, sans(14.0), c.text2, 460.0, 21.0);

    if kind == Kind::Repairing {
        y += 18.0;
        let track = rect(332.0, y, 360.0, 8.0);
        p.rect_filled(track, 0.0, c.surface2);
        // No progress is reported: a block that travels says it is working.
        let at = if f.ms == 0 {
            0.0
        } else {
            (f.ms % 1600) as f32 / 1600.0 * 270.0
        };
        p.rect_filled(rect(332.0 + at, y, 90.0, 8.0), 0.0, c.transition.dot);
        y += 8.0;
    }

    let list = actions(l, kind);
    if !list.is_empty() {
        y += 20.0;
        act = pills(ui, c, y, &list);
        y += 40.0;
    }
    if let Some(line) = &w.line {
        y += 14.0;
        let working = matches!(kind, Kind::Starting | Kind::Repairing);
        let dots = if !working {
            0
        } else if f.ms == 0 {
            3
        } else {
            (f.ms % 1200) / 400 + 1
        };
        let line = format!("> {line}{}", ".".repeat(dots as usize));
        y += centred(&p, y, &line, mono(11.0), c.text3, 600.0, 16.0);
    }
    if let Some(note) = w.note {
        y += 14.0;
        let note = format!("> {note}");
        y += centred(&p, y, &note, mono(10.0), c.text3, 460.0, 15.0);
    }
    if matches!(kind, Kind::Stopped | Kind::Starting | Kind::StartFailed) {
        y += 32.0;
        if release_card(ui, c, l, y) {
            act = Some(Act::ReleaseTool);
        }
        y += 96.0;
    }
    let used = y - top;
    if used != *height {
        *height = used;
        ui.ctx().request_repaint();
    }
    act
}

/// How to take the filters off when the service cannot.
fn release_card(ui: &Ui, c: &Colors, l: Lang, y: f32) -> bool {
    let p = ui.painter();
    let card = rect(252.0, y, 520.0, 96.0);
    paint::card(p, card, c, Color32::TRANSPARENT, &[]);
    p.rect_filled(rect(268.0, y + 20.0, 8.0, 8.0), 0.0, c.transition.dot);
    let name = l.service_open_release_tool();
    let w = paint::pill_width(p, name, bold(12.0), 14.0);
    let button = rect(756.0 - w, card.center().y - 18.0, w, 36.0);
    let width = button.left() - 290.0 - 14.0;
    let kicker = l.svc_release_kicker();
    let at = pos2(290.0, y + 22.0);
    let ink = c.transition.text;
    text(p, at, Align2::LEFT_CENTER, kicker, bold(10.0), ink, 0.8);
    let body = l.svc_release_body();
    let galley = wrapped(p, body, sans(13.0), c.text2, width, 2, 19.0, 0.0);
    p.galley(pos2(290.0, y + 33.0), galley, c.text2);
    let sub = l.svc_release_sub();
    paint::line(p, 290.0, y + 82.0, sub, mono(10.0), c.text3, width);
    let response = area(ui, button, "release-tool", name);
    if response.hovered() {
        p.rect_filled(button, 18.0, c.surface2);
    }
    let stroke = Stroke::new(1.0, c.control_border);
    p.rect_stroke(button, 18.0, stroke, StrokeKind::Inside);
    let mid = button.center();
    text(p, mid, Align2::CENTER_CENTER, name, bold(12.0), c.text, 0.0);
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_started_service_has_to_answer() {
        let mut s = Service::default();
        assert_eq!(s.kind(Link::Connecting), Some(Kind::Stopped));
        s.busy = Busy::Starting;
        s.launched(0.0);
        s.follow(Link::Connecting, 5.0);
        assert_eq!(s.kind(Link::Connecting), Some(Kind::Starting));
        s.follow(Link::Connecting, PATIENCE + 1.0);
        assert_eq!(s.kind(Link::Connecting), Some(Kind::StartFailed));
        s.follow(Link::Ready, 20.0);
        assert_eq!(s.kind(Link::Ready), None);
    }

    #[test]
    fn coming_back_is_said_once() {
        let mut s = Service {
            busy: Busy::Starting,
            ..Service::default()
        };
        s.launched(0.0);
        s.follow(Link::Ready, 1.0);
        assert_eq!(s.kind(Link::Ready), Some(Kind::Running(Recovery::Back)));
        s.recovered = None;
        s.follow(Link::Ready, 2.0);
        assert_eq!(s.kind(Link::Ready), None);
        s.follow(
            Link::NeedsUpdate {
                service_protocol: 2,
            },
            3.0,
        );
        s.follow(Link::Ready, 4.0);
        assert_eq!(s.kind(Link::Ready), Some(Kind::Running(Recovery::Updated)));
    }
}
