//! The scene of the Home card: 93 x 61 cells of 6 pixels, the HomeDesktop
//! board's generator ported as it is. Sky in bands that dither where two colours
//! meet, the sun or the moon, clouds, two ridges, water with the reflection and
//! the ripples. About thirty rectangles move, in steps.

use crate::glass::Time;
use eframe::egui::{Color32, Pos2, Rect, pos2, vec2};

const COLS: i32 = 93;
const ROWS: i32 = 61;
const CELL: f32 = 6.0;
const HORIZON: i32 = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    Still,
    /// Stars on three clocks.
    Twinkle1,
    Twinkle2,
    Twinkle3,
    /// Ripples: 12 px and back.
    Ripple1,
    Ripple2,
    /// Clouds: 36 px in six steps and back.
    Drift,
    /// The reflection.
    Shimmer,
}

impl Motion {
    /// The shift in pixels and the opacity `ms` into the loops.
    pub fn at(self, ms: u64) -> (f32, f32) {
        let tw = |period: u64, delay: u64| {
            if ms < delay || (ms - delay) % period < period / 2 {
                1.0
            } else {
                0.25
            }
        };
        let half = |delay: u64| {
            if ms >= delay && (ms - delay) % 3000 >= 1500 {
                12.0
            } else {
                0.0
            }
        };
        match self {
            Self::Still => (0.0, 1.0),
            Self::Twinkle1 => (0.0, tw(2400, 0)),
            Self::Twinkle2 => (0.0, tw(3200, 800)),
            Self::Twinkle3 => (0.0, tw(4000, 1600)),
            Self::Ripple1 => (half(0), 1.0),
            Self::Ripple2 => (half(1500), 1.0),
            Self::Drift => {
                let k = (ms / 3000) % 12;
                (k.min(12 - k) as f32 * 6.0, 1.0)
            }
            Self::Shimmer => (0.0, if ms % 2000 < 1000 { 0.95 } else { 0.45 }),
        }
    }
}

/// One filled rectangle, in scene cells.
pub struct Cell {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    color: u32,
    motion: Motion,
}

impl Cell {
    /// Where it lies and how it looks `ms` into the loops, the card at `origin`.
    pub fn at(&self, origin: Pos2, ms: u64) -> (Rect, Color32) {
        let (dx, opacity) = self.motion.at(ms);
        let min = origin + vec2(self.x as f32 * CELL + dx, self.y as f32 * CELL);
        // Wide bands overlap by a pixel, so no seam shows between them.
        let seam = if self.w >= 6 { 1.0 } else { 0.0 };
        let size = vec2(self.w as f32 * CELL, self.h as f32 * CELL + seam);
        let [_, r, g, b] = self.color.to_be_bytes();
        let color = Color32::from_rgb(r, g, b).gamma_multiply(opacity);
        (Rect::from_min_size(pos2(min.x, min.y), size), color)
    }
}

struct Sky {
    seed: f64,
    sky: [u32; 3],
    /// Body and shade.
    cloud: [u32; 2],
    far: u32,
    near: u32,
    water: [u32; 2],
    ripple: u32,
    reflection: u32,
    /// Shape, x as a part of the width, y.
    clouds: &'static [(char, f64, i32)],
    /// x as a part of the width, y, radius, colour, halo.
    sun: Option<(f64, i32, i32, u32, u32)>,
    /// x as a part of the width, y, radius, colour, shade.
    moon: Option<(f64, i32, i32, u32, u32)>,
}

fn sky_of(time: Time) -> Sky {
    match time {
        Time::Morning => Sky {
            seed: 0.4,
            sky: [0xA9CBEA, 0xD6DCE4, 0xF2D2BE],
            sun: Some((0.8, HORIZON - 4, 4, 0xFFF1DA, 0xF8E2CC)),
            moon: None,
            clouds: &[('A', 0.66, 6), ('B', 0.12, 31), ('B', 0.42, 26)],
            cloud: [0xFFFFFF, 0xE3E8EE],
            far: 0x8EA4BC,
            near: 0x73889F,
            water: [0xB9D0E6, 0x8FB2D3],
            ripple: 0xE6EFF8,
            reflection: 0xFFF1DA,
        },
        Time::Day => Sky {
            seed: 1.7,
            sky: [0x60A1D9, 0x8FBDE3, 0xC9E1F2],
            sun: Some((0.8, 11, 4, 0xFFF8E8, 0xA3CBEC)),
            moon: None,
            clouds: &[('A', 0.6, 22), ('B', 0.1, 30), ('B', 0.84, 27)],
            cloud: [0xFFFFFF, 0xDCE7F1],
            far: 0x7E93A8,
            near: 0x5E7185,
            water: [0x6FA6D6, 0x4E87B8],
            ripple: 0xC9E1F2,
            reflection: 0xFFF8E8,
        },
        Time::Dusk => Sky {
            seed: 3.1,
            sky: [0x7D82AC, 0xD9939A, 0xF0B791],
            sun: Some((0.82, HORIZON - 6, 4, 0xFBE0B4, 0xF4C49C)),
            moon: None,
            clouds: &[('A', 0.64, 8), ('B', 0.14, 30)],
            cloud: [0xF3C7B5, 0xD9A3A5],
            far: 0x6E6283,
            near: 0x54496A,
            water: [0xB88A9A, 0x7E6F93],
            ripple: 0xF4C9A4,
            reflection: 0xFBE0B4,
        },
        Time::Night => Sky {
            seed: 5.2,
            sky: [0x121A26, 0x1D2737, 0x2C3D53],
            sun: None,
            moon: Some((0.8, 11, 4, 0xE1E1E1, 0xB8B8B8)),
            clouds: &[],
            cloud: [0, 0],
            far: 0x18212E,
            near: 0x10161F,
            water: [0x1D2838, 0x141C28],
            ripple: 0x3E5068,
            reflection: 0x8A8A8A,
        },
    }
}

/// x, y, twinkle clock (0 for none). The night sky repeats them twice, shifted.
const STARS: [(i32, i32, u8); 14] = [
    (4, 3, 1),
    (11, 9, 2),
    (19, 2, 0),
    (25, 7, 3),
    (32, 3, 0),
    (38, 11, 1),
    (55, 3, 2),
    (60, 10, 0),
    (7, 14, 3),
    (22, 13, 0),
    (53, 15, 1),
    (30, 16, 2),
    (41, 2, 0),
    (15, 6, 0),
];

struct Canvas(Vec<Cell>);

impl Canvas {
    fn px(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32, motion: Motion) {
        if w > 0 && h > 0 {
            self.0.push(Cell {
                x,
                y,
                w,
                h,
                color,
                motion,
            });
        }
    }

    /// A row where two colours alternate every cell: the dither between bands.
    fn checker(&mut self, y: i32, a: u32, b: u32) {
        let (first, second) = if y % 2 != 0 { (a, b) } else { (b, a) };
        for x in 0..COLS {
            let color = if x % 2 == 0 { first } else { second };
            self.px(x, y, 1, 1, color, Motion::Still);
        }
    }

    /// The cells of one row, neighbours joined.
    fn runs(&mut self, xs: &[i32], y: i32, color: u32, motion: Motion) {
        for run in xs.chunk_by(|a, b| *b == a + 1) {
            self.px(run[0], y, run.len() as i32, 1, color, motion);
        }
    }

    fn disc(&mut self, cx: i32, cy: i32, r: i32, color: u32, cut: Option<(i32, i32)>) {
        let limit = f64::from(r * r) + f64::from(r) * 0.6;
        for dy in -r..=r {
            let xs: Vec<i32> = (-r..=r)
                .filter(|dx| {
                    let inside = |x: i32, y: i32| f64::from(x * x + y * y) <= limit;
                    inside(*dx, dy) && !cut.is_some_and(|(a, b)| inside(dx - a, dy - b))
                })
                .map(|dx| cx + dx)
                .collect();
            self.runs(&xs, cy + dy, color, Motion::Still);
        }
    }

    fn ridge(&mut self, base: i32, waves: [f64; 6], color: u32) {
        let [a1, f1, p1, a2, f2, p2] = waves;
        let top = |x: i32| {
            let x = f64::from(x);
            (f64::from(base) + a1 * (x * f1 + p1).sin() + a2 * (x * f2 + p2).sin()).round() as i32
        };
        let mut x = 0;
        while x < COLS {
            let t = top(x);
            let end = (x..COLS).find(|&x| top(x) != t).unwrap_or(COLS);
            self.px(x, t, end - x, HORIZON - t, color, Motion::Still);
            x = end;
        }
    }
}

/// The scene of `time`, in drawing order.
pub fn scene(time: Time) -> Vec<Cell> {
    let cfg = sky_of(time);
    let mut c = Canvas(Vec::new());
    let part = |f: f64| (f * f64::from(COLS)).round() as i32;

    // Sky.
    for y in 0..HORIZON {
        let p = f64::from(y) / f64::from(HORIZON - 1) * 2.0;
        let i = (p.floor() as usize).min(1);
        let f = p - i as f64;
        if f < 0.34 {
            c.px(0, y, COLS, 1, cfg.sky[i], Motion::Still);
        } else if f > 0.66 {
            c.px(0, y, COLS, 1, cfg.sky[i + 1], Motion::Still);
        } else {
            c.checker(y, cfg.sky[i], cfg.sky[i + 1]);
        }
    }
    if time == Time::Night {
        let again = |dx: i32, dy: i32| STARS.map(|(x, y, t)| ((x + dx) % COLS, y + dy, t));
        for (x, y, clock) in STARS.into_iter().chain(again(31, 17)).chain(again(60, 4)) {
            if y < HORIZON - 6 {
                let motion = [
                    Motion::Still,
                    Motion::Twinkle1,
                    Motion::Twinkle2,
                    Motion::Twinkle3,
                ][usize::from(clock)];
                let color = if clock > 0 { 0xEDEDED } else { 0x8A8A8A };
                c.px(x, y, 1, 1, color, motion);
            }
        }
    }
    if let Some((f, y, r, color, halo)) = cfg.sun {
        c.disc(part(f), y, r + 2, halo, None);
        c.disc(part(f), y, r, color, None);
    }
    if let Some((f, y, r, color, shade)) = cfg.moon {
        let cx = part(f);
        c.disc(cx, y, r, color, Some((2, -1)));
        for (dx, dy) in [(-2, 1), (-3, -1), (-1, 3)] {
            c.px(cx + dx, y + dy, 1, 1, shade, Motion::Still);
        }
    }
    for &(shape, f, y) in cfg.clouds {
        let rows: &[&str] = if shape == 'A' {
            &[
                "....XXX.....",
                "..XXXXXXX...",
                ".XXXXXXXXXX.",
                "SSSSSSSSSSSS",
            ]
        } else {
            &["..XXX...", ".XXXXXX.", "SSSSSSSS"]
        };
        let ox = part(f);
        for (yy, row) in rows.iter().enumerate() {
            for (mark, color) in [('X', cfg.cloud[0]), ('S', cfg.cloud[1])] {
                let xs: Vec<i32> = row
                    .char_indices()
                    .filter(|&(_, ch)| ch == mark)
                    .map(|(xx, _)| ox + xx as i32)
                    .collect();
                c.runs(&xs, y + yy as i32, color, Motion::Drift);
            }
        }
    }

    // Two ridges of hills, the far one first.
    c.ridge(HORIZON - 5, [1.6, 0.19, cfg.seed, 1.4, 0.07, 1.3], cfg.far);
    c.ridge(
        HORIZON - 2,
        [0.9, 0.23, cfg.seed + 2.0, 0.7, 0.41, 0.5],
        cfg.near,
    );

    // Water, the reflection of the sun or the moon, and the ripples.
    let [shallow, deep] = cfg.water;
    c.px(0, HORIZON, COLS, 3, shallow, Motion::Still);
    c.checker(HORIZON + 3, shallow, deep);
    c.checker(HORIZON + 4, shallow, deep);
    c.px(
        0,
        HORIZON + 5,
        COLS,
        ROWS - HORIZON - 5,
        deep,
        Motion::Still,
    );
    let rx = part(cfg.sun.or(cfg.moon).map_or(0.8, |s| s.0));
    for (k, w) in [6, 4, 5, 3, 4, 2, 3, 1].into_iter().enumerate() {
        let y = HORIZON + 1 + k as i32 * 2;
        c.px(rx - w / 2, y, w, 1, cfg.reflection, Motion::Shimmer);
    }
    let shift = (cfg.seed * 7.0).round() as i32;
    for k in 0..16 {
        let x = (k * 23 + shift) % (COLS - 8) + 2;
        let y = HORIZON + 2 + (k * 7) % 18;
        let motion = if k % 2 == 1 {
            Motion::Ripple1
        } else {
            Motion::Ripple2
        };
        c.px(x, y, 2 + k % 3, 1, cfg.ripple, motion);
    }
    c.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sky_fills_the_card_and_moves_only_a_little() {
        for time in [Time::Morning, Time::Day, Time::Dusk, Time::Night] {
            let cells = scene(time);
            let mut covered = vec![false; (COLS * ROWS) as usize];
            for c in cells.iter().filter(|c| c.motion == Motion::Still) {
                for y in c.y.max(0)..(c.y + c.h).min(ROWS) {
                    for x in c.x.max(0)..(c.x + c.w).min(COLS) {
                        covered[(y * COLS + x) as usize] = true;
                    }
                }
            }
            assert!(covered.iter().all(|&c| c), "{time:?} has a hole");
            let moving = cells.iter().filter(|c| c.motion != Motion::Still).count();
            assert!((20..80).contains(&moving), "{time:?}: {moving}");
        }
    }

    #[test]
    fn loops_step_as_on_the_board() {
        assert_eq!(Motion::Twinkle2.at(799), (0.0, 1.0));
        assert_eq!(Motion::Twinkle2.at(800 + 1600), (0.0, 0.25));
        assert_eq!(Motion::Ripple2.at(1500 + 1500), (12.0, 1.0));
        assert_eq!(Motion::Drift.at(6 * 3000), (36.0, 1.0));
        assert_eq!(Motion::Drift.at(11 * 3000), (6.0, 1.0));
    }
}
