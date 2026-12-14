//! The window chrome of every screen, placed as on the HomeDesktop board: title
//! bar (36 px), rail (72 px), the sidebar that slides over the page, and the
//! status chip. All coordinates are board pixels of the 1024 x 768 window.

use crate::logo::LivingLogo;
use crate::theme::{Colors, Tone, rgba};
use crate::tr::Lang;
use crate::ui_state::{Family, UiState};
use crate::{fonts, pixel};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Mesh, Painter, Pos2, Rect, Role, Sense, Shape,
    Stroke, Ui, WidgetInfo, pos2, text::LayoutJob, text::TextFormat, vec2,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Home,
    Servers,
    Split,
    Telemetry,
    Settings,
}

impl Page {
    const ALL: [Page; 5] = [
        Self::Home,
        Self::Servers,
        Self::Split,
        Self::Telemetry,
        Self::Settings,
    ];

    fn icon(self) -> &'static str {
        match self {
            Self::Home => pixel::NAV_HOME,
            Self::Servers => pixel::NAV_SERVERS,
            Self::Split => pixel::NAV_SPLIT,
            Self::Telemetry => pixel::NAV_TELEMETRY,
            Self::Settings => pixel::NAV_SETTINGS,
        }
    }

    pub fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Home => lang.nav_home(),
            Self::Servers => lang.servers_title(),
            Self::Split => lang.split_title(),
            Self::Telemetry => lang.telemetry_title(),
            Self::Settings => lang.settings_title(),
        }
    }
}

/// What the window itself must do.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Drag,
    /// "Hide to tray": minimizes until the tray exists.
    Hide,
    Quit,
}

/// The facts the chrome shows.
pub struct Model {
    pub state: UiState,
    /// The active server's code, or a dash.
    pub code: String,
    /// The short note after the code on the sidebar's card.
    pub meta: String,
    pub servers: usize,
    /// How many of the two failsafes are on.
    pub armed: u8,
    /// The window is looked at and effects are on.
    pub animate: bool,
}

impl Model {
    /// The logo does not answer while the tunnel is busy (board: pokable).
    fn pokable(&self) -> bool {
        use UiState::*;
        !matches!(self.state, Verifying | Blocked | Reconnecting | Switching)
    }
}

#[derive(Default)]
pub struct Shell {
    pub page: Page,
    pub open: bool,
    /// A tab was pressed since this was last cleared.
    pub tabbed: bool,
    pub(crate) logo: LivingLogo,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

/// One line of text with CSS-like letter spacing, anchored at `at`.
pub fn text(
    p: &Painter,
    at: Pos2,
    anchor: Align2,
    s: &str,
    font: FontId,
    color: Color32,
    tracking: f32,
) -> Rect {
    let mut job = LayoutJob::default();
    job.append(
        s,
        0.0,
        TextFormat {
            font_id: font,
            color,
            extra_letter_spacing: tracking,
            ..Default::default()
        },
    );
    let galley = p.layout_job(job);
    let area = anchor.anchor_size(at, galley.size());
    p.galley(area.min, galley, color);
    area
}

/// The stepped corners of the pixel boards, `a` deep.
pub fn notch(p: &Painter, r: Rect, a: f32, color: Color32) {
    let b = a / 2.0;
    let rows = [
        (0.0, b, a),
        (b, a, b),
        (a, r.height() - a, 0.0),
        (r.height() - a, r.height() - b, b),
        (r.height() - b, r.height(), a),
    ];
    let parts = rows.map(|(y0, y1, inset)| {
        let min = pos2(r.left() + inset, r.top() + y0);
        let max = pos2(r.right() - inset, r.top() + y1);
        (Rect::from_min_max(min, max), color)
    });
    pixel::blocks(p, parts);
}

/// A rounded rectangle shaded from `top` to `bottom`, with a hairline.
fn pill(p: &Painter, r: Rect, radius: f32, top: Color32, bottom: Color32, edge: Color32) {
    const STEPS: usize = 8;
    let mut points = Vec::with_capacity(4 * (STEPS + 1));
    for (corner, start) in [
        (r.left_top() + vec2(radius, radius), 180.0f32),
        (r.right_top() + vec2(-radius, radius), 270.0),
        (r.right_bottom() + vec2(-radius, -radius), 0.0),
        (r.left_bottom() + vec2(radius, -radius), 90.0),
    ] {
        for i in 0..=STEPS {
            let angle = (start + 90.0 * i as f32 / STEPS as f32).to_radians();
            points.push(corner + radius * vec2(angle.cos(), angle.sin()));
        }
    }
    let mut mesh = Mesh::default();
    let shade = |y: f32| top.lerp_to_gamma(bottom, (y - r.top()) / r.height());
    mesh.colored_vertex(r.center(), shade(r.center().y));
    for q in &points {
        mesh.colored_vertex(*q, shade(q.y));
    }
    let n = points.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(mesh);
    p.add(Shape::closed_line(points, Stroke::new(0.5, edge)));
}

/// A clickable area with its accessible name.
pub(crate) fn area(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
) -> egui::Response {
    let response = ui.interact(r, ui.scope_id().with(id), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn hairline(c: &Colors) -> Color32 {
    if c.light {
        rgba(0x000000, 0.06)
    } else {
        rgba(0xFFFFFF, 0.06)
    }
}

/// The lit tile of the place you are on. Returns the ink to draw on it.
fn active_pill(p: &Painter, r: Rect, c: &Colors) -> Color32 {
    let (top, bottom, edge, ink) = if c.light {
        (
            Color32::WHITE,
            Color32::from_gray(0xF1),
            rgba(0x000000, 0.03),
            Color32::from_gray(0x14),
        )
    } else {
        (
            Color32::from_gray(0x2C),
            Color32::from_gray(0x11),
            rgba(0xFFFFFF, 0.25),
            Color32::WHITE,
        )
    };
    pill(p, r, 14.0, top, bottom, edge);
    ink
}

fn tone(c: &Colors, f: Family) -> Tone {
    match f {
        Family::Connected => c.connected,
        Family::Transition => c.transition,
        Family::Critical => c.critical,
        Family::Idle => c.idle,
    }
}

fn chip_word(lang: Lang, f: Family) -> &'static str {
    match f {
        Family::Connected => lang.rail_chip_on(),
        Family::Transition => lang.rail_chip_wait(),
        Family::Critical => lang.rail_chip_held(),
        Family::Idle => lang.rail_chip_off(),
    }
}

fn short_word(lang: Lang, s: UiState) -> &'static str {
    use UiState::*;
    match s {
        Connected | OnBackup | CheckingNetwork => lang.rail_short_connected(),
        Verifying | WakingUp => lang.rail_short_verifying(),
        Blocked => lang.rail_short_blocked(),
        NoServer => lang.rail_short_no_server(),
        Reconnecting | ReconnectingHeld => lang.rail_short_reconnecting(),
        Switching => lang.rail_short_switching(),
        Disconnected | Disconnecting | TunnelLost | CouldNotReach => lang.rail_short_disconnected(),
    }
}

impl Shell {
    /// Title bar, rail and sidebar. Draw it after the page, so it lies on top.
    pub fn ui(&mut self, ui: &mut Ui, c: &Colors, lang: Lang, m: &Model) -> Option<Action> {
        let action = self.title_bar(ui, c, lang);
        self.rail(ui, c, lang, m);
        self.sidebar(ui, c, lang, m);
        action
    }

    pub fn title_bar(&mut self, ui: &mut Ui, c: &Colors, lang: Lang) -> Option<Action> {
        let p = ui.painter().clone();
        let bar = rect(0.0, 0.0, 1024.0, 36.0);
        let bg = if c.light {
            rgba(0xFFFFFF, 0.64)
        } else {
            rgba(0x0E0E0E, 0.5)
        };
        p.rect_filled(bar, 0.0, bg);
        p.hline(bar.x_range(), 35.5, Stroke::new(1.0, hairline(c)));
        pixel::logo(&p, pos2(13.0, 11.0), 1.0, c.light);
        text(
            &p,
            pos2(37.0, 19.0),
            Align2::LEFT_CENTER,
            "Charon",
            FontId::new(16.0, fonts::semibold()),
            c.text,
            0.0,
        );

        let mut action = None;
        // Stops short of the buttons: a drag begins on the press, and Windows
        // would then keep the release, so the click would never arrive.
        let handle = rect(0.0, 0.0, 931.0, 36.0);
        if ui
            .interact(handle, ui.scope_id().with("drag"), Sense::drag())
            .drag_started()
        {
            action = Some(Action::Drag);
        }
        for (i, label) in [
            lang.dialog_quit_hide_to_tray(),
            lang.tray_menu_quit_charon(),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(931.0 + 46.0 * i as f32, 1.0, 46.0, 36.0);
            let response = area(ui, r, ("window", i), label).on_hover_text(label);
            let ink = if response.hovered() {
                p.rect_filled(r, 0.0, c.surface2);
                c.text
            } else {
                c.text2
            };
            // The board's 14 px line icons: a dash and a cross.
            let line = Stroke::new(1.2, ink);
            let at = r.center();
            if i == 0 {
                p.hline(at.x - 4.0..=at.x + 4.0, at.y, line);
            } else {
                p.line_segment([at + vec2(-3.5, -3.5), at + vec2(3.5, 3.5)], line);
                p.line_segment([at + vec2(3.5, -3.5), at + vec2(-3.5, 3.5)], line);
            }
            if response.clicked() {
                action = Some(if i == 0 { Action::Hide } else { Action::Quit });
            }
        }
        action
    }

    fn rail(&mut self, ui: &mut Ui, c: &Colors, lang: Lang, m: &Model) {
        let p = ui.painter().clone();
        let bg = if c.light {
            rgba(0xFFFFFF, 0.59)
        } else {
            rgba(0x0E0E0E, 0.45)
        };
        p.rect_filled(rect(0.0, 36.0, 72.0, 732.0), 0.0, bg);
        p.vline(71.5, 36.0..=768.0, Stroke::new(1.0, hairline(c)));

        // The open drawer draws its own over this one.
        if self.open {
            pixel::logo(&p, pos2(21.0, 54.0), 2.0, c.light);
        } else {
            let at = pos2(21.0, 54.0);
            self.logo.show(ui, c, lang, at, m.pokable(), m.animate);
        }

        let expand = rect(15.0, 98.0, 44.0, 32.0);
        let response = area(ui, expand, "expand", lang.rail_expand());
        small_button(&p, c, expand, pixel::EXPAND, response.hovered());
        if response.on_hover_text(lang.rail_expand()).clicked() {
            self.open = true;
        }

        for (i, page) in Page::ALL.into_iter().enumerate() {
            // Four places from the top, Settings at the foot.
            let y = if page == Page::Settings {
                672.0
            } else {
                146.0 + 50.0 * i as f32
            };
            let r = rect(15.0, y, 44.0, 44.0);
            let response = area(ui, r, ("rail", i), page.title(lang));
            let ink = if self.page == page {
                active_pill(&p, r, c)
            } else if response.hovered() {
                p.rect_filled(r, 12.0, c.surface);
                c.text
            } else {
                c.text2
            };
            pixel::icon(&p, rect(25.0, y + 10.0, 24.0, 24.0), page.icon(), ink);
            if response.on_hover_text(page.title(lang)).clicked() {
                self.page = page;
                self.tabbed = true;
            }
        }

        // The status chip.
        let family = m.state.family();
        let t = tone(c, family);
        let word = chip_word(lang, family);
        let font = FontId::new(10.0, fonts::mono_bold());
        let width = p
            .layout_no_wrap(word.to_owned(), font.clone(), t.text)
            .size()
            .x
            + 0.6 * word.chars().count() as f32;
        let w = (8.0 + 6.0 + 6.0 + width + 8.0).round();
        let chip = rect((37.0 - w / 2.0).round(), 727.0, w, 24.0);
        notch(&p, chip, 4.0, t.soft);
        p.rect_filled(rect(chip.left() + 8.0, 736.0, 6.0, 6.0), 0.0, t.dot);
        text(
            &p,
            pos2(chip.left() + 20.0, 739.0),
            Align2::LEFT_CENTER,
            word,
            font,
            t.text,
            0.6,
        );
    }

    /// 232 px over the page below the title bar, with its scrim. Slides in
    /// 300 ms and back in 200 ms (board: mDrawer).
    fn sidebar(&mut self, ui: &mut Ui, c: &Colors, lang: Lang, m: &Model) {
        let seconds = match (ui.style().animation_time > 0.0, self.open) {
            (false, _) => 0.0,
            (true, true) => 0.3,
            (true, false) => 0.2,
        };
        let t = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with("sidebar"), self.open, seconds);
        if t <= 0.0 {
            return;
        }
        let left = -232.0 * (1.0 - t).powi(3);
        let p = ui.painter().clone();

        let scrim = rect(0.0, 36.0, 1024.0, 732.0);
        let dim = if c.light { 0.22 } else { 0.55 };
        p.rect_filled(scrim, 0.0, rgba(0x000000, dim * t));
        // Takes every click, so nothing under the scrim answers.
        if ui
            .interact(scrim, ui.scope_id().with("scrim"), Sense::click())
            .clicked()
        {
            self.open = false;
        }

        let panel = rect(left, 36.0, 232.0, 732.0);
        // The board blurs what is behind; egui cannot, so the panel is solid.
        let bg = if c.light {
            Color32::WHITE
        } else {
            Color32::from_gray(0x18)
        };
        p.rect_filled(panel, 0.0, bg);
        ui.interact(panel, ui.scope_id().with("panel"), Sense::click());
        p.vline(left + 231.5, 36.0..=768.0, Stroke::new(1.0, hairline(c)));

        let at = pos2(left + 26.0, 54.0);
        self.logo.show(ui, c, lang, at, m.pokable(), m.animate);
        text(
            &p,
            pos2(left + 68.0, 70.0),
            Align2::LEFT_CENTER,
            "Charon",
            FontId::new(17.0, fonts::mono_bold()),
            c.text,
            0.0,
        );
        let collapse = rect(left + 178.0, 54.0, 40.0, 32.0);
        let response = area(ui, collapse, "collapse", lang.rail_collapse());
        small_button(&p, c, collapse, pixel::COLLAPSE, response.hovered());
        if response.clicked() {
            self.open = false;
        }

        // The card at the foot grows with its text, which wraps as on the board.
        let t = tone(c, m.state.family());
        let lines = [
            (
                short_word(lang, m.state).to_owned(),
                true,
                10.0,
                t.text,
                0.8,
            ),
            (
                format!("{} · {}", m.code, m.meta),
                false,
                11.0,
                c.text2,
                0.0,
            ),
            (lang.rail_this_unit().to_owned(), false, 10.0, c.text3, 0.0),
        ]
        .map(|(s, bold, size, color, extra_letter_spacing)| {
            let font_id = if bold {
                FontId::new(size, fonts::mono_bold())
            } else {
                FontId::monospace(size)
            };
            let format = TextFormat {
                font_id,
                color,
                extra_letter_spacing,
                ..Default::default()
            };
            let mut job = LayoutJob::default();
            job.wrap.max_width = 128.0;
            job.append(&s, 0.0, format);
            p.layout_job(job)
        });
        let column = lines.iter().map(|g| g.size().y).sum::<f32>() + 6.0;
        let height = column.max(44.0) + 24.0;
        let card = rect(left + 12.0, 751.0 - height, 208.0, height);

        for (i, page) in Page::ALL.into_iter().enumerate() {
            let y = if page == Page::Settings {
                card.top() - 54.0
            } else {
                106.0 + 50.0 * i as f32
            };
            let r = rect(left + 12.0, y, 208.0, 44.0);
            let response = area(ui, r, ("side", i), page.title(lang));
            let active = self.page == page;
            let ink = if active {
                active_pill(&p, r, c)
            } else if response.hovered() {
                p.rect_filled(r, 12.0, c.surface2);
                c.text
            } else {
                c.text2
            };
            let icon = rect(r.left() + 14.0, y + 10.0, 24.0, 24.0);
            pixel::icon(&p, icon, page.icon(), ink);
            let (sub, count) = match page {
                Page::Servers => (Some(lang.rail_servers_sub()), Some(m.servers.to_string())),
                Page::Settings => (
                    Some(lang.rail_settings_sub()),
                    Some(format!("{}/2", m.armed)),
                ),
                _ => (None, None),
            };
            let weight = if active {
                fonts::semibold()
            } else {
                fonts::medium()
            };
            let x = r.left() + 50.0;
            text(
                &p,
                pos2(x, if sub.is_some() { y + 15.0 } else { y + 22.0 }),
                Align2::LEFT_CENTER,
                page.title(lang),
                FontId::new(14.0, weight),
                ink,
                0.0,
            );
            if let Some(sub) = sub {
                let at = pos2(x, y + 30.0);
                let font = FontId::monospace(10.0);
                text(&p, at, Align2::LEFT_CENTER, sub, font, c.text3, 0.0);
            }
            if let Some(count) = count {
                let at = pos2(r.right() - 14.0, y + 22.0);
                let font = FontId::monospace(10.0);
                text(&p, at, Align2::RIGHT_CENTER, &count, font, c.text3, 0.0);
            }
            if response.clicked() {
                self.page = page;
                self.tabbed = true;
                self.open = false;
            }
        }

        // The card of this unit: the ghost on its tile, the state, the server.
        notch(&p, card, 12.0, c.bg);
        let tile = rect(left + 24.0, card.center().y - 22.0, 44.0, 44.0);
        notch(&p, tile, 8.0, c.surface);
        pixel::logo(&p, tile.min + vec2(6.0, 5.0), 2.0, c.light);
        let bar = rect(tile.left() + 6.0, tile.bottom() - 3.0, 32.0, 3.0);
        p.rect_filled(bar, 0.0, t.dot);
        let mut at = pos2(left + 80.0, card.center().y - column / 2.0);
        for galley in lines {
            let height = galley.size().y;
            p.galley(at, galley, c.text2);
            at.y += height + 3.0;
        }
    }
}

/// The small buttons of the rail and sidebar: expand and collapse.
fn small_button(p: &Painter, c: &Colors, r: Rect, icon: &str, hovered: bool) {
    let ink = if hovered {
        p.rect_filled(r, 10.0, c.surface);
        c.text
    } else {
        c.text3
    };
    let at = Rect::from_center_size(r.center(), vec2(24.0, 24.0));
    pixel::icon(p, at, icon, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK;
    use egui::{Event, Modifiers, PointerButton};

    /// One frame of the chrome with these pointer events.
    fn frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Option<Action> {
        let input = egui::RawInput {
            screen_rect: Some(rect(0.0, 0.0, 1024.0, 768.0)),
            events,
            ..Default::default()
        };
        let model = Model {
            state: UiState::Disconnected,
            code: "SRV-01".into(),
            meta: "ready".into(),
            servers: 1,
            armed: 2,
            animate: false,
        };
        let mut action = None;
        let mut output = ctx.run_ui(input, |ui| {
            action = action.take().or(shell.ui(ui, &DARK, Lang::En, &model));
        });
        // Nothing paints here, so the font textures are thrown away.
        output.textures_delta.clear();
        action
    }

    /// Moves there, presses and releases; returns everything the window was
    /// asked to do on the way.
    fn click(ctx: &egui::Context, shell: &mut Shell, x: f32, y: f32) -> Vec<Action> {
        let at = pos2(x, y);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        [
            vec![Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ]
        .into_iter()
        .filter_map(|events| frame(ctx, shell, events))
        .collect()
    }

    /// Long enough for the sidebar to finish sliding.
    fn settle(ctx: &egui::Context, shell: &mut Shell) {
        for _ in 0..30 {
            frame(ctx, shell, Vec::new());
        }
    }

    #[test]
    fn clicks_reach_the_chrome() {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        let mut shell = Shell::default();
        settle(&ctx, &mut shell);

        // An empty part of the title bar moves the window.
        assert_eq!(click(&ctx, &mut shell, 400.0, 19.0), [Action::Drag]);

        // The window buttons answer and do not start a window drag.
        assert_eq!(click(&ctx, &mut shell, 954.0, 19.0), [Action::Hide]);
        assert_eq!(click(&ctx, &mut shell, 1000.0, 19.0), [Action::Quit]);

        // Rail: Servers, then Settings at the foot.
        click(&ctx, &mut shell, 37.0, 218.0);
        assert_eq!(shell.page, Page::Servers);
        click(&ctx, &mut shell, 37.0, 694.0);
        assert_eq!(shell.page, Page::Settings);

        // The sidebar opens, navigates and closes.
        click(&ctx, &mut shell, 37.0, 114.0);
        assert!(shell.open);
        settle(&ctx, &mut shell);
        click(&ctx, &mut shell, 100.0, 228.0);
        assert_eq!((shell.page, shell.open), (Page::Split, false));
        settle(&ctx, &mut shell);

        // A click beside it closes it and reaches nothing underneath.
        click(&ctx, &mut shell, 37.0, 114.0);
        settle(&ctx, &mut shell);
        click(&ctx, &mut shell, 600.0, 400.0);
        assert_eq!((shell.page, shell.open), (Page::Split, false));
    }
}
