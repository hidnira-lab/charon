//! The Settings screen, placed as on the SettingsDesktop board: failsafe,
//! network, app and quota on the left, the Home greeting and About on the
//! right. Changes are saved as they are made.
//!
//! The cards flow, as their words wrap differently in each language. A card's
//! ground is painted with the height it had on the frame before.

use crate::client::Snapshot;
use crate::form::{self, Action, Dialog, Field, Pressed, segments};
use crate::home_view::{HomeView, country_name};
use crate::paint::{self, bold, label, line, mono, sans, semibold, wrapped};
use crate::prefs::{Language, Prefs, ThemeChoice};
use crate::server_form::{billing_day, quota_cap};
use crate::shell::{area, rect, text};
use crate::telemetry_view as tv;
use crate::theme::{Colors, rgba};
use crate::tr::Lang;
use crate::{flags, glass, home, pixel};
use charon_core::proto::{Config, CountsMode, QuotaPlan, Settings as Rules, UpdateStage};
use charon_core::xrayconfig::resolver_addr;
use eframe::egui::{
    self, Align2, Color32, Context, Painter, Rect, Sense, Stroke, StrokeKind, Ui, pos2,
};

const REPO: &str = "https://github.com/hidnira-lab/charon";
const BLOB: &str = "https://github.com/hidnira-lab/charon/blob/main/v2";

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum LocationStatus {
    Looking,
    Found,
    Denied,
    #[default]
    Unavailable,
}

/// What the window knows about this PC.
#[derive(Clone, Copy, Default)]
pub struct Machine {
    pub at_sign_in: bool,
    pub restarting: bool,
    pub location: LocationStatus,
    /// Windows is in dark mode.
    pub system_dark: bool,
    /// The language Windows is set to.
    pub system_language: Lang,
}

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub view: HomeView<'a>,
    pub edge: Color32,
    pub prefs: &'a Prefs,
    pub machine: Machine,
}

/// A page behind an About row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubPage {
    Updates,
    Privacy,
    Diagnostics,
    Licences,
}

pub enum Act {
    Save(Box<Config>),
    Prefs(Box<Prefs>),
    LaunchAtStartup(bool),
    RestartService,
    Erase,
    Open(SubPage),
    Url(String),
}

#[derive(Default)]
pub struct Settings {
    heights: [f32; 6],
    dns_custom: bool,
    dns: String,
    /// The resolver last seen in the Config, or last sent to it.
    seen_dns: Option<String>,
    name: String,
    name_focus: bool,
    city: String,
    city_focus: bool,
    cap: String,
    cap_focus: bool,
    day: String,
    day_focus: bool,
    erase: bool,
}

/// One setting: its tile, words and state line.
struct Item<'a> {
    icon: &'a str,
    tile: Color32,
    title: &'a str,
    tag: Option<&'a str>,
    desc: &'a str,
    line: &'a str,
    ink: Color32,
}

/// Draws the words of a setting in `width` and gives where they end.
fn item(p: &Painter, c: &Colors, x: f32, y: f32, width: f32, it: &Item) -> f32 {
    let tile = rect(x, y, 32.0, 32.0);
    p.rect_filled(tile, 9.0, c.surface2);
    let at = rect(x + 7.0, y + 7.0, 18.0, 18.0);
    pixel::icon(p, at, it.icon, it.tile);
    let x = x + 46.0;
    let width = width - 46.0;
    let at = pos2(x, y + 9.0);
    let anchor = Align2::LEFT_CENTER;
    let shown = text(p, at, anchor, it.title, semibold(14.0), c.text, 0.0);
    if let Some(tag) = it.tag {
        let w = paint::pill_width(p, tag, bold(9.0), 6.0) + tag.len() as f32 * 0.7;
        let pill = rect(shown.right() + 8.0, y + 1.0, w, 16.0);
        p.rect_filled(pill, 5.0, c.surface2);
        let mid = pill.center();
        text(p, mid, Align2::CENTER_CENTER, tag, bold(9.0), c.text2, 0.7);
    }
    let desc = wrapped(p, it.desc, sans(12.0), c.text2, width, 4, 16.0, 0.0);
    let after = y + 22.0 + desc.size().y;
    p.galley(pos2(x, y + 22.0), desc, c.text2);
    after + 4.0 + state_line(p, x, after + 10.0, width, it.line, it.ink)
}

/// A small square and "> words", the first line centred on `y`. Gives the
/// height the words took.
fn state_line(p: &Painter, x: f32, y: f32, width: f32, words: &str, ink: Color32) -> f32 {
    p.rect_filled(rect(x, y - 3.0, 6.0, 6.0), 0.0, ink);
    let words = format!("> {words}");
    let galley = wrapped(p, &words, mono(11.0), ink, width - 14.0, 2, 14.0, 0.0);
    let height = galley.size().y;
    p.galley(pos2(x + 14.0, y - 7.0), galley, ink);
    height
}

/// An outlined pill button, `right` being its right edge.
#[allow(clippy::too_many_arguments)]
fn pill(
    ui: &Ui,
    c: &Colors,
    right: f32,
    y: f32,
    words: &str,
    ink: Color32,
    edge: Color32,
    on: bool,
) -> bool {
    let p = ui.painter();
    let w = paint::pill_width(p, words, semibold(12.0), 14.0);
    let r = rect(right - w, y, w, 32.0);
    let response = if on {
        area(ui, r, words, words)
    } else {
        form::off_button(ui, r, words, words)
    };
    if on && response.hovered() {
        p.rect_filled(r, 16.0, c.surface2);
    }
    let dim = if on { 1.0 } else { 0.45 };
    let stroke = Stroke::new(1.0, edge.gamma_multiply(dim));
    p.rect_stroke(r, 16.0, stroke, StrokeKind::Inside);
    let mid = r.center();
    let ink = ink.gamma_multiply(dim);
    text(
        p,
        mid,
        Align2::CENTER_CENTER,
        words,
        semibold(12.0),
        ink,
        0.0,
    );
    on && response.clicked()
}

fn divider(p: &Painter, c: &Colors, x: f32, right: f32, y: f32) -> f32 {
    p.hline(x..=right, y + 10.5, Stroke::new(1.0, c.divider));
    y + 21.0
}

/// A field that opens a list: the current choice and a chevron.
fn picker(
    ui: &Ui,
    c: &Colors,
    r: Rect,
    name: &str,
    shown: &str,
    flag: &str,
    on: bool,
) -> egui::Response {
    let p = ui.painter();
    let response = if on {
        area(ui, r, ("picker", name), name)
    } else {
        form::off_button(ui, r, ("picker", name), name)
    };
    crate::shell::notch(p, r, 6.0, if on { c.control_border } else { c.divider });
    let fill = if on { c.bg } else { c.surface };
    crate::shell::notch(p, r.shrink(1.0), 6.0, fill);
    let mut x = r.left() + 10.0;
    if flags::flag(p, pos2(x, r.center().y - 8.0), 2.0, flag) {
        x += 30.0;
    }
    let ink = if on { c.text } else { c.text3 };
    let chevron = r.right() - 20.0;
    line(
        p,
        x,
        r.center().y,
        shown,
        bold(11.0),
        ink,
        chevron - x - 4.0,
    );
    let at = rect(chevron, r.center().y - 6.0, 12.0, 12.0);
    pixel::icon(p, at, pixel::CHEV, if on { c.text2 } else { c.divider });
    response
}

impl Settings {
    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let c = f.c;
        let l = f.view.lang;
        let p = ui.painter().clone();
        let kicker = format!("> {}", l.settings_subtitle());
        label(&p, 96.0, 61.0, &kicker, c.text3);
        let anchor = Align2::LEFT_CENTER;
        let title = l.settings_title();
        let at = pos2(96.0, 86.0);
        text(&p, at, anchor, title, semibold(22.0), c.text, -0.33);
        let hint = l.settings_saved_hint();
        let at = pos2(1000.0, 89.0);
        let anchor = Align2::RIGHT_CENTER;
        text(&p, at, anchor, hint, mono(11.0), c.text3, 0.0);

        let mut act = None;
        let view = rect(96.0, 113.0, 918.0, 635.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(view), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.set_clip_rect(view);
            egui::ScrollArea::vertical()
                .id_salt("settings")
                .auto_shrink(false)
                .show(ui, |ui| {
                    let top = ui.cursor().top();
                    let before = self.heights;
                    let mut left = top;
                    left = self.failsafe(ui, f, left, &mut act) + 12.0;
                    left = self.network(ui, f, left, &mut act) + 12.0;
                    left = self.app(ui, f, left, &mut act) + 12.0;
                    left = self.quota(ui, f, left, &mut act);
                    let right = self.greeting(ui, f, top, &mut act) + 14.0;
                    let right = self.about(ui, f, right, &mut act);
                    let end = pos2(1000.0, left.max(right));
                    ui.allocate_rect(Rect::from_min_max(pos2(96.0, top), end), Sense::hover());
                    if before != self.heights {
                        ui.ctx().request_repaint();
                    }
                });
        });
        if self.erase {
            self.confirm(ui.ctx(), f, &mut act);
        }
        act
    }

    /// The ground of card `i` and its kicker. Content starts at the returned y.
    fn card(&self, ui: &Ui, f: &Frame, i: usize, r: Rect, kicker: &str, meta: &str) -> f32 {
        let c = f.c;
        let p = ui.painter();
        let ground = Rect::from_min_size(r.min, egui::vec2(r.width(), self.heights[i]));
        if self.heights[i] > 0.0 {
            paint::card(p, ground, c, f.edge, &[]);
        }
        let head = format!("> {kicker}");
        label(p, r.left() + 16.0, r.top() + 20.0, &head, c.text2);
        if !meta.is_empty() {
            let at = pos2(r.right() - 16.0, r.top() + 20.0);
            let anchor = Align2::RIGHT_CENTER;
            text(p, at, anchor, meta, bold(10.0), c.text3, 0.8);
        }
        r.top() + 36.0
    }

    fn rules(f: &Frame) -> Rules {
        f.view.snapshot.config.settings.clone().unwrap_or_default()
    }

    fn with_rules(f: &Frame, change: impl FnOnce(&mut Rules)) -> Act {
        let mut config = f.view.snapshot.config.clone();
        change(config.settings.get_or_insert_default());
        Act::Save(Box::new(config))
    }

    fn failsafe(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let rules = Self::rules(f);
        let armed = u8::from(rules.kill_switch) + u8::from(rules.auto_reconnect);
        let r = rect(96.0, top, 588.0, 0.0);
        let meta = l.settings_failsafe_armed(u64::from(armed));
        let mut y = self.card(ui, f, 0, r, l.settings_failsafe_title(), "");
        let p = ui.painter().clone();
        let at = pos2(668.0, top + 20.0);
        let ink = if armed > 0 { c.accent_text } else { c.text3 };
        text(&p, at, Align2::RIGHT_CENTER, &meta, bold(10.0), ink, 0.8);

        // The server the auto reconnect goes to after this one.
        let servers = &f.view.snapshot.config.servers;
        let at_now = f
            .view
            .active()
            .and_then(|a| servers.iter().position(|s| s.id == a.id))
            .unwrap_or(0);
        let next = (servers.len() > 1).then(|| {
            let s = &servers[(at_now + 1) % servers.len()];
            if s.display_name.is_empty() {
                s.id.as_str()
            } else {
                s.display_name.as_str()
            }
        });
        let reconnect_line = match (rules.auto_reconnect, next) {
            (false, _) => l.settings_auto_reconnect_disarmed().to_owned(),
            (true, Some(next)) => l.settings_auto_reconnect_armed(next),
            (true, None) => l.settings_auto_reconnect_armed_one().to_owned(),
        };
        let rows = [
            (
                pixel::SHIELD,
                l.settings_kill_switch_title(),
                Some(l.settings_kill_switch_tag()),
                l.settings_kill_switch_desc(),
                if rules.kill_switch {
                    l.settings_kill_switch_armed()
                } else {
                    l.settings_kill_switch_disarmed()
                },
                rules.kill_switch,
            ),
            (
                pixel::RELOAD,
                l.settings_auto_reconnect_title(),
                None,
                l.settings_auto_reconnect_desc(),
                reconnect_line.as_str(),
                rules.auto_reconnect,
            ),
            (
                pixel::HOUSE,
                l.settings_allow_local_title(),
                None,
                l.settings_allow_local_desc(),
                if rules.allow_local_network {
                    l.settings_allow_local_armed()
                } else {
                    l.settings_allow_local_disarmed()
                },
                rules.allow_local_network,
            ),
        ];
        for (i, (icon, title, tag, desc, words, on)) in rows.into_iter().enumerate() {
            if i > 0 {
                y = divider(&p, c, 112.0, 668.0, y);
            }
            let switch = rect(624.0, y + 4.0, 44.0, 24.0);
            if form::switch(ui, c, switch, title, on) {
                *act = Some(Self::with_rules(f, |r| match i {
                    0 => r.kill_switch = !on,
                    1 => r.auto_reconnect = !on,
                    _ => r.allow_local_network = !on,
                }));
            }
            let it = Item {
                icon,
                tile: if on { c.accent_text } else { c.text2 },
                title,
                tag,
                desc,
                line: words,
                ink: if on { c.accent_text } else { c.text3 },
            };
            y = item(&p, c, 112.0, y, 500.0, &it);
        }
        y += 12.0;
        p.hline(112.0..=668.0, y + 0.5, Stroke::new(1.0, c.divider));
        y += 18.0;
        let how = format!("{} ↗", l.settings_how_it_works());
        let at = pos2(668.0, y);
        let anchor = Align2::RIGHT_CENTER;
        let shown = text(&p, at, anchor, &how, bold(11.0), c.accent_text, 0.0);
        if area(ui, shown.expand(4.0), "how", &how).clicked() {
            let url = guide(l, "a7-kill-switch-and-boot.md");
            *act = Some(Act::Url(url));
        }
        let foot = l.settings_failsafe_foot();
        let height = state_line(&p, 112.0, y, shown.left() - 124.0, foot, c.text2);
        let end = y + height + 6.0;
        self.heights[0] = end - top;
        end
    }

    fn network(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let r = rect(96.0, top, 588.0, 0.0);
        let (title, meta) = (l.settings_network_title(), l.settings_network_meta());
        let mut y = self.card(ui, f, 1, r, title, meta);
        let p = ui.painter().clone();

        let saved = Self::rules(f).custom_dns;
        if self.seen_dns.as_deref() != Some(saved.as_str()) {
            self.dns_custom = !saved.is_empty();
            if self.dns_custom {
                self.dns.clone_from(&saved);
            }
            self.seen_dns = Some(saved.clone());
        }
        let valid = resolver_addr(&self.dns).is_some();
        let bad = self.dns_custom && !valid;
        let (words, ink) = if !self.dns_custom {
            (l.settings_dns_line_default(), c.text3)
        } else if valid {
            (l.settings_dns_line_custom(), c.accent_text)
        } else {
            (l.settings_dns_line_bad(), c.transition.text)
        };
        let modes = [l.settings_dns_default(), l.settings_dns_custom()];
        let width = pair_width(&p, modes);
        let track = rect(668.0 - width, y, width, 36.0);
        let picked = usize::from(self.dns_custom);
        if let Some(i) = segments(ui, c, track, &modes, &[], picked, None, "dns") {
            self.dns_custom = i == 1;
        }
        let it = Item {
            icon: pixel::DNS,
            tile: c.accent_text,
            title: l.settings_dns_title(),
            tag: None,
            desc: l.settings_dns_desc(),
            line: words,
            ink,
        };
        y = item(&p, c, 112.0, y, 556.0 - width - 12.0, &it);
        if self.dns_custom {
            y += 8.0;
            let field = Field {
                name: l.settings_dns_field_label(),
                monospace: true,
                warn: bad,
                ..Field::default()
            };
            let at = rect(158.0, y, 320.0, 34.0);
            form::field(ui, c, at, &mut self.dns, field);
            y += 34.0;
            if bad {
                let words = l.settings_dns_field_error();
                let ink = c.transition.text;
                line(&p, 158.0, y + 12.0, words, sans(11.0), ink, 510.0);
                y += 20.0;
            }
        }
        // What the tunnel should use: nothing until the address is usable.
        let want = match resolver_addr(&self.dns) {
            Some(_) if self.dns_custom => self.dns.trim().to_owned(),
            _ => String::new(),
        };
        if want != saved {
            self.seen_dns = Some(want.clone());
            *act = Some(Self::with_rules(f, |r| r.custom_dns = want));
        }

        y = divider(&p, c, 112.0, 668.0, y);
        let it = Item {
            icon: pixel::BLOCK,
            tile: c.text2,
            title: l.settings_ipv6_title(),
            tag: Some(l.settings_ipv6_tag()),
            desc: l.settings_ipv6_desc(),
            line: l.settings_ipv6_line(),
            ink: c.text3,
        };
        y = item(&p, c, 112.0, y, 556.0, &it);

        y = divider(&p, c, 112.0, 668.0, y);
        let modes = [l.settings_conn_mode_tun(), l.settings_conn_mode_proxy()];
        let width = pair_width(&p, modes);
        let track = rect(668.0 - width, y, width, 36.0);
        // The system proxy is a later release: shown, not offered.
        segments(ui, c, track, &modes, &[], 0, Some(1), "connection");
        let soon = l.settings_conn_mode_proxy_soon();
        let right = Rect::from_min_max(pos2(track.center().x, track.top()), track.max);
        ui.interact(right, ui.scope_id().with("soon"), Sense::hover())
            .on_hover_text(soon);
        let it = Item {
            icon: pixel::ADAPTER,
            tile: c.accent_text,
            title: l.settings_conn_mode_title(),
            tag: None,
            desc: l.settings_conn_mode_desc(),
            line: l.settings_conn_mode_line_tun(),
            ink: c.text3,
        };
        y = item(&p, c, 112.0, y, 556.0 - width - 12.0, &it);
        let end = y + 14.0;
        self.heights[1] = end - top;
        end
    }

    fn app(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let m = f.machine;
        let r = rect(96.0, top, 588.0, 0.0);
        let (title, meta) = (l.settings_app_title(), l.settings_app_meta());
        let mut y = self.card(ui, f, 2, r, title, meta);
        let p = ui.painter().clone();

        let boot = m.at_sign_in;
        let kill_switch = Self::rules(f).kill_switch;
        let (words, ink) = if boot {
            (l.settings_startup_line_on(), c.accent_text)
        } else if kill_switch {
            (l.settings_startup_line_ks(), c.transition.text)
        } else {
            (l.settings_startup_line_off(), c.text3)
        };
        let name = l.settings_startup_title();
        if form::switch(ui, c, rect(624.0, y + 4.0, 44.0, 24.0), name, boot) {
            *act = Some(Act::LaunchAtStartup(!boot));
        }
        let it = Item {
            icon: pixel::POWER,
            tile: if boot { c.accent_text } else { c.text2 },
            title: name,
            tag: None,
            desc: l.settings_startup_desc(),
            line: words,
            ink,
        };
        y = item(&p, c, 112.0, y, 500.0, &it);

        y = divider(&p, c, 112.0, 668.0, y);
        let version = &f.view.snapshot.service_version;
        let running = l.settings_service_line_running(version);
        let (words, ink, tile) = if m.restarting {
            let amber = c.transition.text;
            (l.settings_service_line_restarting(), amber, amber)
        } else {
            (running.as_str(), c.text3, c.accent_text)
        };
        let button = l.settings_service_restart_btn();
        let width = paint::pill_width(&p, button, semibold(12.0), 14.0);
        let edge = c.control_border;
        if pill(ui, c, 668.0, y, button, c.text, edge, !m.restarting) {
            *act = Some(Act::RestartService);
        }
        let it = Item {
            icon: pixel::SERVICE,
            tile,
            title: l.settings_service_title(),
            tag: None,
            desc: l.settings_service_desc(),
            line: words,
            ink,
        };
        y = item(&p, c, 112.0, y, 556.0 - width - 12.0, &it);

        // Theme and language side by side.
        y = divider(&p, c, 112.0, 668.0, y);
        label(&p, 112.0, y + 6.0, l.settings_theme_title(), c.text2);
        label(&p, 398.0, y + 6.0, l.settings_language_title(), c.text2);
        y += 18.0;
        let themes = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light];
        let names = [
            l.settings_theme_system(),
            l.settings_theme_dark(),
            l.settings_theme_light(),
        ];
        let icons = [pixel::MONITOR, pixel::MOON, pixel::SUN];
        let now = themes.iter().position(|t| *t == f.prefs.theme).unwrap_or(0);
        let track = rect(112.0, y, 270.0, 36.0);
        if let Some(i) = segments(ui, c, track, &names, &icons, now, None, "theme") {
            let mut prefs = f.prefs.clone();
            prefs.theme = themes[i];
            *act = Some(Act::Prefs(Box::new(prefs)));
        }
        let languages = [
            (Language::System, l.settings_language_system()),
            (Language::En, "English"),
            (Language::Id, "Indonesia"),
            (Language::Zh, "简体中文"),
        ];
        let now = languages
            .iter()
            .find(|(k, _)| *k == f.prefs.language)
            .map_or("", |(_, name)| *name);
        let at = rect(398.0, y, 270.0, 36.0);
        let button = picker(ui, c, at, l.settings_language_title(), now, "", true);
        egui::Popup::menu(&button).width(250.0).show(|ui| {
            for (choice, name) in languages {
                if ui
                    .selectable_label(choice == f.prefs.language, name)
                    .clicked()
                {
                    let mut prefs = f.prefs.clone();
                    prefs.language = choice;
                    *act = Some(Act::Prefs(Box::new(prefs)));
                }
            }
        });
        y += 50.0;
        let theme_line = match f.prefs.theme {
            ThemeChoice::System if m.system_dark => l.settings_theme_line_system(),
            ThemeChoice::System => l.settings_theme_line_system_light(),
            ThemeChoice::Dark => l.settings_theme_line_dark(),
            ThemeChoice::Light => l.settings_theme_line_light(),
        };
        let language_line = if f.prefs.language == Language::System {
            let name = match m.system_language {
                Lang::En => "English",
                Lang::Id => "Indonesia",
                Lang::Zh => "简体中文",
            };
            l.settings_language_line_system(name)
        } else {
            l.settings_language_line_manual().to_owned()
        };
        for (x, words) in [(112.0, theme_line), (398.0, language_line.as_str())] {
            let words = format!("> {words}");
            line(&p, x, y, &words, mono(11.0), c.text3, 270.0);
        }
        y += 10.0;
        let note = l.settings_language_note();
        let galley = wrapped(&p, note, sans(11.0), c.text3, 270.0, 3, 14.0, 0.0);
        let height = galley.size().y;
        p.galley(pos2(398.0, y), galley, c.text3);
        y += height;

        y = divider(&p, c, 112.0, 668.0, y);
        let calm = f.prefs.reduce_effects;
        let name = l.settings_reduce_title();
        if form::switch(ui, c, rect(624.0, y + 4.0, 44.0, 24.0), name, calm) {
            let mut prefs = f.prefs.clone();
            prefs.reduce_effects = !calm;
            *act = Some(Act::Prefs(Box::new(prefs)));
        }
        let it = Item {
            icon: pixel::EYE,
            tile: if calm { c.accent_text } else { c.text2 },
            title: name,
            tag: None,
            desc: l.settings_reduce_desc(),
            line: if calm {
                l.settings_reduce_line_on()
            } else {
                l.settings_reduce_line_off()
            },
            ink: if calm { c.accent_text } else { c.text3 },
        };
        y = item(&p, c, 112.0, y, 500.0, &it);

        y = divider(&p, c, 112.0, 668.0, y);
        let button = l.settings_erase_btn();
        let width = paint::pill_width(&p, button, semibold(12.0), 14.0);
        let edge = c.critical.dot.gamma_multiply(0.4);
        if pill(ui, c, 668.0, y, button, c.critical.text, edge, true) {
            self.erase = true;
        }
        let it = Item {
            icon: pixel::TRASH,
            tile: c.text2,
            title: l.settings_erase_title(),
            tag: None,
            desc: l.settings_erase_desc(),
            line: l.settings_erase_line(),
            ink: c.text3,
        };
        y = item(&p, c, 112.0, y, 556.0 - width - 12.0, &it);
        let end = y + 14.0;
        self.heights[2] = end - top;
        end
    }

    /// The plan of the server in use. Nothing without a server.
    fn quota(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let Some(server) = f.view.active() else {
            return top - 12.0;
        };
        let plan = server.quota.unwrap_or_default();
        let both = plan.counts() == CountsMode::CountsInAndOut;
        let r = rect(96.0, top, 588.0, 0.0);
        let title = l.settings_quota_title(&server.id);
        let mut y = self.card(ui, f, 3, r, &title, l.settings_quota_meta());
        let p = ui.painter().clone();

        // A field follows the Config unless the user is in it.
        let shown = |n: u32| if n == 0 { String::new() } else { n.to_string() };
        if !self.cap_focus {
            self.cap = shown(plan.cap_gb);
        }
        if !self.day_focus {
            self.day = shown(plan.billing_day);
        }
        let names = [
            (112.0, l.settings_quota_monthly_cap()),
            (262.0, l.settings_quota_billing_day()),
            (430.0, l.settings_quota_counts()),
        ];
        for (x, name) in names {
            label(&p, x, y + 6.0, name, c.text2);
        }
        y += 18.0;
        let field = Field {
            name: l.settings_quota_monthly_cap(),
            prompt: false,
            monospace: true,
            hint: "2000",
            warn: !self.cap.is_empty() && quota_cap(&self.cap).is_none(),
            suffix: "GB",
            ..Field::default()
        };
        let at = rect(112.0, y, 138.0, 36.0);
        self.cap_focus = form::field(ui, c, at, &mut self.cap, field).has_focus();
        let field = Field {
            name: l.settings_quota_billing_day(),
            prompt: false,
            monospace: true,
            hint: "1",
            warn: !self.day.is_empty() && billing_day(&self.day).is_none(),
            suffix: l.settings_quota_each_month(),
            ..Field::default()
        };
        let at = rect(262.0, y, 156.0, 36.0);
        self.day_focus = form::field(ui, c, at, &mut self.day, field).has_focus();
        let modes = [l.settings_quota_out_only(), l.settings_quota_in_and_out()];
        let track = rect(430.0, y, 238.0, 36.0);
        let picked = usize::from(both);
        let chosen = segments(ui, c, track, &modes, &[], picked, None, "counts");
        y += 48.0;

        let counts = match chosen {
            Some(1) => CountsMode::CountsInAndOut,
            Some(_) => CountsMode::CountsOutOnly,
            None if both => CountsMode::CountsInAndOut,
            None => CountsMode::CountsOutOnly,
        };
        // A day left empty is the first of the month.
        let day = match self.day.trim() {
            "" => Some(1),
            typed => billing_day(typed),
        };
        let typed = quota_cap(&self.cap).zip(day);
        let changed = typed.is_some_and(|(cap, day)| {
            (cap, day) != (plan.cap_gb, plan.billing_day) && (self.cap_focus || self.day_focus)
        });
        if changed || chosen.is_some() {
            let (cap_gb, day) = typed.unwrap_or((plan.cap_gb, plan.billing_day));
            let mut config = f.view.snapshot.config.clone();
            if let Some(s) = config.servers.iter_mut().find(|s| s.id == server.id) {
                s.quota = Some(QuotaPlan {
                    cap_gb,
                    billing_day: day,
                    counts: counts as i32,
                });
                *act = Some(Act::Save(Box::new(config)));
            }
        }

        let traffic = tv::traffic(&f.view);
        let preview = rect(112.0, y, 556.0, 32.0);
        p.rect_filled(preview, 10.0, c.bg);
        let mid = preview.center().y;
        let word = l.settings_quota_preview();
        let at = pos2(122.0, mid);
        let anchor = Align2::LEFT_CENTER;
        let word = text(&p, at, anchor, word, bold(9.0), c.control_border, 0.7);
        let value = if traffic.used == "—" {
            traffic.used.clone()
        } else {
            format!("{} / {} GB", traffic.used, plan.cap_gb)
        };
        let at = pos2(658.0, mid);
        let anchor = Align2::RIGHT_CENTER;
        let value = text(&p, at, anchor, &value, bold(11.0), c.text, 0.0);
        let from = word.right() + 10.0;
        let block = (value.left() - 10.0 - from) / 20.0;
        let (fill, soft, _) = home::quota_colors(c, traffic.tone);
        for i in 0..20 {
            let r = rect(from + i as f32 * block + 1.0, mid - 5.0, block - 2.0, 10.0);
            let color = if i < traffic.filled { fill } else { soft };
            p.rect_filled(r, 1.0, color);
        }
        y += 44.0;

        let date = f.view.resets_on().unwrap_or_else(|| "—".into());
        let note = if both {
            l.settings_quota_note_both(&date)
        } else {
            l.settings_quota_note_out(&date)
        };
        for words in [note.as_str(), l.settings_quota_counted_device()] {
            y += state_line(&p, 112.0, y, 556.0, words, c.text3) + 3.0;
        }
        let end = y + 8.0;
        self.heights[3] = end - top;
        end
    }

    fn greeting(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let prefs = f.prefs;
        let r = rect(700.0, top, 300.0, 0.0);
        let mut y = self.card(ui, f, 4, r, l.settings_greeting_title(), "");
        let p = ui.painter().clone();
        let mut next = prefs.clone();

        label(
            &p,
            716.0,
            y + 4.0,
            l.settings_greeting_name_label(),
            c.text2,
        );
        y += 14.0;
        if !self.name_focus {
            self.name.clone_from(&prefs.greeting_name);
        }
        let field = Field {
            name: l.settings_greeting_name_label(),
            ..Field::default()
        };
        let at = rect(716.0, y, 268.0, 34.0);
        let response = form::field(ui, c, at, &mut self.name, field);
        self.name_focus = response.has_focus();
        if response.changed() {
            next.greeting_name = self.name.trim().chars().take(80).collect();
        }
        y += 46.0;

        let status = f.machine.location;
        let found = prefs.detect_city && status == LocationStatus::Found;
        let denied = prefs.detect_city && status == LocationStatus::Denied;
        let located = l.settings_loc_found(&prefs.city, &prefs.country_code);
        let (words, ink) = if !prefs.detect_city {
            (l.settings_loc_off(), c.text3)
        } else {
            match status {
                LocationStatus::Found => (located.as_str(), c.accent_text),
                LocationStatus::Denied => (l.settings_loc_denied(), c.transition.text),
                LocationStatus::Looking => (l.settings_loc_looking(), c.text3),
                LocationStatus::Unavailable => (l.settings_loc_unavailable(), c.text3),
            }
        };
        let name = l.settings_greeting_detect_city();
        let switch = rect(940.0, y + 2.0, 44.0, 24.0);
        if form::switch(ui, c, switch, name, prefs.detect_city) {
            next.detect_city = !prefs.detect_city;
        }
        line(&p, 716.0, y + 8.0, name, semibold(13.0), c.text, 216.0);
        p.rect_filled(rect(716.0, y + 24.0, 6.0, 6.0), 0.0, ink);
        let words = format!("> {words}");
        let galley = wrapped(&p, &words, mono(11.0), ink, 204.0, 3, 14.0, 0.0);
        let height = galley.size().y;
        p.galley(pos2(728.0, y + 20.0), galley, ink);
        y += 26.0 + height;

        if denied {
            let words = l.settings_loc_banner();
            let galley = wrapped(&p, words, sans(12.0), c.text, 238.0, 5, 16.0, 0.0);
            let banner = rect(716.0, y, 268.0, galley.size().y + 16.0);
            p.rect_filled(banner, 10.0, c.transition.soft);
            let strip = rect(716.0, y + 6.0, 6.0, banner.height() - 12.0);
            paint::dots(&p, strip, c.transition.dot);
            p.galley(pos2(734.0, y + 8.0), galley, c.text);
            y += banner.height() + 10.0;
        }

        let city = label(&p, 716.0, y + 4.0, l.settings_greeting_city(), c.text2);
        if found {
            let auto = l.settings_greeting_auto_badge();
            let w = paint::pill_width(&p, auto, bold(9.0), 4.0);
            let badge = rect(city.right() + 6.0, y - 3.0, w, 14.0);
            p.rect_filled(badge, 4.0, c.connected.soft);
            let mid = badge.center();
            let anchor = Align2::CENTER_CENTER;
            text(&p, mid, anchor, auto, bold(9.0), c.accent_text, 0.0);
        }
        label(&p, 888.0, y + 4.0, l.settings_greeting_country(), c.text2);
        y += 14.0;
        if found || !self.city_focus {
            self.city.clone_from(&prefs.city);
        }
        let at = rect(716.0, y, 164.0, 34.0);
        if found {
            // A detected city is read only until detection is off.
            crate::shell::notch(&p, at, 6.0, c.divider);
            crate::shell::notch(&p, at.shrink(1.0), 6.0, c.surface);
            line(
                &p,
                730.0,
                at.center().y,
                &prefs.city,
                sans(14.0),
                c.text3,
                140.0,
            );
            self.city_focus = false;
        } else {
            let field = Field {
                name: l.settings_greeting_city(),
                ..Field::default()
            };
            let response = form::field(ui, c, at, &mut self.city, field);
            self.city_focus = response.has_focus();
            if response.changed() {
                next.city = self.city.trim().chars().take(80).collect();
            }
        }
        let code = &prefs.country_code;
        let spoken = if code.is_empty() {
            l.settings_greeting_country().to_owned()
        } else {
            l.settings_country_label(country_name(l, code))
        };
        let at = rect(888.0, y, 96.0, 34.0);
        let button = picker(ui, c, at, &spoken, code, code, !found);
        if !found {
            egui::Popup::menu(&button).width(150.0).show(|ui| {
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        for code in flags::codes() {
                            let name = country_name(l, code);
                            if ui
                                .selectable_label(code == prefs.country_code, name)
                                .clicked()
                            {
                                next.country_code = code.to_owned();
                            }
                        }
                    });
            });
        }
        y += 46.0;

        let preview = rect(716.0, y, 268.0, 34.0);
        p.rect_filled(preview, 8.0, c.bg);
        let mid = preview.center().y;
        let at = pos2(726.0, mid);
        let anchor = Align2::LEFT_CENTER;
        let word = l.settings_greeting_on_home();
        let word = text(&p, at, anchor, word, bold(9.0), c.control_border, 0.7);
        let hour = f.view.zone.to_datetime(jiff::Timestamp::now()).hour();
        let mut greet = home::greet(l, glass::Time::of_hour(hour), &prefs.greeting_name);
        if !prefs.city.trim().is_empty() {
            let place = l.settings_greeting_preview_in(&prefs.city);
            greet = format!("{greet} {place}");
        }
        let x = word.right() + 8.0;
        line(&p, x, mid, &greet, sans(12.0), c.text, 974.0 - x);
        y += 46.0;

        let note = if found {
            l.settings_greeting_note()
        } else {
            l.settings_greeting_note_manual()
        };
        let note = format!("> {note}");
        let galley = wrapped(&p, &note, mono(10.0), c.text3, 268.0, 3, 13.0, 0.0);
        let height = galley.size().y;
        p.galley(pos2(716.0, y - 4.0), galley, c.text3);
        let end = y + height + 8.0;
        self.heights[4] = end - top;
        if next != *prefs {
            *act = Some(Act::Prefs(Box::new(next)));
        }
        end
    }

    fn about(&mut self, ui: &mut Ui, f: &Frame, top: f32, act: &mut Option<Act>) -> f32 {
        let c = f.c;
        let l = f.view.lang;
        let s: &Snapshot = f.view.snapshot;
        let p = ui.painter().clone();
        let card = rect(700.0, top, 300.0, self.heights[5]);
        if self.heights[5] > 0.0 {
            p.rect_filled(card, 16.0, c.surface);
            let dot = if c.light {
                rgba(0xE4E4E4, 1.0)
            } else {
                rgba(0x2A2A2A, 1.0)
            };
            paint::dots(&p, card.shrink(8.0), dot);
        }
        let tile = rect(716.0, top + 14.0, 48.0, 48.0);
        p.rect_filled(tile, 12.0, c.bg);
        let at = tile.center() - egui::vec2(16.0, 16.0);
        pixel::logo(&p, at, 2.0, c.light);
        let back = rect(772.0, top + 18.0, 212.0, 40.0);
        p.rect_filled(back, 0.0, c.surface);
        let anchor = Align2::LEFT_CENTER;
        let at = pos2(776.0, top + 30.0);
        let name = text(&p, at, anchor, "Charon", semibold(15.0), c.text, 0.0);
        let version = format!("v{}", env!("CARGO_PKG_VERSION"));
        let at = pos2(name.right() + 6.0, top + 31.0);
        text(&p, at, anchor, &version, mono(12.0), c.text2, 0.0);
        let xray = if s.xray_version.is_empty() {
            "—"
        } else {
            &s.xray_version
        };
        let by = l.settings_about_by(xray);
        line(&p, 776.0, top + 49.0, &by, mono(10.0), c.text3, 208.0);

        let pending = [&s.core_update, &s.app_update]
            .into_iter()
            .flatten()
            .filter(|u| {
                matches!(
                    u.stage(),
                    UpdateStage::UpdateAvailable | UpdateStage::UpdateReady
                )
            })
            .count();
        let updates = if pending > 0 {
            format!("{pending} READY →")
        } else {
            "CHECK →".to_owned()
        };
        let open = |page| (false, Act::Open(page));
        let web = |url: String| (true, Act::Url(url));
        let links = [
            (
                l.settings_about_updates(),
                updates.as_str(),
                open(SubPage::Updates),
            ),
            (
                l.settings_about_guides(),
                "GUIDES",
                web(guide(l, "index.md")),
            ),
            (l.settings_about_privacy(), "OPEN →", open(SubPage::Privacy)),
            (
                l.settings_about_security(),
                "SECURITY.md",
                web(format!("{BLOB}/SECURITY.md")),
            ),
            (
                l.settings_about_diagnostics(),
                "PREVIEW →",
                open(SubPage::Diagnostics),
            ),
            (
                l.settings_about_source(),
                "REPOSITORY",
                web(REPO.to_owned()),
            ),
            (
                l.settings_about_license(),
                "LICENCES →",
                open(SubPage::Licences),
            ),
            (
                l.settings_about_acks(),
                "WEBSITE",
                web(format!("{BLOB}/THIRD_PARTY_NOTICES.md")),
            ),
        ];
        let y = top + 72.0;
        let count = links.len() as f32;
        let list = rect(716.0, y, 268.0, 30.0 * count + 8.0);
        p.rect_filled(list, 10.0, c.bg);
        for (i, (name, value, (external, target))) in links.into_iter().enumerate() {
            let row = rect(720.0, y + 4.0 + 30.0 * i as f32, 260.0, 30.0);
            let response = area(ui, row, ("about", i), name);
            if response.hovered() {
                p.rect_filled(row, 7.0, c.surface2);
            }
            let mid = row.center().y;
            let mut right = row.right() - 8.0;
            if external {
                let at = rect(right - 12.0, mid - 6.0, 12.0, 12.0);
                pixel::icon(&p, at, pixel::EXT, c.accent_text);
                right -= 16.0;
            }
            let at = pos2(right, mid);
            let anchor = Align2::RIGHT_CENTER;
            let shown = text(&p, at, anchor, value, bold(11.0), c.accent_text, 0.0);
            let room = shown.left() - 728.0 - 8.0;
            line(&p, 728.0, mid, name, mono(11.0), c.text3, room);
            if response.clicked() {
                *act = Some(target);
            }
        }
        let end = list.bottom() + 14.0;
        self.heights[5] = end - top;
        end
    }

    fn confirm(&mut self, ctx: &Context, f: &Frame, act: &mut Option<Act>) {
        let c = f.c;
        let l = f.view.lang;
        let actions = [
            Action {
                label: l.dialog_cancel(),
                icon: None,
                primary: false,
                on: true,
                focus: true,
            },
            Action {
                label: l.dlg_erase_btn(),
                icon: None,
                primary: true,
                on: true,
                focus: false,
            },
        ];
        let dialog = Dialog {
            kicker: l.dlg_erase_kicker(),
            title: l.dlg_erase_heading(),
            icon: pixel::TRASH,
            width: 480.0,
            hint: l.dialog_esc_foot(),
            actions: &actions,
        };
        let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
            form::words(ui, l.dlg_erase_intro(), sans(13.0), c.text2);
            for (tag, what, sub, ink) in [
                (
                    l.dlg_erase_removed_tag(),
                    l.dlg_erase_removed_what(),
                    l.dlg_erase_removed_sub(),
                    c.transition.text,
                ),
                (
                    l.dlg_erase_stays_tag(),
                    l.dlg_erase_stays_what(),
                    l.dlg_erase_stays_sub(),
                    c.text3,
                ),
            ] {
                form::panel(ui, c, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    form::words(ui, tag, bold(10.0), ink);
                    form::words(ui, what, semibold(14.0), c.text);
                    form::words(ui, sub, sans(12.0), c.text2);
                });
            }
            let lines = [
                l.dlg_erase_note1(),
                l.dlg_erase_note2(),
                l.dlg_erase_note3(),
            ];
            form::notes(ui, c, &lines);
        });
        match pressed {
            Some(Pressed::Action(1)) => {
                self.erase = false;
                *act = Some(Act::Erase);
            }
            Some(_) => self.erase = false,
            None => {}
        }
    }
}

/// The width of a two part segmented control that fits both words.
fn pair_width(p: &Painter, words: [&str; 2]) -> f32 {
    let widest = words
        .map(|w| paint::pill_width(p, w, bold(10.0), 12.0) + w.chars().count() as f32 * 0.6)
        .into_iter()
        .fold(0.0, f32::max);
    2.0 * widest + 8.0
}

pub(crate) fn guide(lang: Lang, file: &str) -> String {
    let folder = match lang {
        Lang::En => "en",
        Lang::Id => "id",
        Lang::Zh => "zh",
    };
    format!("{BLOB}/guides/{folder}/{file}")
}
