//! The dial of the Home card (168 px): a dark plate with little stars, a ring
//! of 24 squares and Charon's ghost. Its face, ring and halo follow the state.

use crate::paint::glow;
use crate::pixel;
use crate::theme::{Colors, rgba};
use crate::ui_state::UiState;
use eframe::egui::{Color32, Painter, Pos2, Rect, vec2};

#[derive(Clone, Copy)]
pub(crate) enum Eyes {
    Sleep,
    Half,
    Focused,
    Happy,
    Worried,
    Open,
}

#[derive(Clone, Copy)]
enum Ring {
    Idle,
    Chase,
    Ok,
    Crit,
}

fn look(state: UiState) -> (Eyes, Ring, Option<(u32, f32)>) {
    use UiState::*;
    const BLUE: u32 = 0x60A1D9;
    match state {
        Connected | CheckingNetwork => (Eyes::Happy, Ring::Ok, Some((BLUE, 0.45))),
        OnBackup => (Eyes::Happy, Ring::Ok, Some((BLUE, 0.40))),
        Verifying | WakingUp | Reconnecting | Switching => {
            (Eyes::Focused, Ring::Chase, Some((0xE3B579, 0.30)))
        }
        Blocked | ReconnectingHeld => (Eyes::Worried, Ring::Crit, Some((0xDC7C7D, 0.28))),
        TunnelLost | CouldNotReach => (Eyes::Worried, Ring::Idle, None),
        Disconnected | NoServer | Disconnecting => (Eyes::Open, Ring::Idle, None),
    }
}

/// The 32 x 32 ghost of the Pixel board, without eyes.
const BODY: [&str; 32] = [
    "................................",
    "................................",
    "................................",
    "...............WW...............",
    "...............WW...............",
    "...............WW...............",
    "...............WW...............",
    "...............WW...............",
    "...............WW...............",
    "..............WWWW..............",
    "..............WWWW..............",
    ".............WWWWWW.............",
    ".............WWWWWW.............",
    "............WWWWWWWW............",
    "...........WWWWWWWWWW...........",
    "..........WWWWWWWWWWWW..........",
    ".........WWWWWWWWWWWWWW.........",
    ".......WWWWWWWWWWWWWWWWWW.......",
    ".....WWWWWWWWWWWWWWWWWWWWWW.....",
    "........WWWWWWWWWWWWWWWW........",
    "..........GWGWGWGWGWGW..........",
    "............GGGGGGGG............",
    ".............GGGGGG.............",
    ".............GGGGGG.............",
    "..............GGGG..............",
    "..............GGGG..............",
    "..............GGGG..............",
    "...............GG...............",
    "...............GG...............",
    "...............GG...............",
    "................................",
    "................................",
];

fn eye_cells(eyes: Eyes) -> &'static [(usize, usize)] {
    match eyes {
        Eyes::Sleep => &[(12, 17), (13, 17), (14, 17), (17, 17), (18, 17), (19, 17)],
        #[rustfmt::skip]
        Eyes::Half => &[
            (13, 16), (14, 16), (13, 17), (14, 17), (17, 16), (18, 16), (17, 17), (18, 17),
        ],
        Eyes::Focused => &[(12, 16), (13, 16), (14, 16), (17, 16), (18, 16), (19, 16)],
        Eyes::Happy => &[(13, 16), (12, 17), (14, 17), (18, 16), (17, 17), (19, 17)],
        #[rustfmt::skip]
        Eyes::Worried => &[
            (12, 15), (13, 14), (14, 14), (19, 15), (18, 14), (17, 14), (13, 17), (14, 17),
            (13, 18), (14, 18), (17, 17), (18, 17), (17, 18), (18, 18),
        ],
        #[rustfmt::skip]
        Eyes::Open => &[
            (13, 15), (14, 15), (13, 16), (14, 16), (13, 17), (14, 17),
            (17, 15), (18, 15), (17, 16), (18, 16), (17, 17), (18, 17),
        ],
    }
}

/// The ghost with its eyes `glance` cells to the side; a blink leaves the
/// bottom row of each eye.
fn ghost_rows(eyes: Eyes, glance: i32, blink: bool) -> Vec<String> {
    let mut grid: Vec<Vec<char>> = BODY.iter().map(|r| r.chars().collect()).collect();
    let mut mark = |x: usize, y: usize| {
        if let Some(cell) = grid[y].get_mut((x as i32 + glance) as usize) {
            *cell = 'E';
        }
    };
    let cells = eye_cells(eyes);
    if !blink {
        for &(x, y) in cells {
            mark(x, y);
        }
    } else {
        for left in [true, false] {
            let side = || cells.iter().filter(move |p| (p.0 < 16) == left);
            let (Some(y), Some(x0), Some(x1)) = (
                side().map(|p| p.1).max(),
                side().map(|p| p.0).min(),
                side().map(|p| p.0).max(),
            ) else {
                continue;
            };
            for x in x0..=x1 {
                mark(x, y);
            }
        }
    }
    grid.into_iter().map(|r| r.into_iter().collect()).collect()
}

/// The 32 x 32 ghost on its own, `scale` pixels a cell, outlined on Light.
pub(crate) fn big_ghost(p: &Painter, at: Pos2, scale: f32, eyes: Eyes, blink: bool, light: bool) {
    let rows = ghost_rows(eyes, 0, blink);
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    if light {
        let edge = Color32::from_rgb(0x2A, 0x2A, 0x2A);
        for d in [
            vec2(1.0, 0.0),
            vec2(-1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(0.0, -1.0),
        ] {
            pixel::sprite(p, at + d * scale, &rows, scale, |c| {
                (c != '.').then_some(edge)
            });
        }
    }
    pixel::sprite(p, at, &rows, scale, |c| match c {
        'W' => Some(Color32::WHITE),
        'G' => Some(Color32::from_rgb(0xE1, 0xE1, 0xE1)),
        'E' => Some(Color32::from_rgb(0x1E, 0x1E, 0x1E)),
        _ => None,
    });
}

/// x, y from the centre of the plate, twinkle clock.
#[rustfmt::skip]
const STARS: [(i32, i32, u8); 14] = [
    (-12, -6, 1), (-9, -11, 2), (-4, -13, 3), (5, -12, 1), (10, -9, 2), (13, -3, 3), (12, 6, 1),
    (8, 11, 2), (2, 13, 3), (-6, 12, 1), (-11, 8, 2), (-14, 2, 3), (-7, -8, 1), (8, -6, 3),
];

/// The top left corners of the ring's 8 px squares, snapped to even pixels.
fn ring_squares() -> impl Iterator<Item = (f32, f32)> {
    (0..24).map(|i| {
        let a = -std::f64::consts::FRAC_PI_2 + f64::from(i) * std::f64::consts::TAU / 24.0;
        let snap = |v: f64| ((v / 2.0).round() * 2.0) as f32;
        (
            snap(84.0 + 72.0 * a.cos() - 4.0),
            snap(84.0 + 72.0 * a.sin() - 4.0),
        )
    })
}

/// Draws the dial with its top left corner at `at`, `ms` into the loops.
pub fn paint(p: &Painter, at: Pos2, c: &Colors, state: UiState, ms: u64) {
    let (eyes, ring, halo) = look(state);
    let cell = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at + vec2(x, y), vec2(w, h));
    let center = at + vec2(84.0, 84.0);
    if let Some((rgb, alpha)) = halo {
        // CSS "circle" reaches the far corner, and fades out at 68 percent.
        glow(p, center, 151.0, 151.0, rgba(rgb, 1.0), alpha);
    }

    // The plate: rows of 4 px cells, radius 16 cells on a 42 cell grid.
    let plate = rgba(0x11161D, 1.0);
    let rows = (-16i32..=16).map(|dy| {
        let half = (f64::from(256 - dy * dy) + 9.6).sqrt().floor() as i32;
        let (x, y) = ((21 - half) as f32 * 4.0, (21 + dy) as f32 * 4.0);
        (cell(x, y, (2 * half + 1) as f32 * 4.0, 4.0), plate)
    });
    pixel::blocks(p, rows);

    // The stars twinkle while the tunnel works, are dull when idle and dim red
    // while traffic is held.
    use UiState::*;
    let live = matches!(state, Connected | Verifying | OnBackup | Switching);
    let held = state == Blocked;
    let mut shown = 0;
    for (k, &(x, y, clock)) in STARS.iter().enumerate() {
        if !live && k % 2 == 1 {
            continue;
        }
        let ink = if held {
            0x4A3A3A
        } else if !live {
            0x4F5A66
        } else if shown % 4 == 1 {
            0x60A1D9
        } else {
            0xC9D6E3
        };
        let (period, delay) = [(2400, 0), (3200, 800), (4000, 1600)][usize::from(clock) - 1];
        let dim = !held && ms >= delay && (ms - delay) % period >= period / 2;
        let color = rgba(ink, if dim { 0.25 } else { 1.0 });
        let square = cell((21 + x) as f32 * 4.0, (21 + y) as f32 * 4.0, 4.0, 4.0);
        pixel::blocks(p, [(square, color)]);
        shown += 1;
    }

    let seconds = (ms % 1200) as f64 / 1000.0;
    let squares = ring_squares().enumerate().map(|(i, (x, y))| {
        let color: Color32 = match ring {
            Ring::Idle => c.control_border.gamma_multiply(0.6),
            Ring::Chase => {
                // Each square starts the 1.2 s fade a little before the next.
                let phase = ((seconds + (24 - i) as f64 / 24.0 * 1.2) % 1.2) / 1.2;
                let a = if phase < 0.35 {
                    1.0 - 0.82 * phase / 0.35
                } else {
                    0.18
                };
                c.transition.text.gamma_multiply(a as f32)
            }
            Ring::Ok => c.accent_text,
            Ring::Crit => c
                .critical
                .dot
                .gamma_multiply(if i % 2 == 1 { 0.25 } else { 1.0 }),
        };
        (cell(x, y, 8.0, 8.0), color)
    });
    pixel::blocks(p, squares);

    // Glance (6.4 s) and blink (3.9 s), as the logo does.
    let turn = (ms % 6400) as f64 / 6400.0;
    let glance = if (0.27..0.41).contains(&turn) {
        1
    } else if (0.59..0.73).contains(&turn) {
        -1
    } else {
        0
    };
    let blink = (0.89..0.93).contains(&((ms % 3900) as f64 / 3900.0));
    let rows = ghost_rows(eyes, glance, blink);
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let ghost = at + vec2(36.0, 36.0);
    if c.light {
        let outline = rgba(0x2A2A2A, 1.0);
        for d in [
            vec2(3.0, 0.0),
            vec2(-3.0, 0.0),
            vec2(0.0, 3.0),
            vec2(0.0, -3.0),
        ] {
            pixel::sprite(p, ghost + d, &rows, 3.0, |ch| {
                (ch != '.').then_some(outline)
            });
        }
    } else {
        glow(p, center, 80.0, 80.0, Color32::WHITE, 0.10);
    }
    pixel::sprite(p, ghost, &rows, 3.0, |ch| match ch {
        'W' => Some(Color32::WHITE),
        'G' => Some(rgba(0xE1E1E1, 1.0)),
        'E' => Some(rgba(0x1E1E1E, 1.0)),
        _ => None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ghost_keeps_its_shape_through_glances_and_blinks() {
        for eyes in [Eyes::Focused, Eyes::Happy, Eyes::Worried, Eyes::Open] {
            for (glance, blink) in [(0, false), (1, false), (-1, true)] {
                let rows = ghost_rows(eyes, glance, blink);
                assert!(rows.iter().all(|r| r.len() == 32));
                assert!(rows.iter().any(|r| r.contains('E')));
            }
        }
        assert_eq!(ring_squares().count(), 24);
    }
}
