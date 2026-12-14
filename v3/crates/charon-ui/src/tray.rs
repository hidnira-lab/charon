//! The tray icon and its menu.
//!
//! Events arrive on the main thread inside the window's message pump, even
//! while the window is hidden and egui runs no frames. So the window is shown
//! with Win32 calls there, not with egui viewport commands.

use crate::tray_view::{Command, Item, Model, Tone};
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct Tray {
    icon: TrayIcon,
    picked: Receiver<Command>,
    /// What the icon shows now, so the same thing is not set twice.
    shown: Option<(Model, bool)>,
}

/// The 16 x 16 ghost of the tray.
const BODY: [&str; 16] = [
    "................",
    ".......WW.......",
    ".......WW.......",
    ".......WW.......",
    "......WWWW......",
    "......WEWE......",
    ".....WWEWEW.....",
    "....WWWWWWWW....",
    "..WWWWWWWWWWWW..",
    ".....WWWWWW.....",
    "......GGGG......",
    "......GGGG......",
    ".......GG.......",
    ".......GG.......",
    ".......GG.......",
    "................",
];

/// RGBA at twice the grid, which Windows scales to the taskbar. Every tone but
/// idle carries a coloured square in its lower right corner.
fn pixels(tone: Tone, light: bool) -> Vec<u8> {
    let fill = match (tone, light) {
        (Tone::Idle, _) => None,
        (Tone::Transition, false) => Some(0xE3B579),
        (Tone::Connected, false) => Some(0x60A1D9),
        (Tone::Critical, false) => Some(0xDC7C7D),
        (Tone::Transition, true) => Some(0x905B2F),
        (Tone::Connected, true) => Some(0x2B6894),
        (Tone::Critical, true) => Some(0xC24548),
    };
    let outline = if light { 0xF3F3F3 } else { 0x1F1F1F };
    let mut grid: Vec<Vec<char>> = BODY.iter().map(|r| r.chars().collect()).collect();
    if fill.is_some() {
        for (y, row) in grid.iter_mut().enumerate() {
            for (x, cell) in row.iter_mut().enumerate().skip(10) {
                if (11..=14).contains(&y) {
                    if (11..=14).contains(&x) {
                        *cell = 'B';
                    } else if *cell != '.' {
                        *cell = 'K';
                    }
                } else if y == 10 && *cell != '.' {
                    *cell = 'K';
                }
            }
        }
    }
    let color = |c: char| match c {
        'W' => Some(0xFFFFFF),
        'G' => Some(0xE1E1E1),
        'E' => Some(0x1E1E1E),
        'B' => fill,
        'K' => Some(outline),
        _ => None,
    };
    let mut out = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            match color(grid[y / 2][x / 2]) {
                Some(rgb) => out.extend([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255]),
                None => out.extend([0; 4]),
            }
        }
    }
    out
}

fn image(tone: Tone, light: bool) -> Option<Icon> {
    Icon::from_rgba(pixels(tone, light), 32, 32).ok()
}

/// A menu reads `&` as a shortcut mark, and a tab starts the right column.
fn line(label: &str, note: &str) -> String {
    let clean = |s: &str| s.replace('&', "&&").replace(['\t', '\n'], " ");
    if note.is_empty() {
        clean(label)
    } else {
        format!("{}\t{}", clean(label), clean(note))
    }
}

/// Adds `items` to a menu or a submenu.
fn fill(items: &[Item], append: &dyn Fn(&dyn tray_icon::menu::IsMenuItem)) {
    for item in items {
        match item {
            Item::Separator => append(&PredefinedMenuItem::separator()),
            Item::Entry {
                label,
                note,
                command,
                checked,
            } => {
                let words = line(label, note);
                let on = command.is_some();
                // A line that cannot be picked still needs an id of its own.
                let id = command.as_ref().map_or_else(String::new, Command::id);
                match checked {
                    Some(checked) => {
                        append(&CheckMenuItem::with_id(id, words, on, *checked, None));
                    }
                    None => append(&MenuItem::with_id(id, words, on, None)),
                }
            }
            Item::Sub {
                label,
                enabled,
                items,
            } => {
                let sub = Submenu::new(line(label, ""), *enabled);
                fill(items, &|i| {
                    let _ = sub.append(i);
                });
                append(&sub);
            }
        }
    }
}

impl Tray {
    /// `None` when Windows gave no tray icon; the window then behaves as one
    /// without it.
    pub fn new(ctx: &egui::Context, hwnd: usize) -> Option<Self> {
        let icon = TrayIconBuilder::new()
            .with_menu_on_left_click(false)
            .with_tooltip("Charon")
            .with_icon(image(Tone::Idle, false)?)
            .build()
            .ok()?;
        let (tx, picked) = channel();
        let wake = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                crate::window::show(hwnd);
                wake.request_repaint();
            }
        }));
        let wake = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Some(command) = Command::from_id(e.id.as_ref()) {
                let _ = tx.send(command);
                wake.request_repaint();
            }
        })));
        Some(Self {
            icon,
            picked,
            shown: None,
        })
    }

    pub fn update(&mut self, model: Model, light: bool) {
        if self
            .shown
            .as_ref()
            .is_some_and(|(m, l)| *m == model && *l == light)
        {
            return;
        }
        let menu = Menu::new();
        fill(&model.menu, &|i| {
            let _ = menu.append(i);
        });
        self.icon.set_menu(Some(Box::new(menu)));
        let _ = self.icon.set_icon(image(model.tone, light));
        let _ = self.icon.set_tooltip(Some(&model.tooltip));
        self.shown = Some((model, light));
    }

    /// What was picked from the menu since the last call. A check mark Windows
    /// flipped by itself is set right by the next `update`.
    pub fn picked(&mut self) -> Vec<Command> {
        let picked: Vec<_> = self.picked.try_iter().collect();
        if !picked.is_empty() {
            self.shown = None;
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_running_session_colours_the_corner() {
        let at = |x: usize, y: usize, tone| pixels(tone, false)[(y * 32 + x) * 4..][..4].to_vec();
        assert_eq!(at(24, 24, Tone::Idle)[3], 0);
        assert_eq!(at(24, 24, Tone::Connected), [0x60, 0xA1, 0xD9, 0xFF]);
        assert_eq!(line("A & B", "x"), "A && B\tx");
    }
}
