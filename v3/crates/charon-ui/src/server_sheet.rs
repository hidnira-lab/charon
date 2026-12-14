//! "Pick a server to try", opened from the held banners: the server that failed
//! is listed but cannot be picked. Ported from v2 (`choose_server_sheet.dart`).

use crate::form::{self, Action, Dialog, Pressed};
use crate::home_view::HomeView;
use crate::paint::{self, bold, mono, sans, semibold};
use crate::pixel;
use crate::server_dialogs::flag_box;
use crate::shell::{area, rect, text};
use crate::theme::Colors;
use eframe::egui::{self, Align2, Stroke, StrokeKind, pos2, vec2};

#[derive(Debug, PartialEq)]
pub enum Pick {
    Server(String),
    Close,
}

pub fn show(ctx: &egui::Context, c: &Colors, view: &HomeView) -> Option<Pick> {
    let l = view.lang;
    let actions = [Action {
        label: l.action_cancel(),
        icon: None,
        primary: false,
        on: true,
        focus: true,
    }];
    let dialog = Dialog {
        kicker: l.home_sheet_kicker(),
        title: l.home_sheet_title(),
        icon: pixel::NAV_SERVERS,
        width: 472.0,
        hint: l.home_sheet_foot(),
        actions: &actions,
    };
    let failed = view.active().or(view.servers().first());
    let tries = match view.snapshot.status.max_attempts {
        0 => 5,
        n => n,
    };
    let mut picked = None;
    let pressed = form::dialog(ctx, c, l, &dialog, |ui| {
        let code = failed.map_or("—", |s| s.id.as_str());
        let body = l.home_sheet_body(code, tries);
        form::words(ui, &body, sans(13.0), c.text2);
        ui.spacing_mut().item_spacing = vec2(0.0, 8.0);
        for (i, server) in view.servers().iter().enumerate() {
            let out = failed.is_some_and(|f| f.id == server.id);
            let country = server.country_code.to_ascii_uppercase();
            let name = if server.display_name.is_empty() {
                server.id.clone()
            } else {
                format!("{} · {}", server.id, server.display_name)
            };
            let meta = if out {
                l.home_sheet_meta_failed(&country, &server.address)
            } else {
                l.home_sheet_meta_order(&country, &server.address, i + 1)
            };
            let (tag, tone) = if out {
                (l.home_sheet_tag_failed(), c.transition)
            } else {
                (l.home_sheet_tag_try(), c.connected)
            };
            let r = form::row(ui, 60.0);
            // The failed one takes no press.
            let response = (!out).then(|| area(ui, r, ("try", i), &name));
            let hovered = response.as_ref().is_some_and(egui::Response::hovered);
            let p = ui.painter().clone();
            let fill = if out {
                c.bg
            } else if hovered {
                c.raised
            } else {
                c.surface2
            };
            p.rect_filled(r, 14.0, fill);
            let edge = if out { c.divider } else { c.control_border };
            p.rect_stroke(r, 14.0, Stroke::new(1.0, edge), StrokeKind::Inside);
            flag_box(
                &p,
                c,
                pos2(r.left() + 14.0, r.center().y - 12.0),
                3.0,
                &country,
            );
            let w = paint::pill_width(&p, tag, bold(10.0), 8.0);
            let pill = rect(r.right() - 14.0 - w, r.center().y - 11.0, w, 22.0);
            p.rect_filled(pill, 6.0, tone.soft);
            let at = pill.center();
            text(
                &p,
                at,
                Align2::CENTER_CENTER,
                tag,
                bold(10.0),
                tone.text,
                0.0,
            );
            let x = r.left() + 62.0;
            let room = pill.left() - x - 12.0;
            paint::line(&p, x, r.top() + 21.0, &name, semibold(14.0), c.text, room);
            paint::line(&p, x, r.top() + 41.0, &meta, mono(11.0), c.text3, room);
            if response.is_some_and(|r| r.clicked()) {
                picked = Some(Pick::Server(server.id.clone()));
            }
        }
    });
    picked.or(match pressed {
        Some(Pressed::Action(_) | Pressed::Close) => Some(Pick::Close),
        None => None,
    })
}
