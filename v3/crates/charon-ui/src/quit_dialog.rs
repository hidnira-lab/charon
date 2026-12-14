//! "Charon is still connected": what closing should do while a session runs in
//! the service. Ported from v2 (`quit_while_connected_dialog.dart`).

use crate::form::{self, Action, Dialog, Pressed};
use crate::paint::{bold, mono, sans, semibold};
use crate::shell::{area, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use crate::{paint, pixel};
use eframe::egui::{self, Align2, Stroke, StrokeKind, Ui, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    HideToTray,
    QuitWindow,
    DisconnectAndQuit,
    Cancel,
}

pub fn show(ctx: &egui::Context, c: &Colors, l: Lang) -> Option<Choice> {
    let actions = [Action {
        label: l.dialog_cancel(),
        icon: None,
        primary: false,
        on: true,
        focus: true,
    }];
    let dialog = Dialog {
        kicker: l.dlg_quit_kicker(),
        title: l.dlg_quit_heading(),
        icon: pixel::CLOSE,
        width: 520.0,
        hint: l.dialog_esc_foot(),
        actions: &actions,
    };
    let mut picked = None;
    let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
        form::words(ui, l.dialog_quit_subtitle(), sans(13.0), c.text2);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
            let options = [
                (
                    Choice::HideToTray,
                    pixel::CHEV,
                    l.dialog_quit_hide_to_tray(),
                    l.dlg_quit_hide_desc(),
                    l.dlg_quit_tag_on(),
                    true,
                ),
                (
                    Choice::QuitWindow,
                    pixel::WINQ,
                    l.dialog_quit_window_only(),
                    l.dlg_quit_window_desc(),
                    l.dlg_quit_tag_on(),
                    true,
                ),
                (
                    Choice::DisconnectAndQuit,
                    pixel::POWER,
                    l.dialog_quit_disconnect(),
                    l.dlg_quit_disconnect_desc(),
                    l.dlg_quit_tag_off(),
                    false,
                ),
            ];
            for (choice, icon, title, desc, tag, on) in options {
                if option(ui, c, icon, title, desc, tag, on) {
                    picked = Some(choice);
                }
            }
        });
        form::notes(
            ui,
            c,
            &[l.dlg_quit_note1(), l.dlg_quit_note2(), l.dlg_quit_note3()],
        );
    });
    picked.or(match pressed {
        Some(Pressed::Action(_) | Pressed::Close) => Some(Choice::Cancel),
        None => None,
    })
}

/// A choice as a row: icon, name, what it does and whether the tunnel stays.
fn option(
    ui: &mut Ui,
    c: &Colors,
    icon: &str,
    title: &str,
    desc: &str,
    tag: &str,
    on: bool,
) -> bool {
    let width = ui.available_width();
    let text_width = width - 68.0;
    let p = ui.painter().clone();
    let galley = paint::wrapped(&p, desc, sans(12.0), c.text2, text_width, 3, 16.0, 0.0);
    let r = form::row(ui, galley.size().y + 42.0);
    let response = area(ui, r, ("quit", title), title);
    let p = ui.painter().clone();
    if response.hovered() {
        p.rect_filled(r, 14.0, c.surface2);
    }
    let stroke = Stroke::new(1.0, c.divider);
    p.rect_stroke(r, 14.0, stroke, StrokeKind::Inside);
    let tile = rect(r.left() + 12.0, r.top() + 12.0, 32.0, 32.0);
    p.rect_filled(tile, 9.0, c.surface2);
    pixel::icon(&p, tile.shrink(6.0), icon, c.text);
    let tone = if on { c.connected } else { c.idle };
    let w = paint::pill_width(&p, tag, bold(9.0), 8.0);
    let pill = rect(r.right() - 12.0 - w, r.top() + 10.0, w, 18.0);
    p.rect_filled(pill, 5.0, tone.soft);
    let at = pill.center();
    text(
        &p,
        at,
        Align2::CENTER_CENTER,
        tag,
        mono(9.0),
        tone.text,
        0.0,
    );
    let left = r.left() + 56.0;
    let room = pill.left() - left - 10.0;
    paint::line(
        &p,
        left,
        r.top() + 19.0,
        title,
        semibold(14.0),
        c.text,
        room,
    );
    p.galley(pos2(left, r.top() + 30.0), galley, c.text2);
    response.clicked()
}
