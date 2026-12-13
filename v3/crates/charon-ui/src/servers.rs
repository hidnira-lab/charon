//! The Servers screen, placed as on the ServersDesktop board: the profiles in
//! failover order, and the Sync card (display only until F5).

use crate::client::{Link, Snapshot};
use crate::config_edit::MAX_SERVERS;
use crate::form;
use crate::home_view::country_name;
use crate::paint::{self, Glow, bold, label, line, mono, sans, semibold, wrapped};
use crate::server_dialogs::{self, Open, Outcome};
use crate::shell::{area, notch, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use crate::{flags, pixel};
use charon_core::proto::{Config, Phase, Server};
use eframe::egui::{
    self, Align2, Color32, Painter, Rect, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    pub snapshot: &'a Snapshot,
    pub edge: Color32,
}

pub enum Act {
    Save(Config),
    /// Use this server: the app saves the choice, or moves the running tunnel.
    Choose(String),
    Disconnect,
}

#[derive(Default)]
pub struct Servers {
    open: Option<Open>,
}

const LEFT: f32 = 96.0;
const RIGHT: f32 = 1000.0;
const BOTTOM: f32 = 748.0;
/// The profiles column: the Sync card is 320 wide with a 16 px gap.
const WIDTH: f32 = 568.0;

/// The server the list marks: the one in use, else the chosen one.
fn active(s: &Snapshot) -> Option<&Server> {
    [&s.status.active_server_id, &s.config.chosen_server_id]
        .into_iter()
        .find_map(|id| s.config.servers.iter().find(|x| x.id == *id))
        .or_else(|| s.config.servers.first())
}

impl Servers {
    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let cfg = &f.snapshot.config;
        let count = cfg.servers.len();
        let connected = f.snapshot.status.phase() == Phase::Up;
        let full = count >= MAX_SERVERS;
        let active_id = active(f.snapshot).map(|s| s.id.clone());
        let mut act = None;

        let title = format!("> {}", l.servers_count_subtitle(count));
        label(&p, LEFT, 61.0, &title, c.text3);
        text(
            &p,
            pos2(LEFT, 86.0),
            Align2::LEFT_CENTER,
            l.servers_title(),
            semibold(22.0),
            c.text,
            -0.33,
        );
        self.buttons(ui, f, full);

        let mut top = 112.0;
        if connected && let Some(id) = &active_id {
            if locked_banner(ui, f, top, id) {
                act = Some(Act::Disconnect);
            }
            top += 54.0;
        }

        let order = format!("> {}", l.servers_failover_subtitle());
        label(&p, LEFT, top + 7.0, &order, c.text2);
        let at = pos2(LEFT + WIDTH, top + 7.0);
        let hint = l.servers_failover_hint();
        text(&p, at, Align2::RIGHT_CENTER, hint, mono(10.0), c.text3, 0.0);

        // The two rules of failover sit at the foot; the list takes the rest.
        let rules = [l.servers_failover_rule1(), l.servers_failover_rule2()].map(|s| {
            let s = format!("> {s}");
            wrapped(&p, &s, mono(11.0), c.text3, WIDTH, 2, 16.0, 0.0)
        });
        let foot = rules.iter().map(|g| g.size().y).sum::<f32>() + 3.0;
        let mut y = BOTTOM - foot;
        let list = Rect::from_min_max(pos2(LEFT, top + 24.0), pos2(LEFT + WIDTH, y - 10.0));
        for galley in rules {
            let h = galley.size().y;
            p.galley(pos2(LEFT, y), galley, c.text3);
            y += h + 3.0;
        }

        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    for (i, server) in cfg.servers.iter().enumerate() {
                        let is_active = active_id.as_deref() == Some(server.id.as_str());
                        if let Some(a) = self.card(ui, f, i, server, is_active, connected) {
                            act = Some(a);
                        }
                    }
                    if full {
                        limit_card(ui, c, l);
                    } else if add_card(ui, c, l) {
                        self.open = Some(Open::add(false));
                    }
                });
        });

        let side = Rect::from_min_max(pos2(680.0, top), pos2(RIGHT, BOTTOM));
        sync_card(ui, f, side);

        if let Some(open) = self.open.take() {
            let carrying = active_id.as_deref().filter(|_| connected);
            match server_dialogs::show(ui.ctx(), c, l, cfg, carrying, open) {
                Outcome::Stay(open) => self.open = Some(open),
                Outcome::Close => {}
                Outcome::Save(config) => act = Some(Act::Save(config)),
            }
        }
        act
    }

    /// Import and paste, at the top right. "Test servers" is v1.1.
    fn buttons(&mut self, ui: &mut Ui, f: &Frame, full: bool) {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let ready = !full && f.snapshot.link == Link::Ready;

        let word = l.servers_action_paste_config();
        let w = form::cta_width(&p, word, 40.0);
        let paste = rect(RIGHT - w, 58.0, w, 40.0);
        form::cta(&p, c, paste, word, pixel::PLUS, ready);
        if ready && area(ui, paste, "paste", word).clicked() {
            self.open = Some(Open::add(true));
        }

        let word = l.servers_action_import_link();
        let w = form::outline_width(&p, word, true);
        let import = rect(paste.left() - 10.0 - w, 58.0, w, 40.0);
        let pressed = ready && area(ui, import, "import", word).clicked();
        let over = ui.rect_contains_pointer(import);
        let icon = Some(pixel::LINK);
        let edge = c.control_border;
        form::outline(&p, c, import, word, icon, edge, over, ready);
        if pressed {
            self.open = Some(Open::add(false));
        }
    }

    fn card(
        &mut self,
        ui: &mut Ui,
        f: &Frame,
        index: usize,
        server: &Server,
        is_active: bool,
        connected: bool,
    ) -> Option<Act> {
        let c = f.c;
        let l = f.lang;
        let r = form::row(ui, 84.0);
        let p = ui.painter().clone();
        let mut act = None;

        // The active profile has a 2 px blue edge and a glow from its left end.
        if is_active {
            let glow = Glow {
                at: (0.06, 0.5),
                reach: (300.0, 150.0),
                color: c.accent_text,
                alpha: 0.12,
            };
            paint::card(&p, r, c, c.accent_text, &[glow]);
            let edge = Stroke::new(2.0, c.accent_text);
            p.rect_stroke(r, 16.0, edge, StrokeKind::Inside);
        } else {
            paint::card(&p, r, c, c.surface2, &[]);
        }

        let tile = rect(r.left() + 12.0, r.center().y - 14.0, 28.0, 28.0);
        p.rect_filled(tile, 8.0, c.surface2);
        let order = (index + 1).to_string();
        let mid = tile.center();
        let center = Align2::CENTER_CENTER;
        text(&p, mid, center, &order, bold(12.0), c.text2, 0.0);

        let code = server.country_code.to_ascii_uppercase();
        let country = if code.is_empty() {
            String::new()
        } else {
            country_name(l, &code)
        };
        let flag = rect(tile.right() + 14.0, r.center().y - 12.0, 36.0, 24.0);
        if flags::flag(&p, flag.min, 3.0, &code) {
            let edge = Stroke::new(1.0, c.control_border);
            p.rect_stroke(flag, 0.0, edge, StrokeKind::Outside);
        } else {
            empty_flag(&p, c, flag);
        }

        // The buttons on the right, from the edge inwards.
        let locked = !is_active && connected;
        let can_delete = !is_active && !connected;
        let button = |from: f32| rect(r.right() - from - 40.0, r.center().y - 20.0, 40.0, 40.0);
        let delete = l.dlg_delete_btn(&server.id);
        let at = ("delete", index);
        if form::icon_button(ui, c, button(10.0), at, &delete, pixel::TRASH, can_delete) {
            self.open = Some(Open::Delete(server.id.clone()));
        }
        let edit = l.dlg_edit_title(&server.id);
        let at = ("edit", index);
        if form::icon_button(ui, c, button(54.0), at, &edit, pixel::EDIT, true) {
            self.open = Some(Open::edit(server.clone(), l));
        }
        let mut right = button(54.0).left() - 8.0;
        if !is_active {
            let word = l.servers_action_use();
            let extra = if locked { 20.0 } else { 0.0 };
            let w = paint::pill_width(&p, word, bold(12.0), 14.0) + extra;
            let pill = rect(right - w, r.center().y - 18.0, w, 36.0);
            if locked {
                p.rect_filled(pill, 18.0, c.surface2);
                let at = rect(pill.left() + 12.0, pill.center().y - 7.0, 14.0, 14.0);
                pixel::icon(&p, at, pixel::LOCK, c.text3);
                let at = pos2(pill.left() + 32.0, pill.center().y);
                text(&p, at, Align2::LEFT_CENTER, word, bold(12.0), c.text3, 0.0);
                form::off_button(ui, pill, ("locked", index), word)
                    .on_hover_text(l.servers_action_disconnect_first());
            } else {
                let response = area(ui, pill, ("use", index), word);
                let edge = c.control_border;
                form::outline(&p, c, pill, word, None, edge, response.hovered(), true);
                if response.clicked() {
                    act = Some(Act::Choose(server.id.clone()));
                }
            }
            right = pill.left() - 8.0;
        }

        let x = flag.right() + 14.0;
        let name = if server.display_name.is_empty() {
            &server.id
        } else {
            &server.display_name
        };
        let badge = match (is_active, connected) {
            (false, _) => None,
            (true, true) => Some(l.servers_active_connected()),
            (true, false) => Some(l.servers_active()),
        };
        let badge_w = badge.map_or(0.0, |b| paint::pill_width(&p, b, bold(10.0), 7.0) + 16.0);
        let room = right - x;
        let y = r.top() + 22.0;
        let wide = line(&p, x, y, name, semibold(15.0), c.text, room - badge_w);
        if let Some(badge) = badge {
            let at = rect(x + wide + 8.0, r.top() + 12.0, badge_w, 20.0);
            p.rect_filled(at, 6.0, c.connected.soft);
            p.circle_filled(pos2(at.left() + 10.0, at.center().y), 3.0, c.accent);
            let from = pos2(at.left() + 17.0, at.center().y);
            let align = Align2::LEFT_CENTER;
            text(&p, from, align, badge, bold(10.0), c.accent_text, 0.0);
        }
        let mut second = server.id.clone();
        if !country.is_empty() {
            second = format!("{second} · {country}");
        }
        line(&p, x, r.top() + 44.0, &second, mono(11.0), c.text2, room);
        let third = format!("{}:{} · VLESS + Reality", server.address, server.port);
        line(&p, x, r.top() + 62.0, &third, mono(11.0), c.text3, room);
        act
    }
}

/// The checker of a country without a flag.
fn empty_flag(p: &Painter, c: &Colors, r: Rect) {
    p.rect_filled(r, 0.0, c.surface2);
    let ink = c.control_border.gamma_multiply(0.4);
    let cells = (0..4).flat_map(|y| (0..6).map(move |x| (x, y)));
    pixel::blocks(
        p,
        cells.filter(|(x, y)| (x + y) % 2 == 0).map(|(x, y)| {
            let at = r.min + vec2(x as f32 * 6.0, y as f32 * 6.0);
            (Rect::from_min_size(at, vec2(6.0, 6.0)), ink)
        }),
    );
    let edge = Stroke::new(1.0, c.control_border);
    p.rect_stroke(r, 0.0, edge, StrokeKind::Outside);
}

fn locked_banner(ui: &mut Ui, f: &Frame, top: f32, id: &str) -> bool {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter().clone();
    let r = rect(LEFT, top, RIGHT - LEFT, 40.0);
    p.rect_filled(r, 12.0, paint::glass_fill(c));
    p.rect_stroke(r, 12.0, Stroke::new(1.0, f.edge), StrokeKind::Inside);
    let at = rect(r.left() + 14.0, r.center().y - 9.0, 18.0, 18.0);
    pixel::icon(&p, at, pixel::LOCK, c.text2);
    let word = l.servers_action_disconnect_link();
    let w = paint::pill_width(&p, word, bold(11.0), 8.0);
    let button = rect(r.right() - 6.0 - w, r.top() + 6.0, w, 28.0);
    let note = l.servers_locked_banner(id);
    let room = button.left() - r.left() - 52.0;
    let x = r.left() + 42.0;
    line(&p, x, r.center().y, &note, sans(12.0), c.text2, room);
    let response = area(ui, button, "disconnect", word);
    let at = button.center();
    text(&p, at, Align2::CENTER_CENTER, word, bold(11.0), c.text, 0.0);
    response.clicked()
}

fn dashed(p: &Painter, r: Rect, color: Color32) {
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    let stroke = Stroke::new(1.0, color);
    p.extend(Shape::dashed_line(&corners, stroke, 4.0, 4.0));
}

/// The empty slot that adds a server. True when pressed.
fn add_card(ui: &mut Ui, c: &Colors, l: Lang) -> bool {
    let r = form::row(ui, 68.0);
    let p = ui.painter().clone();
    let response = area(ui, r, "add", l.servers_add_card_title());
    p.rect_filled(r, 0.0, c.bg);
    paint::dots(&p, r.shrink(4.0), c.surface2);
    let edge = if response.hovered() {
        c.control_border
    } else {
        c.divider
    };
    dashed(&p, r, edge);
    let tile = rect(r.left() + 16.0, r.center().y - 20.0, 40.0, 40.0);
    p.rect_filled(tile, 12.0, c.surface2);
    let ink = Rect::from_center_size(tile.center(), vec2(20.0, 20.0));
    pixel::icon(&p, ink, pixel::PLUS, c.text);
    let x = tile.right() + 14.0;
    let title = l.servers_add_card_title();
    let about = format!("> {}", l.servers_add_card_subtitle());
    // The words sit on the plain fill, clear of the dots.
    let wide = paint::pill_width(&p, &about, mono(11.0), 4.0).max(paint::pill_width(
        &p,
        title,
        semibold(14.0),
        4.0,
    ));
    p.rect_filled(rect(x - 4.0, r.top() + 14.0, wide, 40.0), 0.0, c.bg);
    let room = r.right() - x - 16.0;
    line(&p, x, r.top() + 24.0, title, semibold(14.0), c.text, room);
    line(&p, x, r.top() + 44.0, &about, mono(11.0), c.text3, room);
    response.clicked()
}

fn limit_card(ui: &mut Ui, c: &Colors, l: Lang) {
    let r = form::row(ui, 68.0);
    let p = ui.painter().clone();
    dashed(&p, r, c.divider);
    let tile = rect(r.left() + 16.0, r.center().y - 20.0, 40.0, 40.0);
    p.rect_filled(tile, 12.0, c.surface);
    let ink = Rect::from_center_size(tile.center(), vec2(20.0, 20.0));
    pixel::icon(&p, ink, pixel::PLUS, c.control_border);
    let x = tile.right() + 14.0;
    let title = l.servers_add_card_title();
    let room = r.right() - x - 16.0;
    let ink = c.control_border;
    line(&p, x, r.top() + 24.0, title, semibold(14.0), ink, room);
    p.rect_filled(rect(x, r.top() + 41.0, 6.0, 6.0), 0.0, c.transition.dot);
    let limit = l.servers_limit_reached();
    let at = x + 14.0;
    let ink = c.transition.text;
    line(&p, at, r.top() + 44.0, limit, sans(12.0), ink, room - 14.0);
}

/// Unpaired and quiet: pairing arrives with sync (F5), so nothing answers yet.
fn sync_card(ui: &mut Ui, f: &Frame, r: Rect) {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter().clone();
    paint::card(&p, r, c, f.edge, &[]);
    let x = r.left() + 16.0;
    let width = r.width() - 32.0;
    let title = format!("> {}", l.sync_title());
    label(&p, x, r.top() + 25.0, &title, c.text2);
    let badge = l.sync_e2_e_badge();
    let w = paint::pill_width(&p, badge, bold(10.0), 8.0) + 18.0;
    let at = rect(r.right() - 16.0 - w, r.top() + 14.0, w, 22.0);
    p.rect_filled(at, 6.0, c.surface2);
    let icon = rect(at.left() + 6.0, at.center().y - 7.0, 14.0, 14.0);
    pixel::icon(&p, icon, pixel::LOCK, c.text2);
    let from = pos2(at.left() + 24.0, at.center().y);
    let align = Align2::LEFT_CENTER;
    text(&p, from, align, badge, bold(10.0), c.text2, 0.0);

    let unit = rect(x, r.top() + 46.0, width, 64.0);
    p.rect_filled(unit, 12.0, c.bg);
    let tile = rect(unit.left() + 12.0, unit.center().y - 20.0, 40.0, 40.0);
    p.rect_filled(tile, 10.0, c.surface2);
    let ink = Rect::from_center_size(tile.center(), vec2(24.0, 24.0));
    pixel::icon(&p, ink, pixel::LAPTOP, c.text);
    let tx = tile.right() + 12.0;
    let name = l.split_laptop();
    let y = unit.top() + 22.0;
    let wide = line(&p, tx, y, name, semibold(14.0), c.text, 110.0);
    let chip = l.sync_this_unit();
    let cw = paint::pill_width(&p, chip, bold(9.0), 6.0) + 4.0;
    let at = rect(tx + wide + 8.0, unit.top() + 13.0, cw, 18.0);
    p.rect_filled(at, 5.0, c.text);
    let mid = at.center();
    text(&p, mid, Align2::CENTER_CENTER, chip, bold(9.0), c.bg, 0.7);
    let none = l.sync_not_paired();
    let room = unit.right() - tx - 8.0;
    line(&p, tx, unit.top() + 44.0, none, mono(11.0), c.text3, room);

    let heading = l.sync_device_name_label();
    label(&p, x, unit.bottom() + 20.0, heading, c.text2);
    let input = rect(x, unit.bottom() + 30.0, width, 44.0);
    notch(&p, input, 8.0, c.control_border.gamma_multiply(0.5));
    notch(&p, input.shrink(1.0), 8.0, c.surface);
    let at = pos2(x + 14.0, input.center().y);
    text(&p, at, align, ">", bold(14.0), c.text3, 0.0);
    let (at, y) = (x + 30.0, input.center().y);
    line(&p, at, y, name, sans(14.0), c.text3, width - 40.0);

    let button = rect(x, input.bottom() + 12.0, width, 44.0);
    form::cta(&p, c, button, l.sync_action_pair(), pixel::LINK, false);
    let after = wrapped(
        &p,
        l.sync_pair_hint(),
        mono(11.0),
        c.text3,
        width,
        6,
        16.0,
        0.0,
    );
    p.galley(pos2(x, button.bottom() + 12.0), after, c.text3);

    let notes = [l.sync_encrypted_hint(), l.sync_no_other_devices_hint()].map(|s| {
        let s = format!("> {s}");
        wrapped(&p, &s, mono(10.0), c.text3, width, 2, 14.0, 0.0)
    });
    let foot = notes.iter().map(|g| g.size().y).sum::<f32>() + 3.0;
    let mut y = r.bottom() - 16.0 - foot;
    p.hline(x..=x + width, y - 8.0, Stroke::new(1.0, c.divider));
    for galley in notes {
        let h = galley.size().y;
        p.galley(pos2(x, y), galley, c.text3);
        y += h + 3.0;
    }
}
