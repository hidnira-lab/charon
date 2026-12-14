//! Add, Edit and Delete of the Dialogs board. The text a user pastes is only
//! ever read into typed fields.

use crate::config_edit;
use crate::form::{self, Action, Dialog, Field, Pressed};
use crate::home_view::country_name;
use crate::paint::{self, bold, mono, sans, semibold};
use crate::server_form::{self, Import};
use crate::shell::{area, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use crate::{flags, pixel};
use charon_core::import::ImportError;
use charon_core::proto::{Config, CountsMode, QuotaPlan, Server};
use eframe::egui::{self, Align2, Frame, Rect, RichText, Stroke, StrokeKind, Ui, pos2, vec2};

pub enum Open {
    Add(AddForm),
    Edit(Box<EditForm>),
    Delete(String),
}

impl Open {
    pub fn add(json: bool) -> Self {
        Self::Add(AddForm {
            json,
            ..Default::default()
        })
    }

    pub fn edit(server: Server, lang: Lang) -> Self {
        Self::Edit(Box::new(EditForm::new(server, lang)))
    }
}

#[derive(Default)]
pub struct AddForm {
    pub(crate) json: bool,
    pub(crate) link: String,
    pub(crate) config: String,
    pub(crate) name: String,
    pub(crate) name_touched: bool,
    /// The text field already took the keyboard.
    pub(crate) focused: bool,
    /// Set when the text replaces the connection of the server being edited.
    back: Option<Box<EditForm>>,
}

pub struct EditForm {
    server: Server,
    name: String,
    country: String,
    quota_on: bool,
    cap: String,
    day: String,
    /// A new connection chosen with Replace, applied on save.
    replacement: Option<Server>,
    focused: bool,
}

impl EditForm {
    fn new(server: Server, lang: Lang) -> Self {
        let country = server.country_code.to_ascii_uppercase();
        // A name that is only the default is the same as an empty field.
        let default = server.display_name == server.address
            || (!country.is_empty() && server.display_name == country_name(lang, &country));
        let quota = server.quota.as_ref().filter(|q| q.cap_gb > 0);
        Self {
            name: if default {
                String::new()
            } else {
                server.display_name.clone()
            },
            quota_on: quota.is_some(),
            cap: quota.map_or(2000, |q| q.cap_gb).to_string(),
            day: quota.map_or(1, |q| q.billing_day.max(1)).to_string(),
            country,
            server,
            replacement: None,
            focused: false,
        }
    }

    /// The server as it would be saved.
    fn saved(&self, lang: Lang) -> Server {
        let mut out = self.server.clone();
        if let Some(r) = &self.replacement {
            // Only the connection is swapped; code, name, order and quota stay.
            out.protocol = r.protocol;
            out.address = r.address.clone();
            out.port = r.port;
            out.uuid = r.uuid.clone();
            out.flow = r.flow.clone();
            out.reality = r.reality.clone();
            out.transport = r.transport.clone();
        }
        out.country_code = self.country.clone();
        out.display_name = name_or_default(&self.name, &self.country, &out.address, lang);
        out.quota = match (
            self.quota_on,
            server_form::quota_cap(&self.cap),
            server_form::billing_day(&self.day),
        ) {
            (true, Some(cap_gb), Some(billing_day)) => {
                // What the server already counts stays; only the plan changes.
                let mut plan = out.quota.take().unwrap_or_else(|| {
                    let mut p = QuotaPlan::default();
                    p.set_counts(CountsMode::CountsOutOnly);
                    p
                });
                plan.cap_gb = cap_gb;
                plan.billing_day = billing_day;
                Some(plan)
            }
            _ => None,
        };
        out
    }
}

/// An empty name becomes the country's, or the address.
pub(crate) fn name_or_default(typed: &str, country: &str, address: &str, lang: Lang) -> String {
    match typed.trim() {
        "" if !country.is_empty() => country_name(lang, country),
        "" => address.to_owned(),
        name => name.to_owned(),
    }
}

/// What a dialog leaves behind for one frame.
pub enum Outcome {
    Stay(Open),
    Close,
    Save(Config),
}

pub fn show(
    ctx: &egui::Context,
    c: &Colors,
    lang: Lang,
    config: &Config,
    carrying: Option<&str>,
    open: Open,
) -> Outcome {
    match open {
        Open::Add(form) => add(ctx, c, lang, config, form),
        Open::Edit(form) => edit(ctx, c, lang, config, carrying, form),
        Open::Delete(id) => delete(ctx, c, lang, config, id),
    }
}

/// The two lines under a text that could not be read.
pub(crate) fn error_lines(l: Lang, json: bool, e: &ImportError) -> (String, Option<String>) {
    match e {
        ImportError::OtherProtocol | ImportError::UnsupportedScheme(_) => (
            l.dlg_add_err_scheme().into(),
            Some(l.dlg_add_err_scheme_help().into()),
        ),
        ImportError::MissingKey if json => (
            l.dlg_add_err_key_json().into(),
            Some(l.dlg_add_err_key_json_help().into()),
        ),
        ImportError::MissingKey => (
            l.dlg_add_err_key_link().into(),
            Some(l.dlg_add_err_key_link_help().into()),
        ),
        // The importer's own words: plain English, never a part of a key.
        other => (other.to_string(), None),
    }
}

/// The status in the header of the JSON editor, and whether it warns.
fn json_status(l: Lang, read: &Import) -> (String, bool) {
    match read {
        Import::Empty => (String::new(), false),
        Import::Read { .. } => (l.dlg_add_json_ok().into(), false),
        Import::Refused(ImportError::MissingKey) => (l.dlg_add_json_no_key().into(), true),
        Import::Refused(ImportError::UnsupportedScheme(p)) => (l.dlg_add_json_protocol(p), true),
        Import::Refused(_) => (l.dlg_add_json_bad().into(), true),
    }
}

/// Read only facts in rows: a small label over its value.
fn facts(ui: &mut Ui, c: &Colors, columns: usize, list: &[(&str, String)]) {
    let width = ui.available_width();
    let w = (width - 10.0 * (columns - 1) as f32) / columns as f32;
    for row in list.chunks(columns) {
        let r = form::row(ui, 32.0);
        let p = ui.painter().clone();
        for (i, (name, value)) in row.iter().enumerate() {
            let x = r.left() + (w + 10.0) * i as f32;
            paint::label(&p, x, r.top() + 7.0, name, c.text3);
            paint::line(&p, x, r.top() + 24.0, value, mono(11.0), c.text, w);
        }
    }
}

pub(crate) fn flag_box(p: &egui::Painter, c: &Colors, at: egui::Pos2, scale: f32, code: &str) {
    let r = Rect::from_min_size(at, vec2(12.0, 8.0) * scale);
    if !flags::flag(p, r.min, scale, code) {
        p.rect_filled(r, 0.0, c.surface2);
        let mid = r.center();
        text(p, mid, Align2::CENTER_CENTER, code, bold(9.0), c.text, 0.0);
    }
    let edge = Stroke::new(1.0, c.control_border);
    p.rect_stroke(r, 0.0, edge, StrokeKind::Outside);
}

fn add(ctx: &egui::Context, c: &Colors, l: Lang, config: &Config, mut form: AddForm) -> Outcome {
    let replacing = form.back.as_ref().map(|b| b.server.clone());
    let others: Vec<Server> = config
        .servers
        .iter()
        .filter(|s| replacing.as_ref().is_none_or(|r| r.id != s.id))
        .cloned()
        .collect();
    let read_now = |form: &AddForm| {
        let typed = if form.json { &form.config } else { &form.link };
        server_form::read(typed, form.json, &others)
    };
    // What the buttons may do is decided before this frame's typing; the next
    // frame catches up at once.
    let can_save = matches!(
        read_now(&form),
        Import::Read {
            duplicate_of: None,
            ..
        }
    );

    let kicker = replacing.as_ref().map_or_else(
        || l.dlg_add_kicker().into(),
        |r| l.dlg_replace_kicker(&r.id),
    );
    let title = replacing.as_ref().map_or_else(
        || l.dlg_add_title().into(),
        |r| l.dlg_replace_title(&r.display_name),
    );
    let (save_word, save_icon) = if replacing.is_some() {
        (l.dlg_replace_btn(), pixel::CHECK)
    } else {
        (l.dlg_add_save_btn(), pixel::PLUS)
    };
    let actions = [
        Action {
            label: l.dialog_cancel(),
            icon: None,
            primary: false,
            on: true,
            focus: false,
        },
        Action {
            label: save_word,
            icon: Some(save_icon),
            primary: true,
            on: can_save,
            focus: false,
        },
    ];
    let dialog = Dialog {
        kicker: &kicker,
        title: &title,
        icon: pixel::PLUS,
        width: 600.0,
        hint: l.dlg_add_hint(),
        actions: &actions,
    };

    let mut edit_instead = None;
    let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
        tabs(ui, c, l, &mut form);
        let read = read_now(&form);
        if form.json {
            json_editor(ui, c, l, &mut form, &read);
        } else {
            link_row(ui, c, l, &mut form, &read);
        }
        // The text may have just changed.
        match read_now(&form) {
            Import::Empty => {}
            Import::Refused(e) => {
                let (what, help) = error_lines(l, form.json, &e);
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    form::warning(ui, c, &what);
                    if let Some(help) = help {
                        form::words(ui, &format!("> {help}"), mono(11.0), c.text3);
                    }
                });
            }
            Import::Read {
                duplicate_of: Some(dup),
                ..
            } => {
                if duplicate(ui, c, l, &dup) {
                    edit_instead = Some(*dup);
                }
            }
            Import::Read { server, .. } => preview(ui, c, l, &mut form, &server, &others),
        }
    });

    if let Some(server) = edit_instead {
        return Outcome::Stay(Open::edit(server, l));
    }
    match pressed {
        Some(Pressed::Action(1)) => {}
        Some(_) => {
            return match form.back {
                Some(edit) => Outcome::Stay(Open::Edit(edit)),
                None => Outcome::Close,
            };
        }
        None => return Outcome::Stay(Open::Add(form)),
    }
    let Import::Read {
        mut server,
        duplicate_of: None,
    } = read_now(&form)
    else {
        return Outcome::Stay(Open::Add(form));
    };
    if let Some(mut edit) = form.back.take() {
        // The country was guessed from the old address: follow the new one
        // unless the user already picked another.
        if edit.country == edit.server.country_code.to_ascii_uppercase()
            && !server.country_code.is_empty()
        {
            edit.country = server.country_code.clone();
        }
        edit.replacement = Some(*server);
        return Outcome::Stay(Open::Edit(edit));
    }
    let typed = if form.name_touched {
        &form.name
    } else {
        &server.display_name
    };
    // A link without a name carries its address as the name.
    let typed = if *typed == server.address { "" } else { typed };
    server.display_name = name_or_default(typed, &server.country_code, &server.address, l);
    let mut next = config.clone();
    if config_edit::add_server(&mut next, *server) {
        Outcome::Save(next)
    } else {
        Outcome::Close
    }
}

fn tabs(ui: &mut Ui, c: &Colors, l: Lang, form: &mut AddForm) {
    let r = form::row(ui, 46.0);
    let p = ui.painter().clone();
    p.rect_filled(r, 14.0, c.bg);
    let w = (r.width() - 12.0) / 2.0;
    for (i, (name, icon)) in [
        (l.dlg_add_tab_link(), pixel::LINK),
        (l.dlg_add_tab_paste(), pixel::CLIPBOARD),
    ]
    .into_iter()
    .enumerate()
    {
        let tab = rect(
            r.left() + 4.0 + (w + 4.0) * i as f32,
            r.top() + 4.0,
            w,
            38.0,
        );
        let picked = (i == 1) == form.json;
        if area(ui, tab, ("tab", i), name).clicked() && !picked {
            form.json = i == 1;
            form.focused = false;
        }
        let ink = if picked {
            p.rect_filled(tab, 10.0, c.surface2);
            c.text
        } else {
            c.text3
        };
        let words = paint::pill_width(&p, name, bold(12.0), 0.0);
        let x = tab.center().x - (words + 26.0) / 2.0;
        pixel::icon(&p, rect(x, tab.center().y - 9.0, 18.0, 18.0), icon, ink);
        let at = pos2(x + 26.0, tab.center().y);
        text(&p, at, Align2::LEFT_CENTER, name, bold(12.0), ink, 0.0);
    }
}

/// The label and the field a vless link is pasted into.
pub(crate) fn link_row(ui: &mut Ui, c: &Colors, l: Lang, form: &mut AddForm, read: &Import) {
    let r = form::row(ui, 58.0);
    let p = ui.painter().clone();
    paint::label(&p, r.left(), r.top() + 6.0, l.dlg_add_link_label(), c.text2);
    let warn = matches!(read, Import::Refused(_));
    let input = Rect::from_min_max(pos2(r.left(), r.top() + 14.0), r.max);
    let field = form::field(
        ui,
        c,
        input,
        &mut form.link,
        Field {
            name: l.dlg_add_link_field(),
            monospace: true,
            warn,
            ..Default::default()
        },
    );
    if !form.focused {
        field.request_focus();
        form.focused = true;
    }
}

pub(crate) fn json_editor(ui: &mut Ui, c: &Colors, l: Lang, form: &mut AddForm, read: &Import) {
    let r = form::row(ui, 168.0);
    let p = ui.painter().clone();
    let warn = matches!(read, Import::Refused(_));
    let edge = if warn {
        c.transition.dot
    } else {
        c.control_border
    };
    p.rect_filled(r, 12.0, c.bg);
    p.rect_stroke(r, 12.0, Stroke::new(1.0, edge), StrokeKind::Inside);
    p.hline(r.x_range(), r.top() + 32.0, Stroke::new(1.0, c.surface2));
    let y = r.top() + 16.0;
    let head = paint::label(&p, r.left() + 12.0, y, l.dlg_add_json_label(), c.text2);

    let word = l.dlg_add_paste_btn();
    let w = paint::pill_width(&p, word, bold(10.0), 9.0) + 20.0;
    let button = rect(r.right() - 6.0 - w, r.top() + 4.0, w, 24.0);
    let paste = area(ui, button, "paste", word);
    if paste.hovered() {
        p.rect_filled(button, 12.0, c.surface2);
    }
    let stroke = Stroke::new(1.0, c.control_border);
    p.rect_stroke(button, 12.0, stroke, StrokeKind::Inside);
    let at = rect(button.left() + 8.0, y - 7.0, 14.0, 14.0);
    pixel::icon(&p, at, pixel::CLIPBOARD, c.text2);
    let at = pos2(button.left() + 28.0, y);
    text(&p, at, Align2::LEFT_CENTER, word, bold(10.0), c.text2, 0.0);

    let (status, amber) = json_status(l, read);
    let ink = if amber {
        c.transition.text
    } else {
        c.accent_text
    };
    let x = head.right() + 10.0;
    paint::line(&p, x, y, &status, mono(10.0), ink, button.left() - x - 8.0);

    let space = Rect::from_min_max(
        pos2(r.left() + 10.0, r.top() + 38.0),
        pos2(r.right() - 10.0, r.bottom() - 8.0),
    );
    let id = egui::Id::unique("server-json");
    ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let field = ui.add(
                    egui::TextEdit::multiline(&mut form.config)
                        .id(id)
                        .frame(Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .font(mono(11.0))
                        .text_color(c.text)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                );
                if !form.focused {
                    field.request_focus();
                    form.focused = true;
                }
            });
    });
    // The clipboard arrives as a paste into whatever holds the keyboard.
    if paste.clicked() {
        form.config.clear();
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
}

/// What was read: the name, the facts, and the code it gets.
pub(crate) fn preview(
    ui: &mut Ui,
    c: &Colors,
    l: Lang,
    form: &mut AddForm,
    s: &Server,
    others: &[Server],
) {
    let named = s.display_name != s.address;
    // A name that came with the text fills the field until the user types.
    if !form.name_touched {
        form.name = if named {
            s.display_name.clone()
        } else {
            String::new()
        };
    }
    let read = match (form.json, named) {
        (true, true) => l.dlg_add_read_config_named(),
        (true, false) => l.dlg_add_read_config(),
        (false, true) => l.dlg_add_read_link_named(),
        (false, false) => l.dlg_add_read_link(),
    };
    let (ok, total) = server_form::fields_ok(s);
    let reality = s.reality.clone().unwrap_or_default();
    let replacing = form.back.as_ref().map(|b| b.server.id.clone());
    form::panel(ui, c, |ui| {
        let r = form::row(ui, 14.0);
        let p = ui.painter().clone();
        let y = r.center().y;
        paint::label(&p, r.left(), y, &format!("> {read}"), c.text2);
        let count = l.dlg_add_fields_ok(ok, total);
        let at = pos2(r.right(), y);
        let ink = c.accent_text;
        text(&p, at, Align2::RIGHT_CENTER, &count, mono(10.0), ink, 0.0);

        if replacing.is_none() {
            let r = form::row(ui, 38.0);
            let p = ui.painter().clone();
            let at = pos2(r.left(), r.center().y - 8.0);
            flag_box(&p, c, at, 2.0, &s.country_code);
            let word = l.dlg_field_name();
            paint::label(&p, r.left() + 36.0, r.center().y, word, c.text2);
            let x = r.left() + 36.0 + paint::pill_width(&p, word, bold(10.0), 0.0);
            let input = Rect::from_min_max(pos2(x + 18.0, r.top()), r.max);
            let hint = if s.country_code.is_empty() {
                s.address.clone()
            } else {
                country_name(l, &s.country_code)
            };
            let field = form::field(
                ui,
                c,
                input,
                &mut form.name,
                Field {
                    name: l.dlg_field_name_aria(),
                    hint: &hint,
                    prompt: false,
                    suffix: l.dlg_field_name_empty(),
                    ..Default::default()
                },
            );
            form.name_touched |= field.changed();
        }
        let flow = if s.flow == "xtls-rprx-vision" {
            "vision".into()
        } else {
            s.flow.clone()
        };
        let sid = if reality.short_id.is_empty() {
            "✓".into()
        } else {
            format!("✓ · {}", reality.short_id)
        };
        facts(
            ui,
            c,
            4,
            &[
                (l.dlg_field_address(), format!("{}:{}", s.address, s.port)),
                (l.dlg_field_sni(), reality.server_name.clone()),
                (l.dlg_field_flow(), flow),
                (l.dlg_field_pbk_sid(), sid),
            ],
        );
        let becomes = match &replacing {
            Some(id) => l.dlg_replace_keeps(id),
            None if s.country_code.is_empty() => {
                l.dlg_add_becomes_no_country(&s.id, others.len() + 1)
            }
            None => l.dlg_add_becomes_guessed(&s.id, others.len() + 1),
        };
        form::notes(ui, c, &[&becomes]);
    });
}

/// The banner of a server that is saved already. True when Edit was pressed.
fn duplicate(ui: &mut Ui, c: &Colors, l: Lang, dup: &Server) -> bool {
    let r = form::row(ui, 56.0);
    let p = ui.painter().clone();
    p.rect_filled(r, 12.0, c.transition.soft);
    let dot = rect(r.left() + 14.0, r.center().y - 4.0, 8.0, 8.0);
    p.rect_filled(dot, 0.0, c.transition.dot);
    let word = l.dlg_add_dup_edit(&dup.id);
    let w = paint::pill_width(&p, &word, bold(11.0), 8.0);
    let button = rect(r.right() - 10.0 - w, r.center().y - 14.0, w, 28.0);
    let x = r.left() + 34.0;
    let room = button.left() - x - 12.0;
    let title = l.dlg_add_dup_title(&dup.id, &dup.display_name);
    paint::line(&p, x, r.top() + 19.0, &title, semibold(13.0), c.text, room);
    let sub = l.dlg_add_dup_sub();
    let ink = c.transition.text;
    paint::line(&p, x, r.top() + 38.0, sub, mono(10.0), ink, room);
    let response = area(ui, button, "dup", &word);
    let at = button.center();
    text(
        &p,
        at,
        Align2::CENTER_CENTER,
        &word,
        bold(11.0),
        c.text,
        0.0,
    );
    response.clicked()
}

fn edit(
    ctx: &egui::Context,
    c: &Colors,
    l: Lang,
    config: &Config,
    carrying: Option<&str>,
    mut form: Box<EditForm>,
) -> Outcome {
    let cap_ok = server_form::quota_cap(&form.cap).is_some();
    let day_ok = server_form::billing_day(&form.day).is_some();
    let can_save = !form.quota_on || (cap_ok && day_ok);
    let kicker = l.dlg_edit_kicker(&form.server.id);
    let title = l.dlg_edit_title(&form.server.display_name);
    let actions = [
        Action {
            label: l.dialog_cancel(),
            icon: None,
            primary: false,
            on: true,
            focus: false,
        },
        Action {
            label: l.dlg_edit_save_btn(),
            icon: Some(pixel::CHECK),
            primary: true,
            on: can_save,
            focus: false,
        },
    ];
    let dialog = Dialog {
        kicker: &kicker,
        title: &title,
        icon: pixel::EDIT,
        width: 600.0,
        hint: l.dlg_edit_hint(),
        actions: &actions,
    };
    let mut replace = false;
    let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
        name_row(ui, c, l, &mut form);
        form::notes(ui, c, &[l.dlg_edit_name_note()]);
        replace = connection(ui, c, l, &form);
        quota(ui, c, l, &mut form);
        if carrying == Some(form.server.id.as_str()) {
            let note = l.dlg_edit_active_note(&form.server.id);
            Frame::NONE
                .fill(c.connected.soft)
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    form::words(ui, &note, sans(12.0), c.text);
                });
        }
    });
    if replace {
        return Outcome::Stay(Open::Add(AddForm {
            back: Some(form),
            ..Default::default()
        }));
    }
    match pressed {
        Some(Pressed::Action(1)) => {
            let mut next = config.clone();
            if config_edit::update_server(&mut next, form.saved(l)) {
                Outcome::Save(next)
            } else {
                Outcome::Close
            }
        }
        Some(_) => Outcome::Close,
        None => Outcome::Stay(Open::Edit(form)),
    }
}

/// Flag, name with the code, and the country.
fn name_row(ui: &mut Ui, c: &Colors, l: Lang, form: &mut EditForm) {
    let r = form::row(ui, 58.0);
    let p = ui.painter().clone();
    let flag = pos2(r.left(), r.bottom() - 37.0);
    flag_box(&p, c, flag, 4.0, &form.country);
    let left = r.left() + 60.0;
    let combo_left = r.right() - 200.0;
    paint::label(&p, left, r.top() + 6.0, l.dlg_field_name(), c.text2);
    paint::label(&p, combo_left, r.top() + 6.0, l.dlg_edit_country(), c.text2);
    let address = &form.replacement.as_ref().unwrap_or(&form.server).address;
    let hint = name_or_default("", &form.country, address, l);
    let id = form.server.id.clone();
    let input = Rect::from_min_max(
        pos2(left, r.top() + 16.0),
        pos2(combo_left - 12.0, r.bottom()),
    );
    let field = form::field(
        ui,
        c,
        input,
        &mut form.name,
        Field {
            name: l.dlg_field_name_aria(),
            hint: &hint,
            suffix: &id,
            ..Default::default()
        },
    );
    if !form.focused {
        field.request_focus();
        form.focused = true;
    }

    // By name in the app's language. A code the list does not know stays
    // selectable, so the dialog never drops it silently.
    let mut known: Vec<(String, String)> = flags::codes()
        .map(|code| (code.to_owned(), country_name(l, code)))
        .collect();
    if !form.country.is_empty() && !flags::has(&form.country) {
        known.push((form.country.clone(), form.country.clone()));
    }
    known.sort_by(|a, b| a.1.cmp(&b.1));
    let shown = if form.country.is_empty() {
        l.dlg_edit_country_none().to_owned()
    } else {
        country_name(l, &form.country)
    };
    let space = Rect::from_min_max(pos2(combo_left, r.top() + 16.0), r.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(space), |ui| {
        ui.spacing_mut().interact_size.y = 42.0;
        egui::ComboBox::from_id_salt("country")
            .width(200.0)
            .height(320.0)
            .selected_text(RichText::new(shown).font(sans(14.0)).color(c.text))
            .show_ui(ui, |ui| {
                ui.spacing_mut().interact_size.y = 24.0;
                let none = l.dlg_edit_country_none();
                ui.selectable_value(&mut form.country, String::new(), none);
                for (code, name) in known {
                    let line = format!("{code}  {name}");
                    ui.selectable_value(&mut form.country, code, line);
                }
            });
    });
}

/// The connection, read only, with the button that swaps the whole link.
fn connection(ui: &mut Ui, c: &Colors, l: Lang, form: &EditForm) -> bool {
    let s = form.replacement.as_ref().unwrap_or(&form.server);
    let reality = s.reality.clone().unwrap_or_default();
    let mut replace = false;
    form::panel(ui, c, |ui| {
        let r = form::row(ui, 28.0);
        let p = ui.painter().clone();
        let title = format!("> {}", l.dlg_edit_conn_title());
        paint::label(&p, r.left(), r.center().y, &title, c.text2);
        let word = l.dlg_edit_replace_btn();
        let w = paint::pill_width(&p, word, bold(10.0), 11.0) + 20.0;
        let button = rect(r.right() - w, r.top(), w, 28.0);
        let response = area(ui, button, "replace", word);
        if response.hovered() {
            p.rect_filled(button, 14.0, c.surface2);
        }
        let stroke = Stroke::new(1.0, c.control_border);
        p.rect_stroke(button, 14.0, stroke, StrokeKind::Inside);
        let at = rect(button.left() + 9.0, button.center().y - 7.0, 14.0, 14.0);
        pixel::icon(&p, at, pixel::LINK, c.text);
        let at = pos2(button.left() + 29.0, button.center().y);
        text(&p, at, Align2::LEFT_CENTER, word, bold(10.0), c.text, 0.0);
        replace = response.clicked();

        let sni = if reality.server_name.is_empty() {
            s.address.clone()
        } else {
            reality.server_name.clone()
        };
        let flow = if s.flow.is_empty() {
            "xtls-rprx-vision".into()
        } else {
            s.flow.clone()
        };
        let key = match reality.public_key.char_indices().nth(3) {
            Some((end, _)) => format!("{}…", &reality.public_key[..end]),
            None => reality.public_key.clone(),
        };
        let hidden = l.dlg_edit_hidden(server_form::secret_prefix(&s.uuid));
        facts(
            ui,
            c,
            3,
            &[
                (l.dlg_field_address(), format!("{}:{}", s.address, s.port)),
                (l.dlg_field_sni(), sni),
                (l.dlg_field_flow(), flow),
                (l.dlg_field_public_key(), key),
                (l.dlg_field_short_id(), reality.short_id.clone()),
                (l.dlg_field_uuid(), hidden),
            ],
        );
        let note = if form.replacement.is_some() {
            l.dlg_replace_chosen()
        } else {
            l.dlg_edit_conn_note()
        };
        form::notes(ui, c, &[note]);
    });
    replace
}

fn quota(ui: &mut Ui, c: &Colors, l: Lang, form: &mut EditForm) {
    form::panel(ui, c, |ui| {
        let r = form::row(ui, 32.0);
        let p = ui.painter().clone();
        let title = format!("> {}", l.dlg_edit_quota_title());
        paint::label(&p, r.left(), r.top() + 7.0, &title, c.text2);
        let about = if form.quota_on {
            l.dlg_edit_quota_on()
        } else {
            l.dlg_edit_quota_off()
        };
        let room = r.width() - 56.0;
        paint::line(
            &p,
            r.left(),
            r.top() + 24.0,
            about,
            sans(12.0),
            c.text2,
            room,
        );
        let knob = rect(r.right() - 44.0, r.center().y - 12.0, 44.0, 24.0);
        if form::switch(ui, c, knob, l.dlg_edit_quota_switch(), form.quota_on) {
            form.quota_on = !form.quota_on;
        }
        if !form.quota_on {
            return;
        }
        let r = form::row(ui, 56.0);
        let p = ui.painter().clone();
        let half = (r.width() - 12.0) / 2.0;
        let cap_ok = server_form::quota_cap(&form.cap).is_some();
        let day_ok = server_form::billing_day(&form.day).is_some();
        let inputs = [
            (
                l.dlg_edit_quota_cap(),
                &mut form.cap,
                "",
                l.dlg_edit_quota_cap_unit(),
                cap_ok,
            ),
            (
                l.dlg_edit_quota_day(),
                &mut form.day,
                l.dlg_edit_quota_day_pre(),
                l.dlg_edit_quota_day_suf(),
                day_ok,
            ),
        ];
        for (i, (name, value, prefix, suffix, ok)) in inputs.into_iter().enumerate() {
            let x = r.left() + (half + 12.0) * i as f32;
            paint::label(&p, x, r.top() + 6.0, name, c.text2);
            let input = rect(x, r.top() + 16.0, half, 40.0);
            form::field(
                ui,
                c,
                input,
                value,
                Field {
                    name,
                    prompt: false,
                    monospace: true,
                    warn: !ok,
                    prefix,
                    suffix,
                    ..Default::default()
                },
            );
        }
        form::notes(ui, c, &[l.dlg_edit_quota_note()]);
    });
}

fn delete(ctx: &egui::Context, c: &Colors, l: Lang, config: &Config, id: String) -> Outcome {
    let Some(at) = config.servers.iter().position(|s| s.id == id) else {
        return Outcome::Close;
    };
    let server = &config.servers[at];
    let name = if server.display_name.is_empty() {
        &server.id
    } else {
        &server.display_name
    };
    let title = l.dlg_delete_title(name);
    let button = l.dlg_delete_btn(&server.id);
    let actions = [
        Action {
            label: l.dialog_cancel(),
            icon: None,
            primary: false,
            on: true,
            focus: true,
        },
        Action {
            label: &button,
            icon: None,
            primary: true,
            on: true,
            focus: false,
        },
    ];
    let dialog = Dialog {
        kicker: l.dlg_delete_kicker(),
        title: &title,
        icon: pixel::TRASH,
        width: 460.0,
        hint: l.dialog_esc_foot(),
        actions: &actions,
    };
    let others: Vec<&Server> = config.servers.iter().filter(|s| s.id != id).collect();
    let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
        form::words(ui, l.dlg_delete_intro(), sans(13.0), c.text2);
        let r = form::row(ui, 52.0);
        let p = ui.painter().clone();
        p.rect_filled(r, 14.0, c.bg);
        let edge = Stroke::new(1.0, c.surface2);
        p.rect_stroke(r, 14.0, edge, StrokeKind::Inside);
        let flag = pos2(r.left() + 14.0, r.center().y - 12.0);
        flag_box(&p, c, flag, 3.0, &server.country_code);
        let order = l.dlg_delete_order(at + 1);
        let end = pos2(r.right() - 14.0, r.center().y);
        let align = Align2::RIGHT_CENTER;
        let shown = text(&p, end, align, &order, mono(10.0), c.text3, 0.0);
        let x = r.left() + 62.0;
        let room = shown.left() - x - 8.0;
        paint::line(&p, x, r.top() + 18.0, name, semibold(14.0), c.text, room);
        let mut sub = vec![server.id.clone()];
        if !server.country_code.is_empty() {
            sub.push(server.country_code.clone());
        }
        sub.push(format!("{}:{}", server.address, server.port));
        let sub = sub.join(" · ");
        paint::line(&p, x, r.top() + 36.0, &sub, mono(11.0), c.text3, room);

        let first = match others.as_slice() {
            [last] => Some(l.dlg_delete_note_last(&last.id)),
            [] => None,
            _ => Some(l.dlg_delete_note_others().into()),
        };
        let mut lines: Vec<&str> = first.iter().map(String::as_str).collect();
        lines.extend([l.dlg_delete_note_quota(), l.dlg_delete_note_sync()]);
        form::notes(ui, c, &lines);
    });
    match pressed {
        Some(Pressed::Action(1)) => {
            let mut next = config.clone();
            if config_edit::delete_server(&mut next, &id) {
                Outcome::Save(next)
            } else {
                Outcome::Close
            }
        }
        Some(_) => Outcome::Close,
        None => Outcome::Stay(Open::Delete(id)),
    }
}
