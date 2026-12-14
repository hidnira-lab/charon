//! The one bar at the bottom of the window (Dialogs board): what was just done,
//! with Undo when it can be taken back. A new one replaces the one showing.
//! Ported from v2 (`toast.dart`, `toast_host.dart`).

use crate::paint::{bold, mono, semibold};
use crate::shell::{area, rect, text};
use crate::tr::Lang;
use crate::{paint, pixel};
use charon_core::proto::{Config, Server};
use eframe::egui::{self, Align2, Color32, pos2, vec2};

/// A deleted server, as much as is needed to put it back where it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Removed {
    server: Server,
    index: usize,
    chosen: bool,
}

impl Removed {
    /// `None` when the list already has that server again.
    pub fn restore(&self, mut config: Config) -> Option<Config> {
        if config.servers.iter().any(|s| s.id == self.server.id) {
            return None;
        }
        let at = self.index.min(config.servers.len());
        config.servers.insert(at, self.server.clone());
        if self.chosen {
            config.chosen_server_id = self.server.id.clone();
        }
        Some(config)
    }
}

#[derive(Debug)]
pub struct Toast {
    text: String,
    undo: Option<Removed>,
    /// Egui's clock when it first showed.
    since: Option<f64>,
}

impl Toast {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            undo: None,
            since: None,
        }
    }

    /// With Undo it stays longer, so the button can be reached.
    fn lifetime(&self) -> f64 {
        if self.undo.is_some() { 8.0 } else { 5.0 }
    }
}

fn label(s: &Server) -> String {
    if s.display_name.is_empty() {
        s.id.clone()
    } else {
        format!("{} · {}", s.id, s.display_name)
    }
}

/// What to say about a change of the server list; `carrying` is the server the
/// tunnel runs on.
pub fn of_change(
    l: Lang,
    before: &Config,
    after: &Config,
    carrying: Option<&str>,
) -> Option<Toast> {
    let has = |list: &Config, id: &str| list.servers.iter().any(|s| s.id == id);
    if let Some(added) = after.servers.iter().find(|s| !has(before, &s.id)) {
        let order = after.servers.iter().position(|s| s.id == added.id)? + 1;
        return Some(Toast::new(l.toast_server_added(label(added), order)));
    }
    if let Some((index, gone)) = before
        .servers
        .iter()
        .enumerate()
        .find(|(_, s)| !has(after, &s.id))
    {
        let mut toast = Toast::new(l.toast_server_deleted(label(gone)));
        toast.undo = Some(Removed {
            server: gone.clone(),
            index,
            chosen: before.chosen_server_id == gone.id,
        });
        return Some(toast);
    }
    let edited = after
        .servers
        .iter()
        .find(|s| !before.servers.iter().any(|b| b == *s))?;
    Some(Toast::new(if carrying == Some(edited.id.as_str()) {
        l.toast_server_saved_active(&edited.id)
    } else {
        l.toast_server_saved(&edited.id)
    }))
}

pub enum Press {
    Undo(Removed),
}

/// Draws the bar, and takes the toast away when its time is up or it is closed.
pub fn show(
    ctx: &egui::Context,
    light: bool,
    l: Lang,
    still: bool,
    slot: &mut Option<Toast>,
) -> Option<Press> {
    let toast = slot.as_mut()?;
    let now = ctx.input(|i| i.time);
    let since = *toast.since.get_or_insert(now);
    let left = since + toast.lifetime() - now;
    if left <= 0.0 {
        *slot = None;
        return None;
    }
    // It rises 12 px into place.
    let t = if still {
        1.0
    } else {
        ((now - since) / 0.24).min(1.0) as f32
    };
    let t = 1.0 - (1.0 - t).powi(3);
    if t < 1.0 {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }

    let gray = Color32::from_gray;
    let (bar, ink, square, close_ink) = if light {
        (
            gray(0x1A),
            gray(0xF5),
            Color32::from_rgb(0x2B, 0x68, 0x94),
            gray(0x8A),
        )
    } else {
        (
            gray(0xED),
            gray(0x12),
            Color32::from_rgb(0x60, 0xA1, 0xD9),
            gray(0x5C),
        )
    };

    let mut pressed = None;
    let mut closed = false;
    egui::Area::new(egui::Id::unique("undo-toast"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -18.0 + 12.0 * (1.0 - t)))
        .show(ctx, |ui| {
            ui.set_opacity(t);
            let p = ui.painter().clone();
            let font = semibold(13.0);
            let words = p
                .layout_no_wrap(toast.text.clone(), font.clone(), ink)
                .size()
                .x
                .min(640.0);
            let undo = toast.undo.as_ref().map(|_| l.toast_undo());
            let undo_width = undo.map_or(0.0, |u| {
                p.layout_no_wrap(u.into(), bold(11.0), bar).size().x + 24.0
            });
            let gap = if undo.is_some() { 14.0 } else { 0.0 };
            let width = 16.0 + 8.0 + 14.0 + words + gap + undo_width + 14.0 + 30.0 + 8.0;
            let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), egui::Sense::hover());
            let p = ui.painter().clone();
            let shadow = egui::Shadow {
                offset: [0, 12],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(if light { 0x33 } else { 0x80 }),
            };
            p.add(shadow.as_shape(r, 12.0));
            p.rect_filled(r, 12.0, bar);
            let mid = r.center().y;
            p.rect_filled(rect(r.left() + 16.0, mid - 4.0, 8.0, 8.0), 0.0, square);
            paint::line(&p, r.left() + 38.0, mid, &toast.text, font, ink, words);
            let mut x = r.left() + 38.0 + words;
            if let Some(name) = undo {
                let button = rect(x + gap, mid - 15.0, undo_width, 30.0);
                let response = area(ui, button, "undo", name);
                p.rect_filled(button, 8.0, ink);
                let at = button.center();
                text(&p, at, Align2::CENTER_CENTER, name, mono(11.0), bar, 0.0);
                if response.clicked() {
                    pressed = toast.undo.clone().map(Press::Undo);
                }
                x = button.right();
            }
            let close = egui::Rect::from_min_size(pos2(x + 14.0, mid - 15.0), vec2(30.0, 30.0));
            let response = area(ui, close, "toast-close", l.toast_dismiss());
            let mark = egui::Rect::from_center_size(close.center(), vec2(16.0, 16.0));
            pixel::icon(&p, mark, pixel::CLOSE, close_ink);
            closed = response.clicked();
        });
    if closed || pressed.is_some() {
        *slot = None;
        ctx.request_repaint();
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(ids: &[&str]) -> Config {
        Config {
            servers: ids
                .iter()
                .map(|id| Server {
                    id: (*id).into(),
                    ..Default::default()
                })
                .collect(),
            chosen_server_id: ids.first().copied().unwrap_or_default().into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_deleted_server_comes_back_where_it_was() {
        let before = config(&["SRV-01", "SRV-02", "SRV-03"]);
        let mut after = before.clone();
        after.servers.remove(0);
        after.chosen_server_id = "SRV-02".into();
        let toast = of_change(Lang::En, &before, &after, None).unwrap();
        assert_eq!(toast.lifetime(), 8.0);
        let undo = toast.undo.unwrap();
        assert_eq!(undo.restore(after.clone()), Some(before.clone()));
        assert_eq!(undo.restore(before), None);
    }

    #[test]
    fn adding_and_saving_have_no_undo() {
        let one = config(&["SRV-01"]);
        let two = config(&["SRV-01", "SRV-02"]);
        let added = of_change(Lang::En, &one, &two, None).unwrap();
        assert!(added.undo.is_none() && added.text.contains("#2"));
        let mut renamed = one.clone();
        renamed.servers[0].display_name = "Home".into();
        let saved = of_change(Lang::En, &one, &renamed, Some("SRV-01")).unwrap();
        assert!(saved.undo.is_none() && saved.text.contains("next connect"));
        assert!(of_change(Lang::En, &one, &one, None).is_none());
    }
}
