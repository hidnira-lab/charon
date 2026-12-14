//! The controls the pages and dialogs share: round buttons, the notched text
//! field, the switch and the dialog shell of the Dialogs board.

use crate::paint::{bold, mono, sans, semibold};
use crate::shell::{area, notch, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use crate::{paint, pixel};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Layout, Painter, Pos2, Rect, Response, RichText,
    Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

/// A 40 px square with an icon. Dimmed and deaf when not `on`.
pub fn icon_button(
    ui: &Ui,
    c: &Colors,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
    icon: &str,
    on: bool,
) -> bool {
    let p = ui.painter();
    let ink_at = Rect::from_center_size(r.center(), vec2(20.0, 20.0));
    if !on {
        pixel::icon(p, ink_at, icon, c.text2.gamma_multiply(0.35));
        off_button(ui, r, id, label);
        return false;
    }
    let response = area(ui, r, id, label);
    let ink = if response.hovered() {
        p.rect_filled(r, 12.0, c.surface2);
        c.text
    } else {
        c.text2
    };
    pixel::icon(p, ink_at, icon, ink);
    response.on_hover_text(label).clicked()
}

/// A button that cannot be used still says its name.
pub(crate) fn off_button(
    ui: &Ui,
    r: Rect,
    id: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
) -> egui::Response {
    let response = ui.interact(r, ui.scope_id().with(id), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, false, label));
    response
}

/// The main button: a light pill with its words and an accent disc.
pub fn cta_width(p: &Painter, label: &str, height: f32) -> f32 {
    paint::pill_width(p, label, bold(12.0), 0.0) + 16.0 + 12.0 + (height - 10.0) + 5.0
}

pub fn cta(p: &Painter, c: &Colors, r: Rect, label: &str, icon: &str, on: bool) {
    let dim = if on { 1.0 } else { 0.4 };
    p.rect_filled(r, r.height() / 2.0, c.text.gamma_multiply(dim));
    let at = pos2(r.left() + 16.0, r.center().y);
    text(p, at, Align2::LEFT_CENTER, label, bold(12.0), c.bg, 0.0);
    let radius = (r.height() - 10.0) / 2.0;
    let disc = pos2(r.right() - 5.0 - radius, r.center().y);
    p.circle_filled(disc, radius, c.accent.gamma_multiply(dim));
    let size = if radius > 16.0 { 18.0 } else { 16.0 };
    let ink_at = Rect::from_center_size(disc, vec2(size, size));
    pixel::icon(p, ink_at, icon, c.on_accent);
}

/// An outlined pill, with an icon before the words when given.
pub fn outline_width(p: &Painter, label: &str, icon: bool) -> f32 {
    paint::pill_width(p, label, bold(12.0), 16.0) + if icon { 24.0 } else { 0.0 }
}

#[allow(clippy::too_many_arguments)]
pub fn outline(
    p: &Painter,
    c: &Colors,
    r: Rect,
    label: &str,
    icon: Option<&str>,
    edge: Color32,
    hot: bool,
    on: bool,
) {
    let dim = if on { 1.0 } else { 0.45 };
    let radius = r.height() / 2.0;
    if hot && on {
        p.rect_filled(r, radius, c.surface2);
    }
    let stroke = Stroke::new(1.0, edge.gamma_multiply(dim));
    p.rect_stroke(r, radius, stroke, StrokeKind::Inside);
    let ink = c.text.gamma_multiply(dim);
    let words = paint::pill_width(p, label, bold(12.0), 0.0);
    let lead = if icon.is_some() { 24.0 } else { 0.0 };
    let x = r.center().x - (words + lead) / 2.0;
    if let Some(icon) = icon {
        let at = rect(x, r.center().y - 9.0, 18.0, 18.0);
        pixel::icon(p, at, icon, ink);
    }
    let at = pos2(x + lead, r.center().y);
    text(p, at, Align2::LEFT_CENTER, label, bold(12.0), ink, 0.0);
}

pub struct Field<'a> {
    /// The accessible name.
    pub name: &'a str,
    pub hint: &'a str,
    /// The ">" before the text.
    pub prompt: bool,
    pub monospace: bool,
    pub warn: bool,
    /// Words before the text, inside the field.
    pub prefix: &'a str,
    pub suffix: &'a str,
}

impl Default for Field<'_> {
    fn default() -> Self {
        Self {
            name: "",
            hint: "",
            prompt: true,
            monospace: false,
            warn: false,
            prefix: "",
            suffix: "",
        }
    }
}

/// A one line text field with stepped corners, amber when `warn`.
pub fn field(ui: &mut Ui, c: &Colors, r: Rect, value: &mut String, f: Field) -> Response {
    let p = ui.painter().clone();
    let frame = if f.warn {
        c.transition.dot
    } else {
        c.control_border
    };
    notch(&p, r, 6.0, frame);
    notch(&p, r.shrink(1.0), 6.0, c.bg);
    let mut left = r.left() + 14.0;
    if f.prompt {
        let at = pos2(left, r.center().y);
        text(
            &p,
            at,
            Align2::LEFT_CENTER,
            ">",
            bold(14.0),
            c.accent_text,
            0.0,
        );
        left += 16.0;
    }
    if !f.prefix.is_empty() {
        let at = pos2(left, r.center().y);
        let align = Align2::LEFT_CENTER;
        let shown = text(&p, at, align, f.prefix, mono(10.0), c.text3, 0.0);
        left = shown.right() + 8.0;
    }
    let mut right = r.right() - 12.0;
    if !f.suffix.is_empty() {
        let at = pos2(right, r.center().y);
        let shown = text(
            &p,
            at,
            Align2::RIGHT_CENTER,
            f.suffix,
            mono(10.0),
            c.text3,
            0.0,
        );
        right = shown.left() - 8.0;
    }
    let font = if f.monospace { mono(13.0) } else { sans(14.0) };
    let inner = Rect::from_min_max(
        pos2(left, r.center().y - 10.0),
        pos2(right, r.center().y + 10.0),
    );
    let response = ui.put(
        inner,
        egui::TextEdit::singleline(value)
            .frame(Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(font.clone())
            .text_color(c.text)
            .hint_text(RichText::new(f.hint).font(font).color(c.text3))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    let name = f.name.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
    response
}

/// A 44 x 24 switch. True when it was pressed.
pub fn switch(ui: &Ui, c: &Colors, r: Rect, label: &str, on: bool) -> bool {
    let response = area(ui, r, ("switch", label), label);
    let p = ui.painter();
    let track = if on { c.accent } else { c.surface2 };
    p.rect_filled(r, r.height() / 2.0, track);
    let edge = if on { c.accent } else { c.control_border };
    let stroke = Stroke::new(1.0, edge);
    p.rect_stroke(r, r.height() / 2.0, stroke, StrokeKind::Inside);
    let knob = r.height() / 2.0 - 4.0;
    let x = if on {
        r.right() - 4.0 - knob
    } else {
        r.left() + 4.0 + knob
    };
    let ink = if on { c.on_accent } else { c.text2 };
    p.circle_filled(pos2(x, r.center().y), knob, ink);
    response.clicked()
}

/// A segmented control: the picked part is filled with the text colour. `off`
/// is a part that cannot be picked. Icons may be fewer than labels, or none.
#[allow(clippy::too_many_arguments)]
pub fn segments(
    ui: &Ui,
    c: &Colors,
    track: Rect,
    labels: &[&str],
    icons: &[&str],
    picked: usize,
    off: Option<usize>,
    id: &str,
) -> Option<usize> {
    let p = ui.painter();
    p.rect_filled(track, 10.0, c.surface2);
    let n = labels.len() as f32;
    let width = (track.width() - 6.0 - 2.0 * (n - 1.0)) / n;
    let size = if track.height() > 30.0 { 10.0 } else { 9.0 };
    let mut pressed = None;
    let left_of = |i: usize| track.left() + 3.0 + i as f32 * (width + 2.0);
    // The pill slides to the picked segment (board: segA).
    let slide = if ui.style().animation_time > 0.0 {
        0.28
    } else {
        0.0
    };
    let at =
        ui.ctx()
            .animate_value_with_time(ui.scope_id().with((id, "pill")), left_of(picked), slide);
    let pill = rect(at, track.top() + 3.0, width, track.height() - 6.0);
    p.rect_filled(pill, 7.0, c.text);
    for (i, name) in labels.iter().enumerate() {
        let x = left_of(i);
        let r = rect(x, track.top() + 3.0, width, track.height() - 6.0);
        let dead = off == Some(i);
        let response = if dead {
            off_button(ui, r, (id, i), name)
        } else {
            area(ui, r, (id, i), name)
        };
        let off_ink = if dead {
            c.text2.gamma_multiply(0.45)
        } else if response.hovered() {
            c.text
        } else {
            c.text2
        };
        // A label under the moving pill takes its ink as the pill covers it.
        let covered = (1.0 - (pill.left() - x).abs() / width).clamp(0.0, 1.0);
        let ink = off_ink.lerp_to_gamma(c.bg, covered);
        let words = paint::pill_width(p, name, bold(size), 0.0) + name.chars().count() as f32 * 0.6;
        let lead = if icons.get(i).is_some() { 20.0 } else { 0.0 };
        let left = r.center().x - (words + lead) / 2.0;
        if let Some(icon) = icons.get(i) {
            let at = rect(left, r.center().y - 7.0, 14.0, 14.0);
            pixel::icon(p, at, icon, ink);
        }
        let at = pos2(left + lead, r.center().y);
        text(p, at, Align2::LEFT_CENTER, name, bold(size), ink, 0.6);
        if response.clicked() && !dead {
            pressed = Some(i);
        }
    }
    pressed
}

/// A paragraph that wraps at the width of its column.
pub fn words(ui: &mut Ui, s: &str, font: FontId, color: Color32) -> Response {
    ui.add(egui::Label::new(RichText::new(s).font(font).color(color)).wrap())
}

/// The kicker over a section: mono bold with a leading ">".
pub fn kicker(ui: &mut Ui, c: &Colors, s: &str) {
    words(ui, &format!("> {s}"), bold(10.0), c.text2);
}

/// A button of a dialog's foot.
pub struct Action<'a> {
    pub label: &'a str,
    pub icon: Option<&'a str>,
    pub primary: bool,
    pub on: bool,
    /// Takes the keyboard when the dialog opens.
    pub focus: bool,
}

pub struct Dialog<'a> {
    pub kicker: &'a str,
    pub title: &'a str,
    pub icon: &'a str,
    pub width: f32,
    pub hint: &'a str,
    /// Left to right.
    pub actions: &'a [Action<'a>],
}

/// What the dialog was asked: the index of an action, or to go away (the cross,
/// Esc, a press beside it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pressed {
    Action(usize),
    Close,
}

pub fn dialog(
    ctx: &egui::Context,
    c: &Colors,
    lang: Lang,
    d: &Dialog,
    body: impl FnOnce(&mut Ui),
) -> Option<Pressed> {
    let mut pressed = None;
    let frame = Frame::NONE
        .fill(c.raised)
        .stroke(Stroke::new(1.0, c.divider))
        .corner_radius(20);
    let modal = egui::Modal::new(egui::Id::unique("charon-dialog"))
        .frame(frame)
        .backdrop_color(c.scrim)
        .show(ctx, |ui| {
            ui.set_width(d.width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let (head, _) = ui.allocate_exact_size(vec2(d.width, 62.0), Sense::hover());
            let p = ui.painter().clone();
            let tile = Rect::from_min_size(head.min + vec2(22.0, 18.0), vec2(40.0, 40.0));
            p.rect_filled(tile, 12.0, c.surface2);
            let ink = Rect::from_center_size(tile.center(), vec2(22.0, 22.0));
            pixel::icon(&p, ink, d.icon, c.text);
            let x = tile.right() + 14.0;
            paint::label(
                &p,
                x,
                head.top() + 27.0,
                &format!("> {}", d.kicker),
                c.text3,
            );
            paint::line(
                &p,
                x,
                head.top() + 47.0,
                d.title,
                semibold(18.0),
                c.text,
                head.right() - 62.0 - x,
            );
            let close = Rect::from_min_size(
                pos2(head.right() - 54.0, head.top() + 18.0),
                vec2(40.0, 40.0),
            );
            if icon_button(ui, c, close, "close", lang.dlg_close(), pixel::CLOSE, true) {
                pressed = Some(Pressed::Close);
            }

            egui::ScrollArea::vertical()
                .max_height(560.0)
                .show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 22,
                            right: 22,
                            top: 16,
                            bottom: 18,
                        })
                        .show(ui, |ui| {
                            ui.set_width(d.width - 44.0);
                            ui.spacing_mut().item_spacing = vec2(0.0, 14.0);
                            body(ui);
                        });
                });

            let foot_fill = Frame::NONE
                .fill(c.bg)
                .corner_radius(egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 19,
                    se: 19,
                })
                .inner_margin(egui::Margin {
                    left: 22,
                    right: 16,
                    top: 14,
                    bottom: 16,
                });
            foot_fill.show(ui, |ui| {
                ui.set_width(d.width - 38.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
                    for (i, a) in d.actions.iter().enumerate().rev() {
                        if action(ui, c, i, a) {
                            pressed = Some(Pressed::Action(i));
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if !d.hint.is_empty() {
                            words(ui, &format!("> {}", d.hint), mono(10.0), c.text3);
                        }
                    });
                });
            });
        });
    if modal.should_close() {
        pressed = pressed.or(Some(Pressed::Close));
    }
    pressed
}

fn action(ui: &mut Ui, c: &Colors, i: usize, a: &Action) -> bool {
    let p = ui.painter().clone();
    let width = match (a.primary, a.icon) {
        (true, Some(_)) => cta_width(&p, a.label, 40.0),
        _ => outline_width(&p, a.label, false),
    };
    let (r, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
    let response = area(ui, r, ("action", i), a.label);
    if a.focus {
        response.request_focus();
    }
    match (a.primary, a.icon) {
        (true, Some(icon)) => cta(&p, c, r, a.label, icon, a.on),
        (true, None) => {
            p.rect_filled(r, 20.0, c.text);
            let at = r.center();
            text(
                &p,
                at,
                Align2::CENTER_CENTER,
                a.label,
                bold(12.0),
                c.bg,
                0.0,
            );
        }
        _ => {
            let edge = c.control_border;
            outline(&p, c, r, a.label, a.icon, edge, response.hovered(), a.on);
        }
    }
    a.on && response.clicked()
}

/// Lines of small print, each with its own ">".
pub fn notes(ui: &mut Ui, c: &Colors, lines: &[&str]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for line in lines {
            words(ui, &format!("> {line}"), mono(10.0), c.text3);
        }
    });
}

/// A boxed group inside a dialog.
pub fn panel(ui: &mut Ui, c: &Colors, body: impl FnOnce(&mut Ui)) {
    let width = ui.available_width() - 28.0 - 2.0;
    Frame::NONE
        .fill(c.bg)
        .stroke(Stroke::new(1.0, c.surface2))
        .corner_radius(14)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 10.0;
            body(ui);
        });
}

/// Room for a custom drawn row of `height` across the column.
pub fn row(ui: &mut Ui, height: f32) -> Rect {
    let width = ui.available_width();
    ui.allocate_exact_size(vec2(width, height), Sense::hover())
        .0
}

/// A dot of the warning colour and a line beside it.
pub fn warning(ui: &mut Ui, c: &Colors, s: &str) {
    let r = row(ui, 18.0);
    let p = ui.painter().clone();
    let dot = Rect::from_center_size(Pos2::new(r.left() + 4.0, r.center().y), vec2(8.0, 8.0));
    p.rect_filled(dot, 0.0, c.transition.dot);
    paint::line(
        &p,
        r.left() + 16.0,
        r.center().y,
        s,
        sans(12.0),
        c.transition.text,
        r.width() - 16.0,
    );
}
