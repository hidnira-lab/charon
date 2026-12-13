//! The Split tunnel screen, placed as on the SplitDesktop board: the composer
//! and the list of rules on the left, the mode and the route map on the right.
//! What it says is decided in [`crate::split_view`].

use crate::client::Snapshot;
use crate::config_edit::{self, MAX_RULES};
use crate::form::{self, Field};
use crate::paint::{self, bold, label, line, mono, sans, semibold, wrapped};
use crate::shell::{area, rect, text};
use crate::split_view::{self, SplitView};
use crate::theme::Colors;
use crate::tr::Lang;
use crate::{flags, pixel};
use charon_core::proto::{Config, Phase, RuleKind, SplitMode};
use eframe::egui::{
    self, Align2, Color32, Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    pub snapshot: &'a Snapshot,
    pub edge: Color32,
}

pub enum Act {
    Save(Config),
    /// Disconnect and connect again, so the new rules apply.
    Reconnect,
}

#[derive(Default)]
pub struct Split {
    typed: String,
    cidr: bool,
    /// The rules changed while the tunnel was up: what waits for the next
    /// connect, as the list shows it.
    pending: Option<Vec<String>>,
}

const LEFT: f32 = 96.0;
const RIGHT: f32 = 1000.0;
const BOTTOM: f32 = 748.0;
/// Where the right column starts (board: 316 px wide, 16 px gap).
const SIDE: f32 = 684.0;

fn up(s: &Snapshot) -> bool {
    matches!(s.status.phase(), Phase::Up | Phase::Verifying)
}

fn kind(cidr: bool) -> RuleKind {
    if cidr {
        RuleKind::RuleCidr
    } else {
        RuleKind::RuleDomain
    }
}

impl Split {
    fn save(&mut self, f: &Frame, config: Config, changed: Option<String>) -> Act {
        if up(f.snapshot) {
            self.pending.get_or_insert_default().extend(changed);
        }
        Act::Save(config)
    }

    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        // A new session reads the rules again.
        if !up(f.snapshot) {
            self.pending = None;
        }
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let cfg = &f.snapshot.config;
        let only = config_edit::mode(cfg) == SplitMode::SplitOnlyListed;
        let view = SplitView::of(l, up(f.snapshot), only, config_edit::rules(cfg));
        let server = dial_server(f.snapshot);

        let title = format!("> {}", l.split_count_title(&view.count_line));
        label(&p, LEFT, 61.0, &title, c.text3);
        let at = pos2(LEFT, 86.0);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            l.split_title(),
            semibold(22.0),
            c.text,
            -0.33,
        );
        let subtitle = if only {
            l.split_subtitle_only_listed()
        } else {
            l.split_subtitle_all_except()
        };
        let at = pos2(RIGHT, 89.0);
        text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            subtitle,
            mono(11.0),
            c.text3,
            0.0,
        );

        let mut act = None;
        let mut top = 115.0;
        if self.pending.is_some() {
            if pending_banner(ui, f, top) {
                self.pending = None;
                act = Some(Act::Reconnect);
            }
            top += 54.0;
        }

        let (composed, coverer) = self.composer(ui, f, top, &server.0);
        act = act.or(composed);
        act = act.or(self.list(ui, f, top + 150.0, &server.0, &view.tally, coverer));
        act = act.or(self.route_map(ui, f, rect(SIDE, top, 316.0, 632.0 - top), &view, &server));
        windows_card(ui, f, rect(SIDE, 644.0, 316.0, BOTTOM - 644.0));
        act
    }

    /// The card that adds a rule. Also tells which rule covers the typed text,
    /// so the list can mark it.
    fn composer(
        &mut self,
        ui: &mut Ui,
        f: &Frame,
        top: f32,
        server: &str,
    ) -> (Option<Act>, Option<String>) {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let cfg = &f.snapshot.config;
        let only = config_edit::mode(cfg) == SplitMode::SplitOnlyListed;
        let card = rect(LEFT, top, 572.0, 138.0);
        paint::card(&p, card, c, f.edge, &[]);

        // Domain, IP, and the greyed App of Android.
        let kinds = [
            (l.split_type_domain(), pixel::GLOBE),
            (l.split_type_ip_cidr(), pixel::HASH),
            (l.split_type_app(), pixel::LOCK),
        ];
        let widths = kinds.map(|(name, _)| paint::pill_width(&p, name, bold(11.0), 10.0) + 20.0);
        let track = rect(108.0, top + 12.0, widths.iter().sum::<f32>() + 10.0, 36.0);
        p.rect_filled(track, 10.0, c.surface2);
        let mut x = track.left() + 3.0;
        for (i, ((name, icon), w)) in kinds.into_iter().zip(widths).enumerate() {
            let r = rect(x, top + 15.0, w, 30.0);
            x += w + 2.0;
            let picked = i < 2 && (i == 1) == self.cidr;
            let ink = if i == 2 {
                let response = ui.interact(r, ui.scope_id().with("app"), Sense::hover());
                response.on_hover_text(l.split_app_android_only());
                c.text3.gamma_multiply(0.6)
            } else {
                if area(ui, r, ("kind", i), name).clicked() {
                    self.cidr = i == 1;
                }
                if picked {
                    p.rect_filled(r, 7.0, c.text);
                    c.bg
                } else {
                    c.text2
                }
            };
            let at = rect(r.left() + 10.0, r.center().y - 7.0, 14.0, 14.0);
            pixel::icon(&p, at, icon, ink);
            let at = pos2(r.left() + 30.0, r.center().y);
            text(&p, at, Align2::LEFT_CENTER, name, bold(11.0), ink, 0.6);
        }

        let tag = if only {
            l.split_tag_use_tunnel()
        } else {
            l.split_tag_go_direct()
        };
        let shown = text(
            &p,
            pos2(card.right() - 12.0, top + 30.0),
            Align2::RIGHT_CENTER,
            tag,
            bold(10.0),
            c.text3,
            0.8,
        );
        let icon = if only { pixel::NAV_SPLIT } else { pixel::WIFI };
        let at = rect(shown.left() - 20.0, top + 23.0, 14.0, 14.0);
        pixel::icon(&p, at, icon, c.text3);

        let rules = config_edit::rules(cfg);
        let kind = kind(self.cidr);
        let full = rules.len() >= MAX_RULES;
        let button_w = form::cta_width(&p, l.split_add_rule_btn(), 44.0);
        let button = rect(card.right() - 12.0 - button_w, top + 58.0, button_w, 44.0);
        let input = Rect::from_min_max(
            pos2(108.0, top + 58.0),
            pos2(button.left() - 8.0, top + 102.0),
        );
        let coverer = split_view::conflict(&self.typed, kind, rules);
        let hint = if self.cidr {
            l.split_cidr_placeholder()
        } else {
            l.split_domain_placeholder()
        };
        let field = form::field(
            ui,
            c,
            input,
            &mut self.typed,
            Field {
                name: l.split_domain_label(),
                hint,
                monospace: true,
                warn: coverer.is_some(),
                ..Default::default()
            },
        );
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

        // The text may have just changed.
        let coverer = split_view::conflict(&self.typed, kind, rules);
        let can = !full && coverer.is_none() && split_view::valid(&self.typed, kind);
        form::cta(
            &p,
            c,
            button,
            l.split_add_rule_btn(),
            pixel::PLUS,
            !full && coverer.is_none(),
        );
        let pressed = area(ui, button, "add", l.split_add_rule_btn()).clicked();

        let under = rect(108.0, top + 110.0, card.width() - 24.0, 20.0);
        let y = under.center().y - 2.0;
        if full {
            p.rect_filled(rect(under.left(), y - 3.0, 6.0, 6.0), 0.0, c.transition.dot);
            line(
                &p,
                under.left() + 14.0,
                y,
                l.split_limit_reached(),
                sans(12.0),
                c.transition.text,
                under.width() - 14.0,
            );
        } else if let Some(by) = &coverer {
            p.rect_filled(rect(under.left(), y - 6.0, 8.0, 8.0), 0.0, c.transition.dot);
            line(
                &p,
                under.left() + 16.0,
                y - 2.0,
                &l.split_conflict_title(by),
                sans(12.0),
                c.text,
                under.width() - 16.0,
            );
            let hint = format!("> {}", l.split_conflict_hint(by));
            line(
                &p,
                under.left(),
                y + 14.0,
                &hint,
                mono(11.0),
                c.text3,
                under.width(),
            );
        } else {
            let consequence = if only {
                l.split_consequence_tunnel(server)
            } else {
                l.split_consequence_direct().into()
            };
            line(
                &p,
                under.left(),
                y,
                &format!("> {consequence}"),
                mono(11.0),
                c.text3,
                under.width(),
            );
        }

        let mut act = None;
        if (pressed || enter) && can && f.snapshot.link == crate::client::Link::Ready {
            let rule = split_view::new_rule(&self.typed, kind);
            let shown = split_view::shown(&rule);
            let mut next = cfg.clone();
            if config_edit::add_rule(&mut next, rule) {
                self.typed.clear();
                act = Some(self.save(f, next, Some(shown)));
            }
        }
        (act, coverer)
    }

    fn list(
        &mut self,
        ui: &mut Ui,
        f: &Frame,
        top: f32,
        server: &str,
        tally: &str,
        coverer: Option<String>,
    ) -> Option<Act> {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let cfg = &f.snapshot.config;
        let only = config_edit::mode(cfg) == SplitMode::SplitOnlyListed;
        let card = rect(LEFT, top, 572.0, BOTTOM - top);
        paint::card(&p, card, c, f.edge, &[]);

        let name = if only {
            l.split_tunnel_list()
        } else {
            l.split_direct_list()
        };
        label(&p, 112.0, top + 21.0, &format!("> {name}"), c.text2);
        let at = pos2(card.right() - 16.0, top + 21.0);
        text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            tally,
            mono(10.0),
            c.text3,
            0.0,
        );

        // The notes at the foot, wrapped, so the list takes what is left.
        let notes = [
            l.split_note_resolved(),
            l.split_note_ip_match(),
            l.split_note_mode_list(),
            l.split_note_sync(),
        ]
        .map(|s| {
            let s = format!("> {s}");
            wrapped(&p, &s, mono(10.0), c.text3, 540.0, 2, 15.0, 0.0)
        });
        let foot = notes.iter().map(|g| g.size().y).sum::<f32>();
        let divider = card.bottom() - 20.0 - foot;
        p.hline(
            108.0..=card.right() - 12.0,
            divider,
            Stroke::new(1.0, c.divider),
        );
        let mut y = divider + 10.0;
        for galley in notes {
            let h = galley.size().y;
            p.galley(pos2(112.0, y), galley, c.text3);
            y += h;
        }

        let space = Rect::from_min_max(
            pos2(108.0, top + 38.0),
            pos2(card.right() - 12.0, divider - 10.0),
        );
        let rules = config_edit::rules(cfg);
        if rules.is_empty() {
            empty_list(&p, c, l, space, only, server);
            return None;
        }
        let mut remove = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                ui,
                57.0,
                rules.len(),
                |ui, range| {
                    for i in range {
                        let rule = &rules[i];
                        let shown = split_view::shown(rule);
                        let r = form::row(ui, 57.0);
                        let pending = self
                            .pending
                            .as_ref()
                            .is_some_and(|list| list.contains(&shown));
                        let marked = pending || coverer.as_ref() == Some(&shown);
                        let edge = if marked {
                            c.transition.dot.gamma_multiply(0.4)
                        } else {
                            c.surface2
                        };
                        let p = ui.painter().clone();
                        p.rect_filled(r, 12.0, c.bg);
                        let stroke = Stroke::new(1.0, edge);
                        p.rect_stroke(r, 12.0, stroke, StrokeKind::Inside);
                        let tile = rect(r.left() + 10.0, r.center().y - 18.0, 36.0, 36.0);
                        p.rect_filled(tile, 10.0, c.surface);
                        let icon = match rule.kind() {
                            RuleKind::RuleDomain => pixel::GLOBE,
                            _ => pixel::HASH,
                        };
                        let ink = Rect::from_center_size(tile.center(), vec2(20.0, 20.0));
                        pixel::icon(&p, ink, icon, c.text);
                        let x = tile.right() + 12.0;
                        let room = r.right() - 56.0 - x;
                        let wide = line(&p, x, r.top() + 19.0, &shown, bold(13.0), c.text, room);
                        if pending {
                            let badge = l.split_next_connect();
                            let w = paint::pill_width(&p, badge, bold(9.0), 6.0) + 4.0;
                            let at = rect(x + wide + 8.0, r.top() + 10.0, w, 18.0);
                            p.rect_filled(at, 5.0, c.transition.soft);
                            let mid = at.center();
                            let ink = c.transition.text;
                            text(&p, mid, Align2::CENTER_CENTER, badge, bold(9.0), ink, 0.7);
                        }
                        let about = format!("> {}", split_view::describe(rule, l));
                        line(&p, x, r.top() + 38.0, &about, mono(11.0), c.text3, room);
                        let trash = rect(r.right() - 48.0, r.center().y - 20.0, 40.0, 40.0);
                        let name = l.split_remove_rule(&shown);
                        if form::icon_button(ui, c, trash, ("rule", i), &name, pixel::TRASH, true) {
                            remove = Some(i);
                        }
                    }
                },
            );
        });
        let index = remove?;
        let mut next = cfg.clone();
        config_edit::remove_rule(&mut next, index).then(|| self.save(f, next, None))
    }

    fn route_map(
        &mut self,
        ui: &mut Ui,
        f: &Frame,
        card: Rect,
        view: &SplitView,
        server: &(String, String),
    ) -> Option<Act> {
        let c = f.c;
        let l = f.lang;
        let p = ui.painter().clone();
        let cfg = &f.snapshot.config;
        let mode = config_edit::mode(cfg);
        let live = up(f.snapshot);
        paint::card(&p, card, c, f.edge, &[]);
        let x = card.left() + 14.0;
        let width = card.width() - 28.0;
        let top = card.top();

        let title = format!("> {}", l.split_tunnel_mode_title());
        label(&p, x, top + 21.0, &title, c.text2);
        let mut act = None;
        let options = [
            (
                SplitMode::SplitAllExceptListed,
                l.split_mode_all_except(),
                l.split_mode_all_except_desc(),
            ),
            (
                SplitMode::SplitOnlyListed,
                l.split_mode_only_listed(),
                l.split_mode_only_listed_desc(),
            ),
        ];
        for (i, (option, name, about)) in options.into_iter().enumerate() {
            let r = rect(x, top + 39.0 + 58.0 * i as f32, width, 52.0);
            let picked = mode == option;
            let response = area(ui, r, ("mode", i), name);
            let edge = if picked {
                p.rect_filled(r, 12.0, c.bg);
                Stroke::new(2.0, c.text)
            } else {
                Stroke::new(1.0, c.divider)
            };
            p.rect_stroke(r, 12.0, edge, StrokeKind::Inside);
            let mark = rect(r.left() + 12.0, r.center().y - 8.0, 16.0, 16.0);
            let ink = if picked { c.text } else { c.control_border };
            p.rect_stroke(mark, 4.0, Stroke::new(2.0, ink), StrokeKind::Inside);
            if picked {
                let dot = Rect::from_center_size(mark.center(), vec2(6.0, 6.0));
                p.rect_filled(dot, 0.0, c.accent);
            }
            let tx = mark.right() + 10.0;
            let room = r.right() - 10.0 - tx;
            let ink = if picked { c.text } else { c.text2 };
            line(&p, tx, r.top() + 18.0, name, semibold(13.0), ink, room);
            line(&p, tx, r.top() + 36.0, about, mono(10.0), c.text3, room);
            if response.clicked() {
                let mut next = cfg.clone();
                if config_edit::set_mode(&mut next, option) {
                    act = Some(self.save(f, next, None));
                }
            }
        }
        let note = format!("> {}", l.split_next_connect_note());
        line(&p, x, top + 163.0, &note, mono(10.0), c.text3, width);
        p.hline(x..=x + width, top + 180.0, Stroke::new(1.0, c.divider));
        let title = format!("> {}", l.split_where_traffic_goes());
        label(&p, x, top + 198.0, &title, c.text2);

        let unit = rect(x, top + 215.0, width, 40.0);
        p.rect_filled(unit, 12.0, c.bg);
        let at = rect(x + 12.0, unit.center().y - 10.0, 20.0, 20.0);
        pixel::icon(&p, at, pixel::LAPTOP, c.text);
        let at = pos2(x + 42.0, unit.center().y);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            l.split_laptop(),
            semibold(13.0),
            c.text,
            0.0,
        );
        let at = pos2(unit.right() - 12.0, unit.center().y);
        text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            l.split_this_unit(),
            bold(10.0),
            c.text3,
            0.8,
        );

        let gap = 8.0;
        let half = (width - gap) / 2.0;
        let boxes = top + 301.0;
        fork(
            &p,
            c,
            x,
            width,
            unit.bottom(),
            boxes,
            live,
            &view.count_line,
        );

        let tunnel = Rect::from_min_max(pos2(x, boxes), pos2(x + half, card.bottom() - 14.0));
        let direct = Rect::from_min_max(
            pos2(x + half + gap, boxes),
            pos2(x + width, card.bottom() - 14.0),
        );
        // The tunnel half is quiet while nothing flows through it.
        let dim = if live { 1.0 } else { 0.7 };
        let border = if live {
            c.accent
        } else {
            c.control_border.gamma_multiply(0.6)
        };
        let ink = if live { c.accent_text } else { c.text3 };
        destination(
            ui,
            c,
            tunnel,
            border,
            |p, at| {
                let mut x = at.x;
                if flags::flag(p, pos2(x, at.y - 8.0), 2.0, &server.1) {
                    x += 30.0;
                }
                text(
                    p,
                    pos2(x, at.y),
                    Align2::LEFT_CENTER,
                    l.split_tunnel_tag(),
                    bold(10.0),
                    ink.gamma_multiply(dim),
                    0.8,
                );
            },
            &server.0,
            &view.tun_note,
            &view.tun_list,
            "tunnel",
        );
        destination(
            ui,
            c,
            direct,
            c.divider,
            |p, at| {
                pixel::icon(p, rect(at.x, at.y - 7.0, 14.0, 14.0), pixel::WIFI, c.text2);
                text(
                    p,
                    pos2(at.x + 20.0, at.y),
                    Align2::LEFT_CENTER,
                    l.split_direct_tag(),
                    bold(10.0),
                    c.text2,
                    0.8,
                );
            },
            l.split_your_network(),
            &view.dir_note,
            &view.dir_list,
            "direct",
        );
        act
    }
}

/// The server traffic goes through: its code (the boards never use the name
/// the user gave) and its country.
fn dial_server(s: &Snapshot) -> (String, String) {
    let id = if s.status.active_server_id.is_empty() {
        &s.config.chosen_server_id
    } else {
        &s.status.active_server_id
    };
    let server = s
        .config
        .servers
        .iter()
        .find(|x| x.id == *id)
        .or_else(|| s.config.servers.first());
    server.map_or_else(
        || ("SRV-01".into(), String::new()),
        |x| (x.id.clone(), x.country_code.clone()),
    )
}

fn pending_banner(ui: &mut Ui, f: &Frame, top: f32) -> bool {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter().clone();
    let r = rect(LEFT, top, RIGHT - LEFT, 40.0);
    p.rect_filled(r, 12.0, c.transition.soft);
    p.rect_filled(
        rect(r.left() + 14.0, top + 16.0, 8.0, 8.0),
        0.0,
        c.transition.dot,
    );
    let word = l.split_reconnect_now();
    let w = form::outline_width(&p, word, true);
    let button = rect(r.right() - 6.0 - w, top + 5.0, w, 30.0);
    line(
        &p,
        r.left() + 32.0,
        r.center().y,
        l.split_pending_banner(),
        sans(12.0),
        c.text,
        button.left() - r.left() - 42.0,
    );
    let response = area(ui, button, "reconnect", word);
    let edge = c.transition.dot.gamma_multiply(0.6);
    let icon = Some(pixel::RELOAD);
    form::outline(&p, c, button, word, icon, edge, response.hovered(), true);
    response.clicked()
}

/// The line from this unit down to the rule chip, then the split into the two
/// branches (board: a 90 x 22 chip in a 46 px block).
#[allow(clippy::too_many_arguments)]
fn fork(
    p: &Painter,
    c: &Colors,
    x: f32,
    width: f32,
    top: f32,
    bottom: f32,
    live: bool,
    chip: &str,
) {
    let grey = c.control_border;
    let tunnel = if live {
        c.accent
    } else {
        grey.gamma_multiply(0.6)
    };
    let mid = x + width / 2.0;
    let quarter = (width - 8.0) / 4.0;
    let (left, right) = (x + quarter, x + width - quarter);
    let bar = |a: (f32, f32), b: (f32, f32), color: Color32| {
        p.line_segment([pos2(a.0, a.1), pos2(b.0, b.1)], Stroke::new(2.0, color));
    };
    bar((mid, top), (mid, top + 8.0), grey);
    bar((mid, top + 30.0), (mid, top + 38.0), grey);
    bar((left, top + 38.0), (mid, top + 38.0), tunnel);
    bar((mid, top + 38.0), (right, top + 38.0), grey);
    bar((left, top + 38.0), (left, bottom), tunnel);
    bar((right, top + 38.0), (right, bottom), grey);
    let wide = paint::pill_width(p, chip, bold(10.0), 10.0).max(90.0);
    let r = rect(mid - wide / 2.0, top + 8.0, wide, 22.0);
    p.rect_filled(r, 6.0, c.surface);
    p.rect_stroke(r, 6.0, Stroke::new(1.0, grey), StrokeKind::Inside);
    text(
        p,
        r.center(),
        Align2::CENTER_CENTER,
        chip,
        bold(10.0),
        c.text,
        0.6,
    );
}

#[allow(clippy::too_many_arguments)]
fn destination(
    ui: &mut Ui,
    c: &Colors,
    r: Rect,
    border: Color32,
    head: impl FnOnce(&Painter, egui::Pos2),
    title: &str,
    note: &str,
    entries: &[(String, bool)],
    id: &str,
) {
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 12.0, c.bg);
    p.rect_stroke(r, 12.0, Stroke::new(1.0, border), StrokeKind::Inside);
    let x = r.left() + 10.0;
    let width = r.width() - 20.0;
    head(&p, pos2(x, r.top() + 18.0));
    line(&p, x, r.top() + 40.0, title, semibold(13.0), c.text, width);
    let note = wrapped(&p, note, mono(10.0), c.text2, width, 2, 14.0, 0.0);
    let under = r.top() + 50.0 + note.size().y;
    p.galley(pos2(x, r.top() + 50.0), note, c.text2);
    p.hline(x..=x + width, under + 6.0, Stroke::new(1.0, c.divider));
    let space = Rect::from_min_max(pos2(x, under + 11.0), r.max - vec2(8.0, 8.0));
    if !space.is_positive() {
        return;
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .show_rows(ui, 15.0, entries.len(), |ui, range| {
                for (entry, dim) in &entries[range] {
                    let r = form::row(ui, 15.0);
                    let ink = if *dim { c.control_border } else { c.text };
                    line(
                        ui.painter(),
                        r.left(),
                        r.center().y,
                        entry,
                        mono(11.0),
                        ink,
                        r.width(),
                    );
                }
            });
    });
}

fn empty_list(p: &Painter, c: &Colors, l: Lang, r: Rect, only: bool, server: &str) {
    p.rect_filled(r, 12.0, c.bg);
    paint::dots(p, r.shrink(4.0), c.surface2);
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ];
    let mut outline = corners.to_vec();
    outline.push(r.left_top());
    p.extend(egui::Shape::dashed_line(
        &outline,
        Stroke::new(1.0, c.control_border),
        4.0,
        4.0,
    ));
    let why = if only {
        l.split_empty_tunnel(server)
    } else {
        l.split_empty_direct().into()
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = r.width() - 80.0;
    job.halign = egui::Align::Center;
    job.append(
        &why,
        0.0,
        egui::TextFormat {
            font_id: sans(13.0),
            color: c.text2,
            line_height: Some(19.0),
            ..Default::default()
        },
    );
    let why = p.layout_job(job);
    let height = 48.0 + 10.0 + 20.0 + 6.0 + why.size().y;
    let top = r.center().y - height / 2.0;
    pixel::logo(p, pos2(r.center().x - 24.0, top), 3.0, c.light);
    let at = pos2(r.center().x, top + 68.0);
    text(
        p,
        at,
        Align2::CENTER_CENTER,
        l.split_no_rules_title(),
        semibold(16.0),
        c.text,
        0.0,
    );
    p.galley(pos2(r.center().x, top + 84.0), why, c.text2);
}

/// Windows has no per app rules: says so, with the dithered edge of the board.
fn windows_card(ui: &mut Ui, f: &Frame, r: Rect) {
    let c = f.c;
    let l = f.lang;
    let p = ui.painter().clone();
    p.rect_filled(r, 16.0, c.idle.soft);
    let inside = p.with_clip_rect(rect(r.left(), r.top() + 6.0, 12.0, r.height() - 12.0));
    let rows = (r.height() / 3.0).ceil() as usize;
    pixel::blocks(
        &inside,
        (0..rows).flat_map(|y| {
            (0..4usize).filter(move |x| (x + y) % 2 == 0).map(move |x| {
                let at = r.min + vec2(x as f32 * 3.0, y as f32 * 3.0);
                (Rect::from_min_size(at, vec2(3.0, 3.0)), c.idle.dot)
            })
        }),
    );
    let x = r.left() + 26.0;
    let width = r.width() - 40.0;
    label(
        &p,
        x,
        r.top() + 21.0,
        l.split_info_windows_title(),
        c.idle.text,
    );
    line(
        &p,
        x,
        r.top() + 43.0,
        l.split_info_app_android_only(),
        semibold(14.0),
        c.text,
        width,
    );
    let about = wrapped(
        &p,
        l.split_info_windows_desc(),
        sans(12.0),
        c.text,
        width,
        2,
        16.0,
        0.0,
    );
    p.galley(pos2(x, r.top() + 58.0), about, c.text);
}
