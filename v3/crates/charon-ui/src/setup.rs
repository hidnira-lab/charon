//! The first run of the Setup board: welcome, the first server, the safety
//! switches, a name and a theme, then the first connect with its four checks.
//! The aside tells how far the crossing has come. Ported from v2
//! (`setup_screen.dart`).

use crate::client::Snapshot;
use crate::config_edit;
use crate::dial::{Eyes, big_ghost};
use crate::form::{self, Field};
use crate::home::greet;
use crate::home_view::country_name;
use crate::paint::{self, bold, mono, sans, semibold};
use crate::prefs::{Prefs, ThemeChoice};
use crate::server_dialogs::{self, AddForm};
use crate::server_form::{self, Import};
use crate::settings::guide;
use crate::setup_scene::{self, Scene};
use crate::setup_view::{Check, Mark, Mood, Phase, Step, checks, marks, mood, progress, stop};
use crate::shell::{area, notch, rect, text};
use crate::theme::{Colors, rgba};
use crate::tr::Lang;
use crate::{glass, pixel};
use charon_core::proto::{Config, FailureReason, Phase as Tunnel, Server, SessionEnd};
use eframe::egui::{
    self, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

/// The main column.
const X: f32 = 336.0;
const W: f32 = 652.0;
const FOOT: f32 = 698.0;
const TURN: f64 = 0.38;
const FERRY: f64 = 0.72;

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    pub snapshot: &'a Snapshot,
    pub edge: Color32,
    pub time: glass::Time,
    /// Sun or moon over the crossing.
    pub day: bool,
    pub ms: u64,
    /// Reduce effects: nothing slides.
    pub still: bool,
}

pub enum Act {
    /// Save what was chosen; then connect, or close the setup.
    Apply {
        connect: bool,
    },
    Cancel,
    /// Connected, and "Open Charon" was pressed.
    Done,
    Url(String),
}

/// One state change the window saw.
type Seen = Option<(i64, Tunnel, Tunnel)>;

pub struct Setup {
    step: Step,
    phase: Phase,
    add: AddForm,
    /// The server "Save server" chose.
    server: Option<Server>,
    /// The id of the server this setup already put in the Config, so a second
    /// try replaces it instead of adding another.
    added: Option<String>,
    kill: bool,
    auto: bool,
    boot: bool,
    my_name: String,
    city: String,
    /// Picked on "Make it yours"; `None` keeps the theme.
    dark: Option<bool>,
    /// When verifying began, in egui's seconds.
    started: f64,
    /// The last state change seen when "Connect" was pressed.
    mark: Seen,
    /// The ferry's progress before the last change, and when that was.
    from: f32,
    to: f32,
    moved_at: f64,
    turned_at: f64,
    back: bool,
}

impl Setup {
    pub fn new(config: &Config, at_sign_in: bool) -> Self {
        let rules = config.settings.clone().unwrap_or_default();
        // Settings nobody has saved yet start safe.
        let fresh = config.version == 0;
        Self {
            step: Step::Welcome,
            phase: Phase::Ready,
            add: AddForm::default(),
            server: None,
            added: None,
            kill: fresh || rules.kill_switch,
            auto: fresh || rules.auto_reconnect,
            boot: at_sign_in,
            my_name: String::new(),
            city: String::new(),
            dark: None,
            started: 0.0,
            mark: None,
            from: 0.0,
            to: 0.0,
            moved_at: -FERRY,
            turned_at: -TURN,
            back: false,
        }
    }

    /// For screenshots: opens on a later step.
    pub fn at(mut self, step: Step) -> Self {
        self.step = step;
        self.to = progress(step, self.phase);
        self.from = self.to;
        self
    }

    pub fn boot(&self) -> bool {
        self.boot
    }

    /// The Config with what was chosen in it.
    pub fn apply(&mut self, config: &Config) -> Config {
        let mut next = config.clone();
        if let Some(server) = &self.server {
            if self.added.as_ref() == Some(&server.id) {
                config_edit::update_server(&mut next, server.clone());
            } else if config_edit::add_server(&mut next, server.clone()) {
                self.added = Some(server.id.clone());
            }
            next.chosen_server_id = server.id.clone();
        }
        let rules = next.settings.get_or_insert_default();
        rules.kill_switch = self.kill;
        rules.auto_reconnect = self.auto;
        if config.version == 0 {
            rules.allow_local_network = true;
        }
        next
    }

    /// The window's settings with the name, city and theme of step 3.
    pub fn prefs(&self, base: &Prefs) -> Prefs {
        let mut next = base.clone();
        let name = self.my_name.trim();
        if !name.is_empty() {
            next.greeting_name = name.chars().take(80).collect();
        }
        let city = self.city.trim();
        if !city.is_empty() {
            next.detect_city = false;
            next.city = city.chars().take(80).collect();
            next.country_code.clear();
        }
        if let Some(dark) = self.dark {
            next.theme = if dark {
                ThemeChoice::Dark
            } else {
                ThemeChoice::Light
            };
        }
        next
    }

    /// "Connect" went to the service.
    pub fn verifying(&mut self, snapshot: &Snapshot, now: f64) {
        self.mark = snapshot.events.back().copied();
        self.started = now;
        self.turn(Step::Connect, Phase::Verifying, now);
    }

    /// Reads how the first connect ended.
    fn follow(&mut self, s: &Snapshot, now: f64) {
        if self.phase != Phase::Verifying {
            return;
        }
        if s.status.phase() == Tunnel::Up {
            self.turn(Step::Connect, Phase::Connected, now);
            return;
        }
        // Only a change made since the press says anything about this try.
        let last = s.events.back().copied();
        if s.status.phase() == Tunnel::Idle
            && s.status.last_end() == SessionEnd::CouldNotReach
            && last != self.mark
            && last.is_some_and(|e| e.2 == Tunnel::Idle)
        {
            self.turn(Step::Connect, Phase::Unreachable, now);
        }
    }

    fn turn(&mut self, step: Step, phase: Phase, now: f64) {
        self.back = step < self.step;
        self.turned_at = now;
        self.step = step;
        self.phase = phase;
        self.from = self.to;
        self.to = progress(step, phase);
        self.moved_at = now;
    }

    /// The servers a pasted link is checked against: all but the one this setup
    /// added itself.
    fn others(&self, config: &Config) -> Vec<Server> {
        config
            .servers
            .iter()
            .filter(|s| self.added.as_ref() != Some(&s.id))
            .cloned()
            .collect()
    }

    fn read(&self, others: &[Server]) -> Import {
        let typed = if self.add.json {
            &self.add.config
        } else {
            &self.add.link
        };
        server_form::read(typed, self.add.json, others)
    }

    /// The server as "Save server" keeps it: the typed name, or the country's.
    fn read_server(&self, l: Lang, others: &[Server]) -> Option<Server> {
        let Import::Read {
            mut server,
            duplicate_of: None,
        } = self.read(others)
        else {
            return None;
        };
        let typed = if self.add.name_touched {
            &self.add.name
        } else {
            &server.display_name
        };
        let typed = if *typed == server.address { "" } else { typed };
        server.display_name =
            server_dialogs::name_or_default(typed, &server.country_code, &server.address, l);
        Some(*server)
    }

    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let now = ui.input(|i| i.time);
        self.follow(f.snapshot, now);
        let turning = !f.still && now - self.turned_at < TURN;
        if turning || now - self.moved_at < FERRY {
            ui.request_repaint();
        }
        let aside = self.aside(ui, f, now);
        // A step slides in from the side it comes from.
        let t = if f.still {
            1.0
        } else {
            ((now - self.turned_at) / TURN).clamp(0.0, 1.0) as f32
        };
        let eased = 1.0 - (1.0 - t).powi(3);
        let x = X + (1.0 - eased) * if self.back { -28.0 } else { 28.0 };
        let l = f.lang;
        let n = |n: u8, name: &str| l.stp_kicker(n, 4, name);
        let (kick, title, lead) = match self.step {
            Step::Welcome => (
                l.stp_kicker_welcome().to_owned(),
                l.stp_title_welcome(),
                l.stp_lead_welcome(),
            ),
            Step::Server => (
                n(1, l.stp_kick_server()),
                l.stp_title_server(),
                l.stp_lead_server(),
            ),
            Step::Safety => (
                n(2, l.stp_kick_safety()),
                l.stp_title_safety(),
                l.stp_lead_safety(),
            ),
            Step::Yours => (n(3, l.stp_optional()), l.stp_step3(), l.stp_lead_yours()),
            Step::Connect if self.phase == Phase::Connected => (
                l.stp_kicker_done().to_owned(),
                l.stp_title_ready(),
                l.stp_lead_ready(),
            ),
            Step::Connect => (
                n(4, l.stp_kick_connect()),
                l.stp_title_connect(),
                l.stp_lead_connect(),
            ),
        };
        let body = ui.scope(|ui| {
            ui.multiply_opacity(0.2 + 0.8 * eased);
            let p = ui.painter().clone();
            let kick = format!("> {kick}");
            text(
                &p,
                pos2(x, 73.0),
                Align2::LEFT_CENTER,
                &kick,
                bold(10.0),
                f.c.text3,
                0.8,
            );
            let title_font = semibold(28.0);
            text(
                &p,
                pos2(x, 102.0),
                Align2::LEFT_CENTER,
                title,
                title_font,
                f.c.text,
                -0.56,
            );
            let below = para(&p, x, 126.0, 560.0, lead, sans(14.0), f.c.text2, 3, 21.0);
            let top = below + 16.0;
            match self.step {
                Step::Welcome => self.welcome(ui, f, x, top, now),
                Step::Server => self.server_step(ui, f, x, top, now),
                Step::Safety => self.safety(ui, f, x, top, now),
                Step::Yours => self.yours(ui, f, x, top, now),
                Step::Connect => self.connect(ui, f, x, top, now),
            }
        });
        body.inner.or(aside)
    }

    fn aside(&mut self, ui: &mut Ui, f: &Frame, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let side = rect(0.0, 36.0, 300.0, 732.0);
        p.rect_filled(side, 0.0, c.bg.gamma_multiply(0.45));
        p.vline(
            299.5,
            side.y_range(),
            Stroke::new(1.0, c.divider.gamma_multiply(0.5)),
        );

        let others = self.others(&f.snapshot.config);
        let read = (self.step == Step::Server).then(|| self.read(&others));
        let wrong = matches!(read, Some(Import::Refused(_)));
        let code = self
            .server
            .as_ref()
            .map_or_else(|| "SRV-01".to_owned(), |s| s.id.clone());
        let step_tag = |n: u8| l.stp_bubble_step(n);
        let (tag, words) = match self.step {
            Step::Welcome => (
                l.stp_bubble_hello().to_owned(),
                l.stp_bub_welcome().to_owned(),
            ),
            Step::Server if wrong => (step_tag(1), l.stp_bub_server_error().to_owned()),
            Step::Server => (step_tag(1), l.stp_bub_server().to_owned()),
            Step::Safety => (step_tag(2), l.stp_bub_safety().to_owned()),
            Step::Yours => (step_tag(3), l.stp_bub_yours().to_owned()),
            Step::Connect => match self.phase {
                Phase::Ready => (step_tag(4), l.stp_bub_ready().to_owned()),
                Phase::Verifying => (step_tag(4), l.stp_bub_verifying().to_owned()),
                Phase::Connected => (
                    l.stp_bubble_all_set().to_owned(),
                    l.stp_bub_connected().to_owned(),
                ),
                Phase::Unreachable => (step_tag(4), l.stp_bub_unreachable(&code)),
            },
        };
        let body = paint::wrapped(&p, &words, sans(13.0), c.bg, 236.0, 4, 18.0, 0.0);
        let bubble = rect(20.0, 56.0, 260.0, body.size().y + 38.0);
        notch(&p, bubble, 8.0, c.text);
        let at = pos2(32.0, bubble.top() + 16.0);
        let tag = format!("> {tag}");
        let dim = c.bg.gamma_multiply(0.6);
        text(&p, at, Align2::LEFT_CENTER, &tag, bold(10.0), dim, 0.8);
        p.galley(pos2(32.0, bubble.top() + 27.0), body, c.bg);

        let scene_at = pos2(20.0, bubble.bottom() + 12.0);
        let done = stop(self.step, self.phase) >= 5;
        let stuck = self.step == Step::Connect && self.phase == Phase::Unreachable;
        let lights = if stuck {
            c.transition.dot
        } else if done {
            c.accent
        } else {
            rgba(0x4A4A4A, 1.0)
        };
        let crossing = if f.still {
            1.0
        } else {
            ((now - self.moved_at) / FERRY).clamp(0.0, 1.0) as f32
        };
        setup_scene::paint(
            &p,
            scene_at,
            &Scene {
                day: f.day,
                mood: mood(self.step, self.phase, wrong),
                from: self.from,
                to: self.to,
                crossing,
                lights,
                blink: stuck || done,
                ms: f.ms,
            },
        );
        // The stepped corners of the picture.
        let scene = Rect::from_min_size(scene_at, vec2(260.0, 190.0));
        for (x, sx) in [(scene.left(), 1.0), (scene.right(), -1.0)] {
            for (y, sy) in [(scene.top(), 1.0), (scene.bottom(), -1.0)] {
                for (w, from, h) in [(8.0, 0.0, 4.0), (4.0, 4.0, 4.0)] {
                    let a = pos2(x, y + sy * from);
                    let b = pos2(x + sx * w, y + sy * (from + h));
                    p.rect_filled(Rect::from_two_pos(a, b), 0.0, c.bg);
                }
            }
        }

        let y = scene.bottom() + 12.0;
        let pct = (progress(self.step, self.phase) * 100.0).round() as u32;
        let (middle, ink) = if stuck {
            (l.stp_stuck().to_owned(), c.transition.text)
        } else if done {
            (l.stp_arrived().to_owned(), c.accent_text)
        } else {
            (l.stp_across(pct), c.text3)
        };
        let row = |at: f32, y: f32, anchor, s: &str, ink| {
            text(&p, pos2(at, y), anchor, s, bold(9.0), ink, 0.7);
        };
        let width =
            |s: &str| paint::pill_width(&p, s, bold(9.0), 0.0) + 0.7 * s.chars().count() as f32;
        let (here, there) = (l.stp_scene_this(), l.stp_scene_server());
        row(20.0, y, Align2::LEFT_CENTER, here, c.text3);
        row(280.0, y, Align2::RIGHT_CENTER, there, c.text3);
        // The middle word takes its own line when the three do not fit in one.
        let (from, to) = (20.0 + width(here), 280.0 - width(there));
        let y = if width(&middle) + 12.0 <= to - from {
            row((from + to) / 2.0, y, Align2::CENTER_CENTER, &middle, ink);
            y
        } else {
            row(150.0, y + 13.0, Align2::CENTER_CENTER, &middle, ink);
            y + 13.0
        };

        let at_stop = stop(self.step, self.phase);
        let labels = [l.stp_step1(), l.stp_step2(), l.stp_step3(), l.stp_step4()];
        let mut y = y + 18.0;
        for (i, (mark, label)) in marks(at_stop).into_iter().zip(labels).enumerate() {
            let r = rect(20.0, y, 260.0, 38.0);
            let current = mark == Mark::Current;
            if current {
                p.rect_filled(r, 10.0, c.surface);
            }
            let tick = rect(30.0, r.center().y - 10.0, 20.0, 20.0);
            if mark == Mark::Done {
                p.rect_filled(tick, 0.0, c.accent);
                pixel::icon(&p, tick.shrink(3.0), pixel::CHECK, c.on_accent);
            } else {
                let edge = if current { c.text } else { c.divider };
                p.rect_stroke(tick, 0.0, Stroke::new(2.0, edge), StrokeKind::Inside);
            }
            let number = format!("0{}", i + 1);
            let at = pos2(60.0, r.center().y);
            text(
                &p,
                at,
                Align2::LEFT_CENTER,
                &number,
                bold(10.0),
                c.control_border,
                0.0,
            );
            let font = if current { semibold(13.0) } else { sans(13.0) };
            let ink = if mark == Mark::Todo { c.text3 } else { c.text };
            paint::line(&p, 82.0, r.center().y, label, font, ink, 130.0);
            if i == 2 {
                let at = pos2(270.0, r.center().y);
                let word = l.stp_optional();
                text(
                    &p,
                    at,
                    Align2::RIGHT_CENTER,
                    word,
                    bold(9.0),
                    c.control_border,
                    0.7,
                );
            }
            y += 40.0;
        }

        let (help, file) = match (self.step, self.phase) {
            (Step::Welcome, _) => (l.stp_help_welcome(), "a1-getting-started.md"),
            (Step::Server, _) if wrong => (l.stp_help_error(), "a4-reality-keys-and-sni.md"),
            (Step::Server, _) if self.add.json => (l.stp_help_paste(), "a3-server-setup.md"),
            (Step::Server, _) => (l.stp_help_link(), "a3-server-setup.md"),
            (Step::Safety, _) => (l.stp_help_safety(), "a7-kill-switch-and-boot.md"),
            (Step::Yours, _) => (l.stp_help_yours(), "index.md"),
            (Step::Connect, Phase::Connected) => (l.stp_help_connected(), "a1-getting-started.md"),
            (Step::Connect, Phase::Unreachable) => {
                (l.stp_help_unreachable(), "a5-could-not-reach.md")
            }
            (Step::Connect, _) => (l.stp_help_connect(), "b10-troubleshooting.md"),
        };
        let mut act = None;
        let card = rect(20.0, 654.0, 260.0, 62.0);
        let response = area(ui, card, "setup-help", help);
        p.rect_filled(card, 14.0, c.raised);
        paint::dots(&p, card.shrink(4.0), c.surface2);
        let edge = if response.hovered() {
            c.control_border
        } else {
            c.divider
        };
        p.rect_stroke(card, 14.0, Stroke::new(1.0, edge), StrokeKind::Inside);
        let tile = rect(32.0, card.center().y - 16.0, 32.0, 32.0);
        p.rect_filled(tile, 9.0, c.surface2);
        pixel::icon(&p, tile.shrink(6.0), pixel::BOOK, c.accent_text);
        let at = pos2(76.0, card.top() + 16.0);
        let word = l.stp_help_label();
        text(&p, at, Align2::LEFT_CENTER, word, bold(9.0), c.text3, 0.7);
        let rows = paint::wrapped(&p, help, semibold(12.0), c.text, 166.0, 2, 15.0, 0.0);
        p.galley(pos2(76.0, card.top() + 25.0), rows, c.text);
        let ext = rect(254.0, card.center().y - 7.0, 14.0, 14.0);
        pixel::icon(&p, ext, pixel::EXT, c.accent_text);
        if response.clicked() {
            act = Some(Act::Url(guide(l, file)));
        }

        let words = match at_stop {
            0 => l.stp_progress_start().to_owned(),
            5 => l.stp_progress_done().to_owned(),
            n => l.stp_progress_step(n),
        };
        let words = format!("> {words}");
        let at = pos2(20.0, 740.0);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            &words,
            mono(10.0),
            c.text3,
            0.0,
        );
        if !done && self.step != Step::Connect && link(ui, c, 280.0, 740.0, l.stp_skip_setup()) {
            self.turn(Step::Connect, Phase::Ready, now);
        }
        act
    }

    fn welcome(&mut self, ui: &mut Ui, f: &Frame, x: f32, top: f32, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let mut act = None;

        let intro = Rect::from_min_max(pos2(x, top), pos2(x + 342.0, 618.0));
        let button = l.stp_intro_button();
        let response = area(ui, intro, "intro", button);
        paint::card(&p, intro, c, f.edge, &[]);
        let edge = Stroke::new(2.0, c.accent);
        p.rect_stroke(intro, 16.0, edge, StrokeKind::Inside);
        let left = x + 16.0;
        let tag = l.stp_intro_tag();
        let w = paint::pill_width(&p, tag, bold(10.0), 8.0) + 20.0;
        let pill = rect(left, top + 16.0, w, 22.0);
        p.rect_filled(pill, 6.0, c.connected.soft);
        let at = rect(left + 8.0, pill.center().y - 7.0, 14.0, 14.0);
        pixel::icon(&p, at, pixel::BOOK, c.connected.text);
        let at = pos2(left + 28.0, pill.center().y);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            tag,
            bold(10.0),
            c.connected.text,
            0.0,
        );
        let ext = rect(intro.right() - 32.0, top + 19.0, 16.0, 16.0);
        pixel::icon(&p, ext, pixel::EXT, c.accent_text);
        let title = l.stp_intro_title();
        let mut y = para(
            &p,
            left,
            top + 48.0,
            310.0,
            title,
            semibold(18.0),
            c.text,
            2,
            23.0,
        );
        y += 10.0;
        let items = [
            l.stp_intro1(),
            l.stp_intro2(),
            l.stp_intro3(),
            l.stp_intro4(),
        ];
        for (i, item) in items.into_iter().enumerate() {
            let number = format!("0{}", i + 1);
            let at = pos2(left, y + 9.0);
            text(
                &p,
                at,
                Align2::LEFT_CENTER,
                &number,
                bold(10.0),
                c.accent_text,
                0.0,
            );
            y = para(&p, left + 26.0, y, 284.0, item, sans(13.0), c.text, 2, 18.0) + 6.0;
        }
        let note = format!("> {}", l.stp_intro_note());
        let note = paint::wrapped(&p, &note, mono(10.0), c.text3, 310.0, 2, 14.0, 0.0);
        let note_top = intro.bottom() - 14.0 - note.size().y;
        p.galley(pos2(left, note_top), note, c.text3);
        let outline = rect(left, note_top - 48.0, 310.0, 40.0);
        let stroke = Stroke::new(1.0, c.accent);
        p.rect_stroke(outline, 20.0, stroke, StrokeKind::Inside);
        if response.hovered() {
            p.rect_filled(outline, 20.0, c.connected.soft);
        }
        let at = pos2(outline.left() + 16.0, outline.center().y);
        text(&p, at, Align2::LEFT_CENTER, button, bold(12.0), c.text, 0.0);
        let at = rect(outline.right() - 30.0, outline.center().y - 7.0, 14.0, 14.0);
        pixel::icon(&p, at, pixel::EXT, c.accent_text);
        if response.clicked() {
            act = Some(Act::Url(guide(l, "index.md")));
        }

        let needs = Rect::from_min_max(pos2(intro.right() + 12.0, top), pos2(x + W, 618.0));
        paint::card(&p, needs, c, f.edge, &[]);
        let left = needs.left() + 16.0;
        let head = format!("> {}", l.stp_needs_title());
        let at = pos2(left, top + 24.0);
        text(&p, at, Align2::LEFT_CENTER, &head, bold(10.0), c.text2, 0.8);
        let room = needs.width() - 58.0;
        let mut y = top + 42.0;
        for (i, (what, how)) in [
            (l.stp_need1(), l.stp_need1d()),
            (l.stp_need2(), l.stp_need2d()),
            (l.stp_need3(), l.stp_need3d()),
            (l.stp_need4(), l.stp_need4d()),
        ]
        .into_iter()
        .enumerate()
        {
            // The last one can be done without.
            let edge = if i < 3 { c.control_border } else { c.divider };
            let tick = rect(left, y + 2.0, 14.0, 14.0);
            p.rect_stroke(tick, 0.0, Stroke::new(2.0, edge), StrokeKind::Inside);
            y = para(
                &p,
                left + 26.0,
                y,
                room,
                what,
                semibold(13.0),
                c.text,
                2,
                17.0,
            );
            y = para(
                &p,
                left + 26.0,
                y + 1.0,
                room,
                how,
                mono(10.0),
                c.text3,
                3,
                14.0,
            ) + 10.0;
        }
        let foot = l.stp_needs_foot();
        let galley = paint::wrapped(
            &p,
            foot,
            sans(12.0),
            c.text2,
            needs.width() - 32.0,
            3,
            16.0,
            0.0,
        );
        let at = needs.bottom() - 14.0 - galley.size().y;
        p.hline(
            left..=needs.right() - 16.0,
            at - 8.0,
            Stroke::new(1.0, c.divider),
        );
        p.galley(pos2(left, at), galley, c.text2);

        let why = rect(x, 630.0, W, 52.0);
        paint::card(&p, why, c, c.surface2, &[]);
        let at = rect(x + 14.0, why.center().y - 8.0, 16.0, 16.0);
        pixel::icon(&p, at, pixel::SHIELD, c.text3);
        let mut job = LayoutJob::default();
        job.wrap.max_width = W - 54.0;
        job.wrap.max_rows = 2;
        let span = |font: FontId, color: Color32| TextFormat {
            font_id: font,
            color,
            line_height: Some(16.0),
            ..Default::default()
        };
        job.append(l.stp_service_why(), 0.0, span(semibold(12.0), c.text));
        let rest = format!(" {}", l.stp_service_why_text());
        job.append(&rest, 0.0, span(sans(12.0), c.text2));
        let galley = p.layout_job(job);
        let at = pos2(x + 40.0, why.center().y - galley.size().y / 2.0);
        p.galley(at, galley, c.text2);

        let (go, w) = button_at(
            ui,
            c,
            x,
            l.stp_get_started(),
            Some(pixel::ARROW),
            true,
            true,
        );
        if go {
            self.turn(Step::Server, Phase::Ready, now);
        }
        // Restoring from sync comes with the sync page.
        button_at(ui, c, x + w + 14.0, l.stp_already_use(), None, false, false);
        act
    }

    fn server_step(&mut self, ui: &mut Ui, f: &Frame, x: f32, top: f32, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let each = (W - 20.0) / 3.0;
        let json = self.add.json;
        let ways = [
            (l.stp_way_link(), l.stp_way_link_d(), pixel::LINK),
            (l.stp_way_paste(), l.stp_way_paste_d(), pixel::CLIPBOARD),
            (l.stp_way_restore(), l.stp_way_restore_d(), pixel::DOWNLOAD),
        ];
        for (i, (title, words, icon)) in ways.into_iter().enumerate() {
            let r = rect(x + i as f32 * (each + 10.0), top, each, 104.0);
            let picked = i == usize::from(json);
            let off = i == 2;
            let dim = if off { 0.45 } else { 1.0 };
            let response = (!off).then(|| area(ui, r, ("way", i), title));
            if off {
                form::off_button(ui, r, ("way", i), title);
            }
            if picked {
                p.rect_filled(r, 14.0, c.bg);
            } else if response.as_ref().is_some_and(|r| r.hovered()) {
                p.rect_filled(r, 14.0, c.surface2);
            }
            let (width, edge) = if picked {
                (2.0, c.text)
            } else {
                (1.0, c.divider.gamma_multiply(dim))
            };
            p.rect_stroke(r, 14.0, Stroke::new(width, edge), StrokeKind::Inside);
            let tile = rect(r.left() + 12.0, r.top() + 12.0, 32.0, 32.0);
            p.rect_filled(tile, 9.0, c.surface2);
            let ink = if picked { c.accent_text } else { c.text2 };
            pixel::icon(&p, tile.shrink(6.0), icon, ink.gamma_multiply(dim));
            let at = r.left() + 12.0;
            paint::line(
                &p,
                at,
                r.top() + 58.0,
                title,
                semibold(13.0),
                c.text.gamma_multiply(dim),
                each - 24.0,
            );
            let ink = c.text3.gamma_multiply(dim);
            para(
                &p,
                at,
                r.top() + 70.0,
                each - 24.0,
                words,
                mono(10.0),
                ink,
                2,
                14.0,
            );
            if response.is_some_and(|r| r.clicked()) {
                self.add.json = i == 1;
                self.add.focused = false;
            }
        }

        let others = self.others(&f.snapshot.config);
        let space = Rect::from_min_max(pos2(x, top + 116.0), pos2(x + W, FOOT - 12.0));
        let mut duplicate = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    let read = self.read(&others);
                    if self.add.json {
                        server_dialogs::json_editor(ui, c, l, &mut self.add, &read);
                    } else {
                        server_dialogs::link_row(ui, c, l, &mut self.add, &read);
                    }
                    // The text may have just changed.
                    match self.read(&others) {
                        Import::Empty => {
                            if self.add.json {
                                let needs = format!("> {}", l.stp_paste_needs());
                                form::words(ui, &needs, mono(10.0), c.text3);
                            }
                        }
                        Import::Refused(e) => {
                            let (what, help) = server_dialogs::error_lines(l, self.add.json, &e);
                            form::warning(ui, c, &what);
                            if let Some(help) = help {
                                form::words(ui, &format!("> {help}"), mono(11.0), c.text3);
                            }
                        }
                        Import::Read {
                            duplicate_of: Some(dup),
                            ..
                        } => duplicate = Some(*dup),
                        Import::Read { server, .. } => {
                            server_dialogs::preview(ui, c, l, &mut self.add, &server, &others);
                        }
                    }
                    if let Some(dup) = &duplicate {
                        form::warning(ui, c, &l.dlg_add_dup_title(&dup.id, &dup.display_name));
                    }
                });
        });

        let (back, w) = button_at(ui, c, x, l.stp_back(), None, false, true);
        if back {
            self.turn(Step::Welcome, Phase::Ready, now);
        }
        let found = self.read_server(l, &others);
        let save = l.stp_save_server();
        let (go, _) = button_at(
            ui,
            c,
            x + w + 14.0,
            save,
            Some(pixel::ARROW),
            true,
            found.is_some(),
        );
        if go && let Some(server) = found {
            self.server = Some(server);
            self.turn(Step::Safety, Phase::Ready, now);
        }
        if link(ui, c, x + W, FOOT + 24.0, l.stp_add_later()) {
            self.turn(Step::Safety, Phase::Ready, now);
        }
        None
    }

    fn safety(&mut self, ui: &mut Ui, f: &Frame, x: f32, top: f32, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let card = rect(x, top, W, 250.0);
        paint::card(&p, card, c, f.edge, &[]);
        let rows = [
            (
                pixel::SHIELD,
                l.stp_kill_switch(),
                l.stp_kill_desc(),
                l.stp_kill_on(),
                l.stp_kill_off(),
                &mut self.kill,
            ),
            (
                pixel::RELOAD,
                l.stp_auto_reconnect(),
                l.stp_auto_desc(),
                l.stp_auto_on(),
                l.stp_auto_off(),
                &mut self.auto,
            ),
            (
                pixel::POWER,
                l.stp_launch(),
                l.stp_launch_desc(),
                l.stp_launch_on(),
                l.stp_launch_off(),
                &mut self.boot,
            ),
        ];
        for (i, (icon, title, words, on_word, off_word, on)) in rows.into_iter().enumerate() {
            let y = top + 6.0 + i as f32 * 80.0;
            if i > 0 {
                p.hline(x + 16.0..=x + W - 16.0, y, Stroke::new(1.0, c.divider));
            }
            let tile = rect(x + 16.0, y + 12.0, 32.0, 32.0);
            p.rect_filled(tile, 9.0, c.surface2);
            let ink = if *on { c.accent_text } else { c.text2 };
            pixel::icon(&p, tile.shrink(6.0), icon, ink);
            let left = x + 60.0;
            let room = W - 60.0 - 76.0;
            paint::line(&p, left, y + 20.0, title, semibold(14.0), c.text, room);
            let end = para(
                &p,
                left,
                y + 31.0,
                room,
                words,
                sans(12.0),
                c.text2,
                2,
                16.0,
            );
            let (word, ink) = if *on {
                (on_word, c.accent_text)
            } else {
                (off_word, c.text3)
            };
            p.rect_filled(rect(left, end + 6.0, 6.0, 6.0), 0.0, ink);
            let word = format!("> {word}");
            paint::line(
                &p,
                left + 12.0,
                end + 9.0,
                &word,
                mono(11.0),
                ink,
                room - 12.0,
            );
            let r = rect(x + W - 60.0, y + 14.0, 44.0, 24.0);
            if form::switch(ui, c, r, title, *on) {
                *on = !*on;
            }
        }

        let drop = rect(x, card.bottom() + 12.0, W, 106.0);
        paint::card(&p, drop, c, c.surface2, &[]);
        let head = format!("> {}", l.stp_drop_title());
        let at = pos2(x + 14.0, drop.top() + 18.0);
        text(&p, at, Align2::LEFT_CENTER, &head, bold(10.0), c.text2, 0.8);
        let chips = [
            (l.stp_drop(), l.stp_drop_lost(), c.surface2, c.text2, 10.0),
            (
                l.stp_retry(),
                l.stp_retry_v(),
                c.transition.soft,
                c.transition.text,
                12.0,
            ),
            (
                l.stp_next(),
                l.stp_next_v(),
                c.connected.soft,
                c.connected.text,
                14.0,
            ),
            (l.stp_else(), l.stp_else_v(), c.surface2, c.text2, 15.0),
        ];
        // Three arrows of 24 between the chips.
        let unit = (W - 28.0 - 72.0) / 51.0;
        let mut left = x + 14.0;
        for (i, (title, words, ground, ink, flex)) in chips.into_iter().enumerate() {
            let r = rect(left, drop.top() + 34.0, flex * unit, 58.0);
            p.rect_filled(r, 9.0, ground);
            let room = r.width() - 20.0;
            paint::line(
                &p,
                r.left() + 10.0,
                r.top() + 13.0,
                title,
                bold(9.0),
                ink,
                room,
            );
            let at = r.left() + 10.0;
            para(
                &p,
                at,
                r.top() + 23.0,
                room,
                words,
                sans(12.0),
                c.text,
                2,
                15.0,
            );
            left = r.right();
            if i < 3 {
                let at = pos2(left + 12.0, r.center().y);
                text(
                    &p,
                    at,
                    Align2::CENTER_CENTER,
                    "→",
                    mono(12.0),
                    c.control_border,
                    0.0,
                );
                left += 24.0;
            }
        }
        let foot = format!("> {}", l.stp_safety_foot());
        para(
            &p,
            x,
            drop.bottom() + 12.0,
            W,
            &foot,
            mono(11.0),
            c.text3,
            2,
            15.0,
        );

        let (back, w) = button_at(ui, c, x, l.stp_back(), None, false, true);
        if back {
            self.turn(Step::Server, Phase::Ready, now);
        }
        let word = l.stp_continue();
        if button_at(ui, c, x + w + 14.0, word, Some(pixel::ARROW), true, true).0 {
            self.turn(Step::Yours, Phase::Ready, now);
        }
        None
    }

    fn yours(&mut self, ui: &mut Ui, f: &Frame, x: f32, top: f32, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let each = 304.0;
        for (i, (label, value)) in [
            (l.stp_your_name(), &mut self.my_name),
            (l.stp_your_city(), &mut self.city),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + i as f32 * (each + 12.0);
            paint::label(&p, left, top + 6.0, label, c.text2);
            let field = Field {
                name: label,
                ..Default::default()
            };
            form::field(ui, c, rect(left, top + 16.0, each, 44.0), value, field);
        }
        let hint = format!("> {}", l.stp_your_hint());
        let y = para(
            &p,
            x,
            top + 70.0,
            620.0,
            &hint,
            mono(10.0),
            c.text3,
            2,
            14.0,
        ) + 20.0;

        paint::label(&p, x, y + 18.0, l.stp_theme(), c.text2);
        let lead = x + paint::pill_width(&p, l.stp_theme(), bold(10.0), 0.0) + 24.0;
        let labels = [l.stp_theme_dark(), l.stp_theme_light()];
        let widest = labels
            .iter()
            .map(|s| paint::pill_width(&p, s, bold(10.0), 12.0))
            .fold(0.0, f32::max);
        let track = rect(lead, y, 2.0 * (widest + 24.0) + 8.0, 36.0);
        let picked = usize::from(!self.dark.unwrap_or(!c.light));
        let icons = [pixel::MOON, pixel::SUN];
        if let Some(i) = form::segments(ui, c, track, &labels, &icons, picked, None, "theme") {
            self.dark = Some(i == 0);
        }

        // What the greeting will look like, over an evening sky.
        let preview = rect(x, y + 56.0, 620.0, 130.0);
        sky(&p, preview);
        let name = greet(l, f.time, self.my_name.trim());
        let city = self.city.trim();
        let line = (!city.is_empty()).then(|| l.stp_city_now(city));
        let wide = paint::pill_width(&p, &name, semibold(18.0), 0.0)
            .max(
                line.as_ref()
                    .map_or(0.0, |s| paint::pill_width(&p, s, sans(13.0), 0.0)),
            )
            .clamp(160.0, 560.0);
        let tall = if line.is_some() { 80.0 } else { 58.0 };
        let inner = rect(
            preview.left() + 14.0,
            preview.top() + 14.0,
            wide + 32.0,
            tall,
        );
        p.rect_filled(inner, 12.0, c.bg);
        let left = inner.left() + 16.0;
        let at = pos2(left, inner.top() + 16.0);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            l.stp_preview(),
            bold(9.0),
            c.text2,
            0.7,
        );
        paint::line(
            &p,
            left,
            inner.top() + 40.0,
            &name,
            semibold(18.0),
            c.text,
            wide,
        );
        if let Some(line) = line {
            paint::line(
                &p,
                left,
                inner.top() + 64.0,
                &line,
                sans(13.0),
                c.text2,
                wide,
            );
        }

        let (back, w) = button_at(ui, c, x, l.stp_back(), None, false, true);
        if back {
            self.turn(Step::Safety, Phase::Ready, now);
        }
        let word = l.stp_continue();
        let go = button_at(ui, c, x + w + 14.0, word, Some(pixel::ARROW), true, true).0;
        if go || link(ui, c, x + W, FOOT + 24.0, l.stp_skip_step()) {
            self.turn(Step::Connect, Phase::Ready, now);
        }
        None
    }

    fn connect(&mut self, ui: &mut Ui, f: &Frame, x: f32, top: f32, now: f64) -> Option<Act> {
        let (c, l) = (f.c, f.lang);
        let p = ui.painter().clone();
        let phase = self.phase;
        let others = self.others(&f.snapshot.config);
        let server = self.server.clone().or_else(|| self.read_server(l, &others));
        let code = server
            .as_ref()
            .map_or_else(|| "SRV-01".to_owned(), |s| s.id.clone());
        let st = &f.snapshot.status;
        let failure = st.last_failure();

        ring(&p, pos2(x, top), c, phase, f.ms);
        let eyes = match mood(Step::Connect, phase, false) {
            Mood::Happy => Eyes::Happy,
            Mood::Focused => Eyes::Focused,
            Mood::Neutral => Eyes::Open,
            Mood::Worried => Eyes::Worried,
        };
        big_ghost(&p, pos2(x + 52.0, top + 52.0), 3.0, eyes, false, c.light);

        let left = x + 228.0;
        let room = x + W - left;
        let seconds = (now - self.started).max(0.0) as u64;
        let mmss = format!("{:02}:{:02}", seconds / 60, seconds % 60);
        let (badge, tone) = match phase {
            Phase::Ready => (l.stp_badge_ready().to_owned(), c.idle),
            Phase::Verifying => (l.stp_badge_verifying(&mmss), c.transition),
            Phase::Connected => (l.stp_badge_connected().to_owned(), c.connected),
            Phase::Unreachable => (l.stp_badge_unreachable().to_owned(), c.transition),
        };
        let w = paint::pill_width(&p, &badge, bold(10.0), 10.0) + 14.0;
        let pill = rect(left, top + 24.0, w, 24.0);
        p.rect_filled(pill, 6.0, tone.soft);
        p.rect_filled(
            rect(left + 10.0, pill.center().y - 3.0, 6.0, 6.0),
            0.0,
            tone.text,
        );
        let at = pos2(left + 22.0, pill.center().y);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            &badge,
            bold(10.0),
            tone.text,
            0.0,
        );
        let title = match phase {
            Phase::Ready => l.stp_conn_title_ready().to_owned(),
            Phase::Verifying => l.stp_conn_title_verifying().to_owned(),
            Phase::Connected => l.stp_conn_title_done().to_owned(),
            Phase::Unreachable => l.stp_conn_title_fail(&code),
        };
        let mut y = para(
            &p,
            left,
            top + 58.0,
            room,
            &title,
            semibold(22.0),
            c.text,
            2,
            28.0,
        ) + 8.0;
        if let Some(s) = &server {
            server_dialogs::flag_box(&p, c, pos2(left, y), 2.0, &s.country_code);
            let name = format!("{code} · {}", s.display_name);
            paint::line(
                &p,
                left + 34.0,
                y + 8.0,
                &name,
                semibold(14.0),
                c.text,
                room - 34.0,
            );
            y += 28.0;
        }
        let place = match &server {
            Some(s) if !s.country_code.is_empty() => country_name(l, &s.country_code),
            _ => code.clone(),
        };
        let egress = if st.egress_address.is_empty() {
            "–"
        } else {
            &st.egress_address
        };
        let (line, ink) = match phase {
            Phase::Ready => (l.stp_conn_line_ready().to_owned(), c.text3),
            Phase::Verifying => (l.stp_conn_line_verifying().to_owned(), c.text3),
            Phase::Connected => (l.stp_conn_line_done(&place, egress), c.accent_text),
            Phase::Unreachable => (l.stp_conn_line_fail().to_owned(), c.text3),
        };
        let line = format!("> {line}");
        para(&p, left, y, room, &line, mono(11.0), ink, 3, 16.0);

        let names = [
            l.stp_check1(),
            l.stp_check2(),
            l.stp_check3(),
            l.stp_check4(),
        ];
        let each = (W - 8.0) / 2.0;
        for (i, state) in checks(phase, failure).into_iter().enumerate() {
            let at = vec2((i % 2) as f32 * (each + 8.0), (i / 2) as f32 * 72.0);
            let r = rect(x, top + 214.0, each, 64.0).translate(at);
            let (word, dot, ink, edge) = match state {
                Check::Queued => (l.stp_state_queued(), c.control_border, c.text3, c.divider),
                Check::Running => (
                    l.stp_state_running(),
                    c.transition.dot,
                    c.transition.text,
                    c.transition.dot.gamma_multiply(0.4),
                ),
                Check::Ok => (
                    l.stp_state_ok(),
                    c.accent,
                    c.accent_text,
                    c.accent.gamma_multiply(0.4),
                ),
                Check::Failed => (
                    l.stp_state_failed(),
                    c.transition.dot,
                    c.transition.text,
                    c.transition.dot.gamma_multiply(0.4),
                ),
                Check::Skipped => (
                    l.stp_state_skipped(),
                    c.divider,
                    c.control_border,
                    c.divider,
                ),
            };
            let ok = state == Check::Ok;
            let detail = match i {
                0 if ok && st.latency_ms > 0 => l.stp_check1_ok(st.latency_ms),
                0 if state == Check::Failed => match failure {
                    FailureReason::FailureLikelyBlocked => l.stp_check1_blocked(),
                    FailureReason::FailurePortRefused => l.stp_check1_refused(),
                    FailureReason::FailureNameUnresolved => l.stp_check1_unresolved(),
                    _ => l.stp_check1_fail(),
                }
                .to_owned(),
                0 => l.stp_check1_wait().to_owned(),
                1 if ok => l.stp_check2_ok().to_owned(),
                1 => l.stp_check2_wait().to_owned(),
                2 if ok => l.stp_check3_ok(egress, &code),
                2 => l.stp_check3_wait().to_owned(),
                _ if ok => l.stp_check4_ok(&code),
                _ => l.stp_check4_wait().to_owned(),
            };
            paint::card(&p, r, c, edge, &[]);
            p.rect_filled(rect(r.left() + 12.0, r.top() + 11.0, 8.0, 8.0), 0.0, dot);
            let head = format!("0{} · {word}", i + 1);
            let at = pos2(r.left() + 26.0, r.top() + 15.0);
            text(&p, at, Align2::LEFT_CENTER, &head, bold(9.0), ink, 0.7);
            let at = r.left() + 12.0;
            paint::line(
                &p,
                at,
                r.top() + 33.0,
                names[i],
                semibold(13.0),
                c.text,
                each - 24.0,
            );
            paint::line(
                &p,
                at,
                r.top() + 50.0,
                &detail,
                mono(10.0),
                c.text3,
                each - 24.0,
            );
        }

        if phase == Phase::Unreachable {
            let port = server.as_ref().map_or(443, |s| s.port);
            let (title, body) = match failure {
                FailureReason::FailureLikelyBlocked => (
                    l.stp_fail_title_blocked(&code),
                    l.stp_fail_body_blocked(port),
                ),
                FailureReason::FailurePortRefused => (
                    l.stp_fail_title_refused(&code),
                    l.stp_fail_body_refused(port),
                ),
                FailureReason::FailureNameUnresolved => (
                    l.stp_fail_title_unresolved(&code),
                    l.stp_fail_body_unresolved().to_owned(),
                ),
                _ => (l.stp_fail_title(&code), l.stp_fail_body().to_owned()),
            };
            let at = top + 364.0;
            let text_w = W - 46.0;
            let words = paint::wrapped(&p, &body, sans(12.0), c.text, text_w, 4, 16.0, 0.0);
            let card = rect(x, at, W, words.size().y + 58.0);
            p.rect_filled(card, 16.0, c.transition.soft);
            let left = x + 30.0;
            let tag = l.stp_fail_tag();
            let spot = pos2(left, at + 18.0);
            text(
                &p,
                spot,
                Align2::LEFT_CENTER,
                tag,
                bold(10.0),
                c.transition.text,
                0.8,
            );
            paint::line(&p, left, at + 36.0, &title, semibold(14.0), c.text, text_w);
            p.galley(pos2(left, at + 48.0), words, c.text);
        }

        let mut act = None;
        let mut at = x;
        if phase == Phase::Ready {
            let (back, w) = button_at(ui, c, at, l.stp_back(), None, false, true);
            at += w + 14.0;
            if back {
                self.turn(Step::Yours, Phase::Ready, now);
            }
        }
        if phase == Phase::Unreachable {
            let (edit, w) = button_at(ui, c, at, l.stp_edit_server(), None, false, true);
            at += w + 14.0;
            if edit {
                self.turn(Step::Server, Phase::Ready, now);
            }
        }
        let (word, icon, on) = match phase {
            Phase::Ready => (l.stp_connect_verify(), pixel::POWER, server.is_some()),
            Phase::Verifying => (l.stp_cancel(), pixel::CLOSE, true),
            Phase::Connected => (l.stp_open_charon(), pixel::ARROW, true),
            Phase::Unreachable => (l.stp_retry_btn(), pixel::RELOAD, server.is_some()),
        };
        if button_at(ui, c, at, word, Some(icon), true, on).0 {
            match phase {
                Phase::Ready | Phase::Unreachable => {
                    self.server = server.clone();
                    act = Some(Act::Apply { connect: true });
                }
                Phase::Verifying => {
                    self.turn(Step::Connect, Phase::Ready, now);
                    act = Some(Act::Cancel);
                }
                Phase::Connected => act = Some(Act::Done),
            }
        }
        let idle = matches!(phase, Phase::Ready | Phase::Unreachable);
        if idle && link(ui, c, x + W, FOOT + 24.0, l.stp_finish_without()) {
            self.server = server;
            act = Some(Act::Apply { connect: false });
        }
        act
    }
}

/// The word beside the name in the title bar. Draw it after the bar.
pub fn title_tag(ui: &Ui, c: &Colors, l: Lang) {
    let at = pos2(100.0, 19.0);
    let tag = l.stp_title_tag();
    text(
        ui.painter(),
        at,
        Align2::LEFT_CENTER,
        tag,
        bold(10.0),
        c.text3,
        0.8,
    );
}

/// Wrapped text from its top left; returns where it ends.
#[allow(clippy::too_many_arguments)]
fn para(
    p: &Painter,
    x: f32,
    y: f32,
    width: f32,
    s: &str,
    font: FontId,
    color: Color32,
    rows: usize,
    height: f32,
) -> f32 {
    let galley = paint::wrapped(p, s, font, color, width, rows, height, 0.0);
    let end = y + galley.size().y;
    p.galley(pos2(x, y), galley, color);
    end
}

/// A button of a step's foot: pressed, and how wide it came out.
fn button_at(
    ui: &Ui,
    c: &Colors,
    x: f32,
    label: &str,
    icon: Option<&str>,
    primary: bool,
    on: bool,
) -> (bool, f32) {
    let p = ui.painter();
    let w = match icon {
        Some(_) if primary => form::cta_width(p, label, 48.0),
        _ => form::outline_width(p, label, false) + 8.0,
    };
    let r = rect(x, FOOT, w, 48.0);
    let response = on.then(|| area(ui, r, ("setup-button", label), label));
    if !on {
        form::off_button(ui, r, ("setup-button", label), label);
    }
    let hot = response.as_ref().is_some_and(|r| r.hovered());
    match icon {
        Some(icon) if primary => form::cta(p, c, r, label, icon, on),
        _ => form::outline(p, c, r, label, None, c.control_border, hot, on),
    }
    (response.is_some_and(|r| r.clicked()), w)
}

/// A quiet link ending at `right`. True when pressed.
fn link(ui: &Ui, c: &Colors, right: f32, y: f32, label: &str) -> bool {
    let p = ui.painter();
    let w = paint::pill_width(p, label, bold(11.0), 0.0);
    let r = rect(right - w, y - 10.0, w, 20.0);
    let response = area(ui, r, ("setup-link", label), label);
    let ink = if response.hovered() { c.text } else { c.text2 };
    text(
        p,
        r.left_center(),
        Align2::LEFT_CENTER,
        label,
        bold(11.0),
        ink,
        0.0,
    );
    response.clicked()
}

/// The sky behind the greeting preview, top to bottom.
fn sky(p: &Painter, r: Rect) {
    let stops = [
        (0.0, 0x2B4A6B),
        (0.25, 0x3A6690),
        (0.5, 0x5B88B2),
        (0.78, 0x2A3A2E),
        (1.0, 0x1C2B33),
    ];
    let mut mesh = Mesh::default();
    for (at, rgb) in stops {
        let y = r.top() + r.height() * at;
        mesh.colored_vertex(Pos2::new(r.left(), y), rgba(rgb, 1.0));
        mesh.colored_vertex(Pos2::new(r.right(), y), rgba(rgb, 1.0));
    }
    for i in 0..stops.len() as u32 - 1 {
        let a = i * 2;
        mesh.add_triangle(a, a + 1, a + 2);
        mesh.add_triangle(a + 1, a + 3, a + 2);
    }
    p.add(mesh);
}

/// The 28 squares around the ghost.
fn ring(p: &Painter, at: Pos2, c: &Colors, phase: Phase, ms: u64) {
    let parts = (0..28).map(|i| {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 28.0;
        let cell = |v: f32| ((100.0 + 88.0 * v - 5.0) / 2.0).round() * 2.0;
        let ink = match phase {
            Phase::Ready => c.control_border.gamma_multiply(0.45),
            // Each fades over the first part of 1.2 s, one after the other.
            Phase::Verifying => {
                let lead = (i * 1200 / 28) as u64;
                let t = ((ms + 1200 - lead) % 1200) as f32 / 1200.0;
                let alpha = if t < 0.35 {
                    1.0 - 0.82 * t / 0.35
                } else {
                    0.18
                };
                c.transition.dot.gamma_multiply(alpha)
            }
            Phase::Connected => c.accent,
            Phase::Unreachable => {
                c.transition
                    .dot
                    .gamma_multiply(if i % 2 == 1 { 0.25 } else { 1.0 })
            }
        };
        let min = at + vec2(cell(a.cos()), cell(a.sin()));
        (Rect::from_min_size(min, vec2(10.0, 10.0)), ink)
    });
    pixel::blocks(p, parts);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str) -> Server {
        Server {
            id: id.into(),
            address: "example.com".into(),
            port: 443,
            ..Server::default()
        }
    }

    #[test]
    fn a_fresh_install_starts_safe_and_a_second_try_replaces_its_own_server() {
        let mut setup = Setup::new(&Config::default(), false);
        setup.server = Some(server("SRV-01"));
        let first = setup.apply(&Config::default());
        let rules = first.settings.clone().unwrap_or_default();
        assert!(rules.kill_switch && rules.auto_reconnect && rules.allow_local_network);
        assert_eq!(first.chosen_server_id, "SRV-01");

        setup.server = Some(Server {
            port: 8443,
            ..server("SRV-01")
        });
        let second = setup.apply(&first);
        assert_eq!(second.servers.len(), 1);
        assert_eq!(second.servers[0].port, 8443);
    }

    #[test]
    fn a_typed_city_turns_off_detection_and_an_empty_step_changes_nothing() {
        let mut setup = Setup::new(&Config::default(), false);
        let base = Prefs::default();
        assert_eq!(setup.prefs(&base), base);
        setup.city = " Oslo ".into();
        setup.dark = Some(false);
        let next = setup.prefs(&base);
        assert_eq!(next.city, "Oslo");
        assert!(!next.detect_city);
        assert_eq!(next.theme, ThemeChoice::Light);
    }
}
