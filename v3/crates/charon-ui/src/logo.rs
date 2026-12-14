//! The living logo at the top of the rail: Charon's ghost whose eyes glance and
//! blink. Poking it says hi, then hmm, then gets cross on the fourth quick poke
//! (Home board). Ported from v2 (`living_logo.dart`).

use crate::paint::bold;
use crate::pixel;
use crate::shell::{area, rect, text};
use crate::theme::Colors;
use crate::tr::Lang;
use eframe::egui::{self, Align2, Color32, Pos2, Ui, pos2, vec2};
use std::time::Duration;

/// The ghost of the mark without its eyes.
const BODY: [&str; 16] = [
    "................",
    ".......WW.......",
    ".......WW.......",
    ".......WW.......",
    "......WWWW......",
    "......WWWW......",
    ".....WWWWWW.....",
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Face {
    Neutral,
    Hi,
    Hmm,
    Angry,
    Lid,
}

impl Face {
    /// Eye pixels on the 16 grid (the board's LOGO_EX).
    fn eyes(self) -> &'static [(u8, u8)] {
        match self {
            Self::Neutral => &[(6, 6), (6, 7), (9, 6), (9, 7)],
            Self::Hi => &[(5, 7), (6, 6), (7, 7), (8, 7), (9, 6), (10, 7)],
            Self::Hmm | Self::Lid => &[(5, 7), (6, 7), (9, 7), (10, 7)],
            Self::Angry => &[(6, 5), (7, 6), (9, 5), (8, 6), (6, 7), (9, 7)],
        }
    }
}

// The loops start part way in, as on the board.
const GLANCE: (u64, u64, [u64; 4]) = (6400, 2100, [1728, 2624, 3776, 4672]);
const BLINK: (u64, u64, [u64; 2]) = (3900, 1300, [3471, 3627]);

/// Where the eyes look at `ms`: -1, 0 or 1 pixel.
fn glance(ms: u64) -> i8 {
    let (period, start, at) = GLANCE;
    match (ms + start) % period {
        t if t >= at[0] && t < at[1] => 1,
        t if t >= at[2] && t < at[3] => -1,
        _ => 0,
    }
}

fn blinks(ms: u64) -> bool {
    let (period, start, at) = BLINK;
    (at[0]..at[1]).contains(&((ms + start) % period))
}

/// How long until the eyes change, so nothing is drawn in between.
fn until_change(ms: u64) -> u64 {
    let next = |period: u64, start: u64, at: &[u64]| {
        let t = (ms + start) % period;
        at.iter()
            .find(|&&a| a > t)
            .map_or_else(|| period - t + at[0], |a| a - t)
    };
    next(GLANCE.0, GLANCE.1, &GLANCE.2).min(next(BLINK.0, BLINK.1, &BLINK.2))
}

/// The vertical hop of a friendly poke.
fn hop(ms: u64) -> f32 {
    [0.0, -2.0, -4.0, -2.0]
        .get((ms * 2 / 125) as usize)
        .copied()
        .unwrap_or(0.0)
}

/// The shake of an angry one, twice.
fn shake(ms: u64) -> f32 {
    if ms >= 750 {
        return 0.0;
    }
    [0.0, -3.0, 3.0, -3.0, 3.0][((ms % 375) / 75) as usize]
}

#[derive(Default)]
pub struct LivingLogo {
    taps: u32,
    /// Egui's clock in ms at the last poke, while its face shows.
    poked: Option<u64>,
}

impl LivingLogo {
    fn mood(&self) -> Face {
        match self.taps {
            4.. => Face::Angry,
            2.. => Face::Hmm,
            _ => Face::Hi,
        }
    }

    fn poke(&mut self, now: u64) {
        let quick = self.poked.is_some_and(|at| now - at < 2000);
        self.taps = if quick { self.taps + 1 } else { 1 };
        self.poked = Some(now);
    }

    /// The face of a poke and how long ago it was, while it lasts.
    fn reacting(&self, now: u64) -> Option<(Face, u64)> {
        let since = now.checked_sub(self.poked?)?;
        let face = self.mood();
        let lasts = if face == Face::Angry { 2200 } else { 1600 };
        (since < lasts).then_some((face, since))
    }

    /// Draws the ghost 32 px wide at `at`. It does not answer while the tunnel
    /// is busy, and `animate` false holds it still.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        c: &Colors,
        lang: Lang,
        at: Pos2,
        pokable: bool,
        animate: bool,
    ) {
        let ctx = ui.ctx().clone();
        let now = (ctx.input(|i| i.time) * 1000.0) as u64;
        let hit = rect(at.x, at.y, 32.0, 32.0);
        let response = area(ui, hit, "logo", "Charon");
        if pokable
            && response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        {
            self.poke(now);
        }
        let p = ui.painter().clone();
        let reacting = self.reacting(now);
        let (dx, dy) = match reacting {
            Some((Face::Angry, since)) if animate => (shake(since), 0.0),
            Some((_, since)) if animate => (0.0, hop(since)),
            _ => (0.0, 0.0),
        };
        let at = at + vec2(dx, dy);
        let (face, look) = match reacting {
            Some((face, _)) => (face, 0),
            None if animate && blinks(now) => (Face::Lid, glance(now)),
            None if animate => (Face::Neutral, glance(now)),
            None => (Face::Neutral, 0),
        };
        ghost(&p, at, c.light, face, look);

        if let Some((face, since)) = reacting {
            let words = match face {
                Face::Angry => lang.logo_poke_angry(),
                Face::Hmm => lang.logo_poke_hmm(),
                _ => lang.logo_poke_hi(),
            };
            bubble(&ctx, c, words, hit.min + vec2(44.0, 2.0), animate, since);
            // The hop, the shake and the bubble move in steps of a few frames.
            ctx.request_repaint_after(Duration::from_millis(if since < 750 { 40 } else { 200 }));
        } else if animate {
            ctx.request_repaint_after(Duration::from_millis(until_change(now).max(1)));
        }
    }
}

fn ghost(p: &egui::Painter, at: Pos2, light: bool, face: Face, look: i8) {
    if light {
        let outline = Color32::from_rgb(0x2A, 0x2A, 0x2A);
        for d in [
            vec2(2.0, 0.0),
            vec2(-2.0, 0.0),
            vec2(0.0, 2.0),
            vec2(0.0, -2.0),
        ] {
            pixel::sprite(p, at + d, &BODY, 2.0, |c| (c != '.').then_some(outline));
        }
    }
    pixel::sprite(p, at, &BODY, 2.0, |c| match c {
        'W' => Some(Color32::WHITE),
        'G' => Some(Color32::from_rgb(0xE1, 0xE1, 0xE1)),
        _ => None,
    });
    for &(x, y) in face.eyes() {
        let x = f32::from(x) + f32::from(look);
        let dot = rect(at.x + x * 2.0, at.y + f32::from(y) * 2.0, 2.0, 2.0);
        p.rect_filled(dot, 0.0, Color32::from_rgb(0x1E, 0x1E, 0x1E));
    }
}

/// Notched like the board's, popping in from 4 px to the left.
fn bubble(ctx: &egui::Context, c: &Colors, words: &str, at: Pos2, animate: bool, since: u64) {
    let (shown, slide) = match since {
        0..80 if animate => (0.0, -4.0),
        80..160 if animate => (0.5, -2.0),
        _ => (1.0, 0.0),
    };
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("logo-bubble"));
    let mut p = ctx.layer_painter(layer);
    p.set_opacity(shown);
    let width = p.layout_no_wrap(words.into(), bold(11.0), c.bg).size().x;
    let r = rect(at.x + slide, at.y, width + 20.0, 28.0);
    p.rect_filled(r.shrink2(vec2(4.0, 0.0)), 0.0, c.text);
    p.rect_filled(r.shrink2(vec2(0.0, 4.0)), 0.0, c.text);
    let at = pos2(r.left() + 10.0, r.center().y);
    text(&p, at, Align2::LEFT_CENTER, words, bold(11.0), c.bg, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eyes_sleep_until_something_changes() {
        let mut ms = 0;
        for _ in 0..40 {
            let wait = until_change(ms);
            let before = (glance(ms), blinks(ms));
            assert!(wait > 0);
            assert_eq!(before, (glance(ms + wait - 1), blinks(ms + wait - 1)));
            ms += wait;
            assert_ne!(before, (glance(ms), blinks(ms)));
        }
    }

    #[test]
    fn four_quick_pokes_make_it_cross() {
        let mut logo = LivingLogo::default();
        let faces: Vec<_> = (0..4)
            .map(|i| {
                logo.poke(i * 300);
                logo.mood()
            })
            .collect();
        assert_eq!(faces, [Face::Hi, Face::Hmm, Face::Hmm, Face::Angry]);
        assert!(logo.reacting(900 + 2199).is_some() && logo.reacting(900 + 2200).is_none());
        logo.poke(10_000);
        assert_eq!(logo.mood(), Face::Hi);
    }
}
