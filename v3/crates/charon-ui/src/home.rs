//! The Home screen, placed as on the HomeDesktop board: an optional banner, the
//! scene and the connect card, four readouts and three cards. What it says is
//! decided in [`crate::home_view`].

use crate::glass::Time;
use crate::home_view::{
    Banner, Chip, ChipTone, Do, HomeView, Month, QuotaTone, Readout, Severity, Spark, country_name,
};
use crate::paint::{self, Glow, bold, label, line, mono, sans, semibold, wrapped};
use crate::prefs::Prefs;
use crate::scene::{self, Cell};
use crate::server_sheet::{self, Pick};
use crate::shell::{area, notch, rect, text};
use crate::theme::{Colors, Tone, rgba};
use crate::tr::Lang;
use crate::ui_state::UiState;
use crate::{dial, flags, pixel};
use eframe::egui::{
    self, Align2, Color32, OpenUrl, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
    epaint::CubicBezierShape, pos2, vec2,
};

/// Where the content starts and how wide it is (board: main, inside the rail).
const LEFT: f32 = 97.0;
const TOP: f32 = 58.0;
const WIDTH: f32 = 902.0;
const BOTTOM: f32 = 747.0;

const GUIDES: &str = "https://github.com/hidnira-lab/charon/blob/main/v2/guides";

/// What one frame of Home is drawn from.
pub struct Frame<'a> {
    pub c: &'a Colors,
    pub view: HomeView<'a>,
    /// The sky of the hour, and the edge colour it gives the cards.
    pub time: Time,
    pub edge: Color32,
    /// Milliseconds into the animation loops.
    pub ms: u64,
}

#[derive(Default)]
pub struct Home {
    pub(crate) prefs: Prefs,
    scene: Option<(Time, Vec<Cell>)>,
    confirm_release: bool,
    /// The "pick a server to try" sheet is open.
    choosing: bool,
}

/// The sky's main colour, which lights the node card (board: AMB).
fn sky(time: Time) -> Color32 {
    rgba(
        match time {
            Time::Morning => 0xA9CBEA,
            Time::Day => 0x60A1D9,
            Time::Dusk => 0x7D82AC,
            Time::Night => 0x2C3D53,
        },
        1.0,
    )
}

/// The ink of the second line of the connect card.
fn line_ink(c: &Colors, state: UiState) -> Color32 {
    use UiState::*;
    match state {
        Connected | OnBackup => c.connected.text,
        Verifying | Disconnected | Disconnecting | NoServer => c.text3,
        Blocked | ReconnectingHeld => c.critical.text,
        _ => c.transition.text,
    }
}

fn tone(c: &Colors, state: UiState) -> Tone {
    use crate::ui_state::Family::*;
    match state.family() {
        Connected => c.connected,
        Transition => c.transition,
        Critical => c.critical,
        Idle => c.idle,
    }
}

fn pulses(state: UiState) -> bool {
    use UiState::*;
    matches!(state, Verifying | WakingUp | Reconnecting | Switching)
}

/// 1.6 s of fading and back.
fn pulse(ms: u64) -> f32 {
    let t = (ms % 1600) as f32 / 1600.0;
    1.0 - 0.65 * (t * std::f32::consts::PI).sin()
}

impl Home {
    pub fn new() -> Self {
        Self {
            prefs: Prefs::load(),
            ..Self::default()
        }
    }

    /// Draws the page. The answer is the button that was pressed.
    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Do> {
        let mut act = None;
        let mut top = TOP;
        if let Some(banner) = f.view.banner() {
            top += self.banner(ui, f, &banner, &mut act) + 14.0;
        }
        self.place(ui, f, rect(LEFT, top, 558.0, 364.0));
        hero(ui, f, rect(LEFT + 572.0, top, 332.0, 364.0), &mut act);
        readouts(ui, f, top + 378.0);
        bottom_cards(ui, f, top + 476.0, &mut act);
        // A hold is only lifted after it is asked twice.
        if act == Some(Do::Release) {
            self.confirm_release = true;
            act = None;
        }
        if act == Some(Do::ChooseServer) {
            self.choosing = true;
            act = None;
        }
        act
    }

    /// The banner: held and critical, amber or information, with its striped
    /// edge. Returns its height.
    fn banner(&self, ui: &mut Ui, f: &Frame, b: &Banner, act: &mut Option<Do>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();
        let t = match b.severity {
            Severity::Critical => c.critical,
            Severity::Warning => c.transition,
            Severity::Info => c.connected,
        };

        let widths: Vec<f32> = b
            .buttons
            .iter()
            .map(|x| paint::pill_width(&p, &x.label, bold(12.0), 14.0))
            .collect();
        let website = l.home_help_website();
        let help = b.guide.map(|_| {
            let words = paint::pill_width(&p, l.home_help_link(), bold(11.0), 0.0);
            words + 6.0 + paint::pill_width(&p, website, bold(9.0), 6.0)
        });
        let items = widths.len() + usize::from(help.is_some());
        let right =
            widths.iter().sum::<f32>() + help.unwrap_or(0.0) + 8.0 * items.saturating_sub(1) as f32;

        let width = WIDTH - 12.0 - 28.0 - if items > 0 { right + 14.0 } else { 0.0 };
        let mut texts = vec![
            (
                wrapped(&p, &b.tag, bold(10.0), t.text, width, 1, 14.0, 0.8),
                t.text,
            ),
            (
                wrapped(&p, &b.text, sans(12.0), c.text, width, 3, 16.0, 0.0),
                c.text,
            ),
        ];
        if let Some(todo) = b.todo {
            texts.push((
                wrapped(&p, todo, sans(12.0), c.text2, width, 3, 16.0, 0.0),
                c.text2,
            ));
        }
        let column =
            texts.iter().map(|(g, _)| g.size().y).sum::<f32>() + 2.0 * (texts.len() - 1) as f32;
        let height = (column.max(if items > 0 { 34.0 } else { 0.0 }) + 20.0).round();
        let r = rect(LEFT, TOP, WIDTH, height);

        // Soft fill with a 12 px edge of 4 px checks, inside rounded corners.
        p.rect_filled(r, 16.0, t.soft);
        let checks = (0..(height / 4.0).ceil() as usize).flat_map(|y| {
            (0..3usize)
                .filter(move |x| (x + y) % 2 == 0)
                .map(move |x| (x, y))
        });
        let inside = p.with_clip_rect(rect(LEFT, TOP + 6.0, 12.0, height - 12.0));
        pixel::blocks(
            &inside,
            checks.map(|(x, y)| {
                let at = pos2(LEFT + x as f32 * 4.0, TOP + y as f32 * 4.0);
                (Rect::from_min_size(at, vec2(4.0, 4.0)), t.dot)
            }),
        );

        let mut y = TOP + (height - column) / 2.0;
        for (galley, ink) in texts {
            let step = galley.size().y + 2.0;
            p.galley(pos2(LEFT + 26.0, y), galley, ink);
            y += step;
        }

        let mut x = r.right() - 14.0 - right;
        let mid = r.center().y;
        if let (Some(help), Some(guide)) = (help, b.guide) {
            let r = rect(x, mid - 17.0, help, 34.0);
            let response = area(ui, r, "help", l.home_help_link());
            let words = text(
                &p,
                pos2(x, mid),
                Align2::LEFT_CENTER,
                l.home_help_link(),
                bold(11.0),
                t.text,
                0.0,
            );
            let tag = rect(
                words.right() + 6.0,
                mid - 9.0,
                r.right() - words.right() - 6.0,
                18.0,
            );
            p.rect_filled(tag, 5.0, rgba(0x000000, if c.light { 0.08 } else { 0.22 }));
            text(
                &p,
                tag.center(),
                Align2::CENTER_CENTER,
                website,
                bold(9.0),
                t.text,
                0.0,
            );
            if response.clicked() {
                let folder = match l {
                    Lang::En => "en",
                    Lang::Id => "id",
                    Lang::Zh => "zh",
                };
                ui.ctx()
                    .open_url(OpenUrl::new_tab(format!("{GUIDES}/{folder}/{guide}")));
            }
            x = r.right() + 8.0;
        }
        for (i, (item, w)) in b.buttons.iter().zip(widths).enumerate() {
            let r = rect(x, mid - 17.0, w, 34.0);
            let response = area(ui, r, ("banner", i), &item.label);
            paint::pill(
                &p,
                r,
                c,
                &item.label,
                bold(12.0),
                item.primary,
                response.hovered(),
            );
            if response.clicked() {
                *act = Some(item.act.clone());
            }
            x += w + 8.0;
        }
        height
    }

    /// The time and place card: the scene of the hour with its glass panel.
    fn place(&mut self, ui: &mut Ui, f: &Frame, card: Rect) {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();
        if self.scene.as_ref().is_none_or(|(t, _)| *t != f.time) {
            self.scene = Some((f.time, scene::scene(f.time)));
        }
        // The stepped corners, as the parts of the card a rectangle may cover.
        let steps = [
            (0.0, 8.0, 16.0),
            (8.0, 16.0, 8.0),
            (16.0, card.height() - 16.0, 0.0),
            (card.height() - 16.0, card.height() - 8.0, 8.0),
            (card.height() - 8.0, card.height(), 16.0),
        ]
        .map(|(y0, y1, inset)| {
            Rect::from_min_max(
                pos2(card.left() + inset, card.top() + y0),
                pos2(card.right() - inset, card.top() + y1),
            )
        });
        let cells = self.scene.iter().flat_map(|(_, cells)| cells);
        pixel::blocks(
            &p,
            cells.flat_map(|cell| {
                let (r, color) = cell.at(card.min, f.ms);
                steps
                    .iter()
                    .map(move |band| (band.intersect(r), color))
                    .filter(|(r, _)| r.is_positive())
            }),
        );

        // The panel grows with its words, up to 330 px. Its clock is the window's.
        let local = jiff::ZonedDateTime::now();
        let scene_name = match f.time {
            Time::Morning => l.home_scene_morning(),
            Time::Day => l.home_scene_day(),
            Time::Dusk => l.home_scene_dusk(),
            Time::Night => l.home_scene_night(),
        };
        let greeting = greet(l, f.time, &self.prefs.greeting_name);
        let clock = format!("{:02}:{:02}", local.hour(), local.minute());
        let stamp = l.home_local_time(scene_name, clock);
        let inner = 292.0;
        let stamp = wrapped(&p, &stamp, bold(10.0), c.text3, inner, 1, 14.0, 0.8);
        let greeting = wrapped(&p, &greeting, semibold(28.0), c.text, inner, 2, 34.0, -0.5);
        let crossing = format!("> {}", f.view.crossing());
        let crossing = wrapped(&p, &crossing, mono(11.0), c.text3, inner, 2, 16.0, 0.0);
        let place = (!self.prefs.city.trim().is_empty()).then(|| {
            let s = l.home_location(&self.prefs.city);
            wrapped(&p, &s, semibold(15.0), c.text, inner - 56.0, 1, 20.0, 0.0)
        });
        let flag_w = |code: &str| if code.is_empty() { 0.0 } else { 32.0 };
        let place_w = place.as_ref().map_or(0.0, |g| {
            24.0 + g.size().x + flag_w(&self.prefs.country_code)
        });
        let wide = stamp
            .size()
            .x
            .max(greeting.size().x)
            .max(crossing.size().x)
            .max(place_w);
        let tall = stamp.size().y
            + greeting.size().y
            + crossing.size().y
            + place.as_ref().map_or(0.0, |_| 30.0)
            + 16.0;
        let panel = rect(
            card.left() + 16.0,
            card.top() + 16.0,
            (wide + 38.0).ceil(),
            (tall + 32.0).ceil(),
        );
        let veil = if c.light {
            rgba(0xFFFFFF, 0.86)
        } else {
            // The board blurs the scene behind; a denser veil stands in.
            rgba(0x121212, 0.82)
        };
        notch(&p, panel, 12.0, veil);

        let x = panel.left() + 18.0;
        let mut y = panel.top() + 16.0;
        let mut put = |galley: std::sync::Arc<egui::Galley>, ink: Color32, gap: f32| {
            let h = galley.size().y;
            p.galley(pos2(x, y), galley, ink);
            y += h + gap;
            y
        };
        put(stamp, c.text3, 8.0);
        let after = put(greeting, c.text, 8.0);
        if let Some(place) = place {
            let mid = after + 12.0;
            pin(&p, pos2(x, mid - 8.0), c.accent_text);
            let w = place.size().x;
            p.galley(pos2(x + 24.0, mid - place.size().y / 2.0), place, c.text);
            let flag = rect(x + 32.0 + w, mid - 8.0, 24.0, 16.0);
            let code = &self.prefs.country_code;
            if flags::flag(&p, flag.min, 2.0, code) {
                let edge = Stroke::new(1.0, c.control_border);
                p.rect_stroke(flag, 0.0, edge, StrokeKind::Outside);
                ui.interact(flag, ui.scope_id().with("here"), Sense::hover())
                    .on_hover_text(country_name(l, code));
            }
            p.galley(pos2(x, mid + 20.0), crossing, c.text3);
        } else {
            p.galley(pos2(x, after), crossing, c.text3);
        }
    }

    /// The question before a hold is lifted, or the server sheet. Draw it last,
    /// over everything.
    pub fn overlay(&mut self, ui: &mut Ui, c: &Colors, view: &HomeView) -> Option<Do> {
        let lang = view.lang;
        if self.choosing {
            let pick = server_sheet::show(ui.ctx(), c, view)?;
            self.choosing = false;
            return match pick {
                Pick::Server(id) => Some(Do::MoveTo(id)),
                Pick::Close => None,
            };
        }
        if !self.confirm_release {
            return None;
        }
        let p = ui.painter().clone();
        let screen = rect(0.0, 0.0, 1024.0, 768.0);
        p.rect_filled(screen, 8.0, rgba(0x080808, 0.72));
        let veil = ui.interact(screen, ui.scope_id().with("veil"), Sense::click());

        let body = wrapped(
            &p,
            lang.dialog_release_warning(),
            sans(13.0),
            c.text2,
            424.0,
            4,
            19.0,
            0.0,
        );
        let height = 22.0 + 14.0 + 12.0 + 26.0 + 12.0 + body.size().y + 24.0 + 34.0 + 20.0;
        let r = rect(276.0, 168.0, 472.0, height);
        p.rect_filled(r, 28.0, c.surface);
        p.rect_stroke(r, 28.0, Stroke::new(1.0, c.divider), StrokeKind::Inside);
        ui.interact(r, ui.scope_id().with("box"), Sense::click());

        let x = r.left() + 24.0;
        let kicker = format!("> {}", lang.dialog_release_kicker());
        label(&p, x, r.top() + 29.0, &kicker, c.text3);
        line(
            &p,
            x,
            r.top() + 61.0,
            lang.dialog_release_title(),
            semibold(20.0),
            c.text,
            424.0,
        );
        p.galley(pos2(x, r.top() + 86.0), body, c.text2);

        let y = r.bottom() - 54.0;
        let mut right = r.right() - 24.0;
        let mut answer = None;
        for (i, (word, yes)) in [
            (lang.dialog_release_confirm(), true),
            (lang.dialog_cancel(), false),
        ]
        .into_iter()
        .enumerate()
        {
            let w = paint::pill_width(&p, word, bold(12.0), 16.0);
            let button = rect(right - w, y, w, 34.0);
            let response = area(ui, button, ("release", i), word);
            paint::pill(&p, button, c, word, bold(12.0), false, response.hovered());
            if response.clicked() {
                answer = Some(yes);
            }
            right -= w + 8.0;
        }
        line(
            &p,
            x,
            y + 17.0,
            lang.dialog_esc_foot(),
            mono(10.0),
            c.text3,
            right - x,
        );

        if veil.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Some(false);
        }
        if let Some(yes) = answer {
            self.confirm_release = false;
            return yes.then_some(Do::Release);
        }
        None
    }
}

pub(crate) fn greet(l: Lang, time: Time, name: &str) -> String {
    let named = !name.trim().is_empty();
    match (time, named) {
        (Time::Morning, true) => l.home_greet_morning(name),
        (Time::Morning, false) => l.home_greet_morning_plain().into(),
        (Time::Day, true) => l.home_greet_afternoon(name),
        (Time::Day, false) => l.home_greet_afternoon_plain().into(),
        (Time::Dusk, true) => l.home_greet_evening(name),
        (Time::Dusk, false) => l.home_greet_evening_plain().into(),
        (Time::Night, true) => l.home_greet_night(name),
        (Time::Night, false) => l.home_greet_night_plain().into(),
    }
}

/// The map pin of the board, 16 px.
fn pin(p: &Painter, at: Pos2, color: Color32) {
    let q = |x: f32, y: f32| at + vec2(x, y) * (16.0 / 24.0);
    let stroke = Stroke::new(1.4, color);
    let curve = |points: [Pos2; 4]| {
        CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke)
    };
    p.add(curve([
        q(4.0, 10.0),
        q(4.0, -0.7),
        q(20.0, -0.7),
        q(20.0, 10.0),
    ]));
    p.add(curve([
        q(20.0, 10.0),
        q(20.0, 15.0),
        q(14.0, 20.5),
        q(12.0, 22.0),
    ]));
    p.add(curve([
        q(12.0, 22.0),
        q(10.0, 20.5),
        q(4.0, 15.0),
        q(4.0, 10.0),
    ]));
    p.add(Shape::circle_stroke(q(12.0, 10.0), 2.0, stroke));
}

/// The connect card: the dial on its dotted strip, the state and the button.
fn hero(ui: &mut Ui, f: &Frame, card: Rect, act: &mut Option<Do>) {
    let c = f.c;
    let l = f.view.lang;
    let state = f.view.state;
    let t = tone(c, state);
    let spec = f.view.hero();
    let p = ui.painter().clone();
    let glow = Glow {
        at: (0.5, 0.26),
        reach: (340.0, 300.0),
        color: t.dot,
        alpha: if state == UiState::NoServer {
            0.04
        } else {
            0.11
        },
    };
    paint::notched_card(&p, card, 16.0, c, &[glow]);

    let shade = if c.light {
        rgba(0xFFFFFF, 0.49)
    } else {
        rgba(0x121212, 0.35)
    };
    // The strip under the dial follows the card's stepped top.
    let bands = [(0.0, 8.0, 16.0), (8.0, 8.0, 8.0), (16.0, 164.0, 0.0)].map(|(y, h, inset)| {
        let band = rect(card.left() + inset, card.top() + y, 332.0 - 2.0 * inset, h);
        (band, shade)
    });
    pixel::blocks(&p, bands);
    let dot = if c.light {
        rgba(0x000000, 0.07)
    } else {
        rgba(0xFFFFFF, 0.07)
    };
    paint::dots(
        &p,
        rect(card.left() + 8.0, card.top() + 8.0, 316.0, 168.0),
        dot,
    );

    let dial_at = pos2(card.left() + 82.0, card.top() + 6.0);
    let tap = rect(dial_at.x, dial_at.y, 168.0, 168.0);
    let response = area(ui, tap, "dial", &spec.cta);
    dial::paint(&p.with_clip_rect(card), dial_at, c, state, f.ms);
    if response.clicked() {
        *act = spec.act.clone();
    }
    p.rect_filled(
        rect(card.left(), card.top() + 180.0, 332.0, 2.0),
        0.0,
        t.dot,
    );

    let x = card.left() + 18.0;
    let width = 296.0;
    let top = card.top() + 182.0 + 14.0;
    // The badge with its square dot.
    let badge = wrapped(
        &p,
        &spec.badge,
        bold(10.0),
        t.text,
        width - 31.0,
        1,
        14.0,
        0.8,
    );
    let chip = rect(x, top, (badge.size().x + 33.0).round(), 22.0);
    notch(&p, chip, 4.0, t.soft);
    let dim = if pulses(state) { pulse(f.ms) } else { 1.0 };
    let square = rect(x + 9.0, top + 7.5, 7.0, 7.0);
    p.rect_filled(square, 0.0, t.dot.gamma_multiply(dim));
    p.galley(
        pos2(x + 24.0, top + 11.0 - badge.size().y / 2.0),
        badge,
        t.text,
    );

    line(
        &p,
        x,
        top + 41.0,
        &spec.title,
        semibold(20.0),
        c.text,
        width,
    );
    match f.view.active() {
        Some(server) => {
            let y = top + 68.0;
            let flag = rect(x, y - 8.0, 24.0, 16.0);
            let mut name_x = x;
            if flags::flag(&p, flag.min, 2.0, &server.country_code) {
                let edge = Stroke::new(1.0, c.control_border);
                p.rect_stroke(flag, 0.0, edge, StrokeKind::Outside);
                name_x += 32.0;
            }
            let name = match server.display_name.as_str() {
                "" => server.id.clone(),
                name => format!("{} · {name}", server.id),
            };
            line(
                &p,
                name_x,
                y,
                &name,
                semibold(13.0),
                c.text,
                x + width - name_x,
            );
        }
        None => {
            line(
                &p,
                x,
                top + 68.0,
                l.home_hero_no_server_hint(),
                mono(11.0),
                c.text2,
                width,
            );
        }
    }
    let second = format!("> {}", spec.line2);
    line(
        &p,
        x,
        top + 92.0,
        &second,
        mono(11.0),
        line_ink(c, state),
        width,
    );

    // The button and the hint beside it.
    let y = card.bottom() - 16.0 - 40.0;
    let words = paint::pill_width(&p, &spec.cta, bold(13.0), 0.0);
    let w = if spec.primary {
        words + 18.0 + 12.0 + 30.0 + 5.0
    } else {
        words + 36.0
    };
    let button = rect(x, y, w, 40.0);
    let response = area(ui, button, "cta", &spec.cta);
    if spec.primary {
        p.rect_filled(button, 20.0, c.text);
        text(
            &p,
            pos2(x + 18.0, y + 20.0),
            Align2::LEFT_CENTER,
            &spec.cta,
            bold(13.0),
            c.bg,
            0.0,
        );
        let at = pos2(button.right() - 20.0, y + 20.0);
        p.circle_filled(at, 15.0, c.accent);
        let arrow = Stroke::new(1.5, c.on_accent);
        p.line_segment([at + vec2(-4.5, 0.0), at + vec2(4.5, 0.0)], arrow);
        p.line_segment([at + vec2(0.0, -4.5), at + vec2(4.5, 0.0)], arrow);
        p.line_segment([at + vec2(0.0, 4.5), at + vec2(4.5, 0.0)], arrow);
    } else {
        paint::pill(
            &p,
            button,
            c,
            &spec.cta,
            bold(13.0),
            false,
            response.hovered(),
        );
    }
    if response.clicked() {
        *act = spec.act.clone();
    }
    let hint = if state == UiState::NoServer {
        l.home_tap_opens_servers()
    } else {
        l.home_tap_ghost()
    };
    let room = card.right() - 18.0 - button.right() - 10.0;
    let hint = wrapped(&p, hint, mono(10.0), c.text3, room, 1, 14.0, 0.0);
    let at = pos2(
        card.right() - 18.0 - hint.size().x,
        y + 20.0 - hint.size().y / 2.0,
    );
    p.galley(at, hint, c.text3);
}

/// The step line of the last minute, 72 x 24.
fn sparkline(p: &Painter, at: Pos2, values: &[f32], max: f32, color: Color32) {
    if values.len() < 2 || max <= 0.0 {
        return;
    }
    let values = &values[values.len().saturating_sub(60)..];
    let height = |v: f32| ((22.0 - v.clamp(0.0, max) / max * 20.0) / 2.0).round() * 2.0;
    let step = 72.0 / 59.0;
    let mut last = height(values[0]);
    let mut parts = Vec::new();
    for (i, &v) in values.iter().enumerate().skip(1) {
        let (x0, x1) = ((i - 1) as f32 * step, i as f32 * step);
        let next = height(v);
        parts.push((rect(at.x + x0, at.y + last - 1.0, x1 - x0, 2.0), color));
        if next != last {
            let (a, b) = (last.min(next), last.max(next));
            parts.push((
                rect(at.x + x1 - 1.0, at.y + a - 1.0, 2.0, b - a + 2.0),
                color,
            ));
        }
        last = next;
    }
    pixel::blocks(p, parts);
}

fn readouts(ui: &mut Ui, f: &Frame, top: f32) {
    let c = f.c;
    let p = ui.painter().clone();
    let state = f.view.state;
    // While the tunnel carries traffic each card glows from its own corner.
    use UiState::*;
    let live = matches!(state, Connected | Verifying | OnBackup | Switching);
    let glows = [
        ((0.0, 1.0), 120.0, c.accent_text, 0.11),
        ((0.82, 0.62), 110.0, c.accent_text, 0.15),
        ((0.82, 0.62), 110.0, c.text, 0.06),
        ((1.0, 0.0), 120.0, c.accent_text, 0.09),
    ];
    let keys = [c.text3, c.accent, c.text, c.text3];
    let w = (WIDTH - 36.0) / 4.0;
    let history = &f.view.snapshot.history;
    // The scale of the graph, as the Telemetry chart picks it.
    let peak = history.iter().fold(0.0f32, |m, s| m.max(s.0));
    let max = [10.0, 30.0, 100.0, 300.0]
        .into_iter()
        .find(|&v| v >= peak)
        .unwrap_or(300.0);

    for (i, r) in f.view.readouts().into_iter().enumerate() {
        let card = rect(LEFT + (w + 12.0) * i as f32, top, w, 84.0);
        let (at, ry, color, alpha) = glows[i];
        let glow = Glow {
            at,
            reach: (240.0, ry),
            color,
            alpha: if live { alpha } else { 0.0 },
        };
        paint::card(&p, card, c, f.edge, &[glow]);
        let Readout {
            label: name,
            value,
            unit,
            note,
            dim,
            spark,
        } = r;
        let x = card.left() + 14.0;
        p.rect_filled(rect(x, top + 17.0, 10.0, 2.0), 0.0, keys[i]);
        label(&p, x + 16.0, top + 18.0, name, c.text3);
        let ink = if dim { c.text3 } else { c.text };
        let shown = text(
            &p,
            pos2(x, top + 43.0),
            Align2::LEFT_CENTER,
            &value,
            bold(22.0),
            ink,
            -0.4,
        );
        if !unit.is_empty() {
            let at = pos2(shown.right() + 4.0, top + 46.0);
            text(&p, at, Align2::LEFT_CENTER, unit, mono(11.0), c.text3, 0.0);
        }
        if let Some(series) = spark {
            let (values, color): (Vec<f32>, _) = match series {
                Spark::Down => (history.iter().map(|s| s.0).collect(), c.accent),
                Spark::Up => (history.iter().map(|s| s.1).collect(), c.text),
            };
            sparkline(
                &p,
                pos2(card.right() - 14.0 - 72.0, top + 32.0),
                &values,
                max,
                color,
            );
        }
        line(&p, x, top + 66.0, &note, mono(10.0), c.text3, w - 28.0);
    }
}

/// A card title with its link on the right. True when the link was pressed.
fn card_title(
    ui: &mut Ui,
    c: &Colors,
    card: Rect,
    title: &str,
    link: &str,
    id: usize,
) -> (f32, bool) {
    let p = ui.painter().clone();
    let y = card.top() + 20.0;
    let shown = label(&p, card.left() + 16.0, y, &format!("> {title}"), c.text2);
    let right = pos2(card.right() - 16.0, y);
    let at = text(
        &p,
        right,
        Align2::RIGHT_CENTER,
        link,
        bold(11.0),
        c.accent_text,
        0.0,
    );
    let response = area(ui, at.expand(4.0), ("card", id), link);
    (shown.right(), response.clicked())
}

fn mini_chip(p: &Painter, c: &Colors, right: f32, y: f32, chip: &Chip, ms: u64) {
    let (bg, fg) = match chip.tone {
        ChipTone::Quiet => (c.surface2, c.text2),
        ChipTone::On => (c.accent, c.on_accent),
        ChipTone::Hold => (c.critical.dot, c.bg),
        ChipTone::Amber => (c.transition.dot, c.on_accent),
    };
    let w = paint::pill_width(p, &chip.label, bold(10.0), 7.0) + 4.0;
    let r = rect(right - w, y - 10.0, w, 20.0);
    let dim = if chip.pulse { pulse(ms) } else { 1.0 };
    notch(p, r, 4.0, bg.gamma_multiply(dim));
    text(
        p,
        r.center(),
        Align2::CENTER_CENTER,
        &chip.label,
        bold(10.0),
        fg,
        0.6,
    );
}

pub(crate) fn quota_colors(c: &Colors, tone: QuotaTone) -> (Color32, Color32, Color32) {
    match tone {
        QuotaTone::Ok => (c.connected.dot, c.connected.soft, c.text2),
        QuotaTone::Warn => (c.transition.dot, c.transition.soft, c.transition.text),
        QuotaTone::Crit => (c.critical.dot, c.critical.soft, c.critical.text),
    }
}

/// Twenty blocks, one for each twentieth of the cap.
fn meter(p: &Painter, at: Pos2, width: f32, color: impl Fn(usize) -> Color32) {
    let w = (width - 19.0 * 2.0) / 20.0;
    pixel::blocks(
        p,
        (0..20).map(|i| (rect(at.x + (w + 2.0) * i as f32, at.y, w, 12.0), color(i))),
    );
}

fn bottom_cards(ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Do>) {
    let c = f.c;
    let l = f.view.lang;
    let p = ui.painter().clone();
    let state = f.view.state;
    let no_server = state == UiState::NoServer;
    let month = f.view.month();
    let unit = (WIDTH - 24.0) / 3.15;
    let height = BOTTOM - top;
    let node = rect(LEFT, top, unit * 1.15, height);
    let fail = rect(node.right() + 12.0, top, unit, height);
    let quota = rect(fail.right() + 12.0, top, unit, height);

    // Each card glows on its own: the node with the sky, the failsafe blue or
    // red, the month in its tone and wider as it fills.
    let used = match month.used {
        Some(used) if month.cap > 0 && !no_server => {
            (used / f64::from(month.cap)).clamp(0.0, 1.0) as f32
        }
        _ => 0.0,
    };
    let live = matches!(
        state,
        UiState::Connected | UiState::Verifying | UiState::OnBackup | UiState::Switching
    );
    let node_glow = Glow {
        at: (0.12, 0.42),
        reach: (300.0, 200.0),
        color: sky(f.time),
        alpha: match (no_server, f.time) {
            (true, _) => 0.0,
            (_, Time::Night) => 0.18,
            _ => 0.12,
        },
    };
    let blocked = state == UiState::Blocked;
    let fail_glow = Glow {
        at: (0.96, 0.58),
        reach: (260.0, 170.0),
        color: if blocked {
            c.critical.dot
        } else {
            c.accent_text
        },
        alpha: if blocked { 0.13 } else { 0.10 },
    };
    let month_glow = Glow {
        at: (0.06, 0.62),
        reach: (200.0 + used * 400.0, 150.0),
        color: match month.tone {
            QuotaTone::Ok => c.accent_text,
            QuotaTone::Warn => c.transition.text,
            QuotaTone::Crit => c.critical.dot,
        },
        alpha: if no_server {
            0.0
        } else {
            ((if live { 0.26 } else { 0.16 }) + used * 0.4) * 0.3
        },
    };
    paint::card(&p, node, c, f.edge, &[node_glow]);
    paint::card(&p, fail, c, f.edge, &[fail_glow]);
    paint::card(&p, quota, c, f.edge, &[month_glow]);

    // Active node.
    let link = if no_server {
        l.home_node_link_add()
    } else {
        l.home_node_link_servers()
    };
    if card_title(ui, c, node, l.home_node_title(), link, 0).1 {
        *act = Some(Do::OpenServers);
    }
    node_body(&p.with_clip_rect(node.shrink(8.0)), f, node);

    // Failsafe.
    if card_title(
        ui,
        c,
        fail,
        l.home_failsafe_title(),
        l.home_failsafe_link(),
        1,
    )
    .1
    {
        *act = Some(Do::OpenSettings);
    }
    let failsafe = f.view.failsafe();
    let inside = p.with_clip_rect(fail.shrink(8.0));
    let (x, right) = (fail.left() + 16.0, fail.right() - 16.0);
    for (y, name, chip) in [
        (top + 50.0, l.home_kill_switch(), &failsafe.kill_switch),
        (
            top + 78.0,
            l.home_auto_reconnect(),
            &failsafe.auto_reconnect,
        ),
    ] {
        line(
            &inside,
            x,
            y,
            name,
            semibold(13.0),
            c.text,
            right - x - 80.0,
        );
        mini_chip(&inside, c, right, y, chip, f.ms);
    }
    let note = format!("> {}", failsafe.line);
    let note = wrapped(&inside, &note, mono(10.0), c.text3, right - x, 2, 15.0, 0.0);
    inside.galley(pos2(x, top + 96.0), note, c.text3);

    // This month.
    let (after, pressed) = card_title(ui, c, quota, l.home_quota_title(), l.home_quota_link(), 2);
    if pressed {
        *act = Some(Do::OpenTelemetry);
    }
    month_body(
        &p.with_clip_rect(quota.shrink(8.0)),
        f,
        quota,
        &month,
        after,
    );
}

fn node_body(p: &Painter, f: &Frame, card: Rect) {
    let c = f.c;
    let l = f.view.lang;
    let x = card.left() + 16.0;
    let top = card.top() + 38.0;
    let width = card.width() - 32.0;
    let Some(server) = f.view.active() else {
        // The empty slot: a checkered flag and what to do.
        let slot = Rect::from_min_max(
            pos2(x, top),
            pos2(card.right() - 16.0, card.bottom() - 12.0),
        );
        p.rect_filled(slot, 12.0, c.bg);
        paint::dots(p, slot.shrink(4.0), c.surface2);
        dashed(p, slot, c.control_border.gamma_multiply(0.6));
        let flag = rect(slot.left() + 12.0, slot.center().y - 12.0, 36.0, 24.0);
        p.rect_filled(flag, 0.0, c.surface);
        let checks = (0..8usize).flat_map(|y| (0..12usize).map(move |x| (x, y)));
        pixel::blocks(
            p,
            checks.filter(|(x, y)| (x + y) % 2 == 1).map(|(x, y)| {
                let at = flag.min + vec2(x as f32, y as f32) * 3.0;
                (Rect::from_min_size(at, vec2(3.0, 3.0)), c.divider)
            }),
        );
        let tx = flag.right() + 12.0;
        let room = slot.right() - tx - 8.0;
        line(
            p,
            tx,
            slot.center().y - 9.0,
            l.home_node_no_server_title(),
            semibold(14.0),
            c.text,
            room,
        );
        line(
            p,
            tx,
            slot.center().y + 10.0,
            l.home_node_no_server_sub(),
            mono(10.0),
            c.text3,
            room,
        );
        return;
    };
    let flag = rect(x, top + 6.0, 36.0, 24.0);
    let mut name_x = x;
    if flags::flag(p, flag.min, 3.0, &server.country_code) {
        let edge = Stroke::new(1.0, c.control_border);
        p.rect_stroke(flag, 0.0, edge, StrokeKind::Outside);
        name_x += 48.0;
    }
    let name = match server.display_name.as_str() {
        "" => server.id.as_str(),
        name => name,
    };
    let room = x + width - name_x;
    line(p, name_x, top + 9.0, name, semibold(15.0), c.text, room);
    let meta = [
        server.id.as_str(),
        &server.country_code.to_ascii_uppercase(),
        &server.address,
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    line(p, name_x, top + 28.0, &meta, mono(11.0), c.text2, room);
    let note = f.view.node_note();
    if !note.is_empty() {
        let note = format!("> {note}");
        let note = wrapped(p, &note, mono(10.0), c.text3, width, 2, 15.0, 0.0);
        p.galley(pos2(x, top + 46.0), note, c.text3);
    }
}

/// A 4 on, 3 off outline.
fn dashed(p: &Painter, r: Rect, color: Color32) {
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.0, color),
        4.0,
        3.0,
    ));
}

fn month_body(p: &Painter, f: &Frame, card: Rect, month: &Month, after_title: f32) {
    let c = f.c;
    let l = f.view.lang;
    let x = card.left() + 16.0;
    let top = card.top() + 38.0;
    let width = card.width() - 32.0;
    if f.view.state == UiState::NoServer {
        line(
            p,
            x,
            top + 10.0,
            l.home_quota_not_counting(),
            semibold(14.0),
            c.text2,
            width,
        );
        meter(p, pos2(x, top + 26.0), width, |_| c.surface2);
        for (i, s) in [l.home_quota_starts_after(), l.home_quota_cap_from_plan()]
            .into_iter()
            .enumerate()
        {
            let y = top + 52.0 + 15.0 * i as f32;
            line(p, x, y, &format!("> {s}"), mono(10.0), c.text3, width);
        }
        return;
    }
    let (fill, soft, ink) = quota_colors(c, month.tone);
    if let Some(chip) = &month.chip {
        let w = paint::pill_width(p, chip, bold(10.0), 6.0);
        let r = rect(after_title + 8.0, card.top() + 11.0, w, 18.0);
        notch(p, r, 4.0, soft);
        text(
            p,
            r.center(),
            Align2::CENTER_CENTER,
            chip,
            bold(10.0),
            ink,
            0.0,
        );
    }
    let used = month
        .used
        .map_or_else(|| "—".to_owned(), |u| format!("{u:.1}"));
    let number = if month.tone == QuotaTone::Ok {
        c.text
    } else {
        ink
    };
    // With a banner above, the card is short: the rows move closer together.
    let [number_y, meter_y, note_y, counted_y] = if card.height() < 150.0 {
        [10.0, 26.0, 46.0, 56.0]
    } else {
        [14.0, 34.0, 58.0, 68.0]
    };
    let shown = text(
        p,
        pos2(x, top + number_y),
        Align2::LEFT_CENTER,
        &used,
        bold(22.0),
        number,
        -0.4,
    );
    if month.cap > 0 {
        let at = pos2(shown.right() + 6.0, top + number_y + 3.0);
        text(
            p,
            at,
            Align2::LEFT_CENTER,
            &l.home_quota_of(month.cap),
            mono(11.0),
            c.text2,
            0.0,
        );
    }
    meter(p, pos2(x, top + meter_y), width, |i| {
        if i < month.filled {
            fill
        } else if i == month.filled && month.partial {
            fill.gamma_multiply(0.5)
        } else {
            soft
        }
    });
    let note_ink = if month.tone == QuotaTone::Ok {
        c.text3
    } else {
        ink
    };
    line(
        p,
        x,
        top + note_y,
        &format!("> {}", month.note),
        mono(10.0),
        note_ink,
        width,
    );
    let counted = format!("> {}", l.home_quota_counted());
    let rows = ((card.bottom() - 4.0 - top - counted_y) / 15.0).clamp(1.0, 2.0) as usize;
    let counted = wrapped(p, &counted, mono(10.0), c.text3, width, rows, 15.0, 0.0);
    p.galley(pos2(x, top + counted_y), counted, c.text3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Snapshot;
    use crate::fonts;
    use crate::theme::DARK;
    use charon_core::proto::Server;
    use egui::{Event, Modifiers, PointerButton};
    use jiff::tz::TimeZone;

    /// One frame of Home in the held state, with these pointer events.
    fn frame(ctx: &egui::Context, home: &mut Home, events: Vec<Event>) -> Option<Do> {
        let mut snapshot = Snapshot::default();
        snapshot.config.servers = vec![Server {
            id: "SRV-01".into(),
            ..Default::default()
        }];
        let input = egui::RawInput {
            screen_rect: Some(rect(0.0, 0.0, 1024.0, 768.0)),
            events,
            ..Default::default()
        };
        let mut act = None;
        let mut output = ctx.run_ui(input, |ui| {
            let frame = Frame {
                c: &DARK,
                view: HomeView {
                    lang: Lang::En,
                    snapshot: &snapshot,
                    state: UiState::Blocked,
                    now_ms: 0,
                    zone: TimeZone::UTC,
                },
                time: Time::Night,
                edge: Color32::WHITE,
                ms: 0,
            };
            let pressed = home.show(ui, &frame);
            let answered = home.overlay(ui, &DARK, &frame.view);
            act = act.take().or(pressed).or(answered);
        });
        // Nothing paints here, so the font textures are thrown away.
        output.textures_delta.clear();
        act
    }

    fn click(ctx: &egui::Context, home: &mut Home, x: f32, y: f32) -> Option<Do> {
        let at = pos2(x, y);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut act = None;
        for events in [
            vec![Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ] {
            act = frame(ctx, home, events).or(act);
        }
        act
    }

    #[test]
    fn a_hold_is_only_lifted_after_it_is_asked_twice() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let mut home = Home::default();
        frame(&ctx, &mut home, Vec::new());

        // "Release" in the banner asks first, and Cancel keeps the hold.
        assert_eq!(click(&ctx, &mut home, 945.0, 92.0), None);
        assert!(home.confirm_release);
        // Nothing under the question can be pressed.
        assert_eq!(click(&ctx, &mut home, 744.0, 468.0), None);
        assert!(!home.confirm_release);

        assert_eq!(click(&ctx, &mut home, 945.0, 92.0), None);
        assert_eq!(click(&ctx, &mut home, 700.0, 333.0), Some(Do::Release));
        assert!(!home.confirm_release);

        // The button of the connect card sends its command at once.
        assert_eq!(click(&ctx, &mut home, 744.0, 468.0), Some(Do::RetryNow));
    }
}
