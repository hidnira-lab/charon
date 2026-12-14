//! The crossing beside the setup: a house on the near bank, the server on the
//! far one and Charon's ferry between them. 130 x 95 cells of 2 px, ported from
//! v2 (`setup_scene.dart`).

use crate::pixel;
use crate::setup_view::Mood;
use crate::theme::rgba;
use eframe::egui::{Color32, Painter, Pos2, Rect, vec2};

pub const SIZE: (f32, f32) = (260.0, 190.0);

const SW: i32 = 130;
const SH: i32 = 95;
const WATER: i32 = 70;
const LEFT_BANK: i32 = 24;
const LEFT_TOP: i32 = 66;
const RIGHT_BANK: i32 = 106;
const RIGHT_TOP: i32 = 64;
const HOUSE: (i32, i32) = (6, 57);
const SERVER: (i32, i32) = (114, 48);

struct Palette {
    sky: [u32; 5],
    orb: u32,
    halo: Option<u32>,
    water_top: u32,
    water: u32,
    bank: [u32; 3],
    wall_edge: u32,
    wall: u32,
    roof: u32,
    server_edge: u32,
    server: u32,
    slot: u32,
    window: u32,
    flow: (u32, u32),
    cloud: Option<(u32, u32)>,
}

const DAY: Palette = Palette {
    sky: [0x4F8FC9, 0x60A1D9, 0x74AEDF, 0x8FBDE3, 0xB5D3EC],
    orb: 0xFFF8E8,
    halo: Some(0xCDE3F4),
    water_top: 0x4E87B8,
    water: 0x3F77A8,
    bank: [0x86AD70, 0x64894F, 0x4C6B3E],
    wall_edge: 0x8A8A8A,
    wall: 0xD8D0C2,
    roof: 0xA0704C,
    server_edge: 0x8A8A8A,
    server: 0x5A6068,
    slot: 0x33373C,
    window: 0x33414F,
    flow: (0x8FBDE3, 0x6FA6D6),
    cloud: Some((0xFFFFFF, 0xDCE7F1)),
};

const NIGHT: Palette = Palette {
    sky: [0x0F161F, 0x121A24, 0x16202C, 0x1B2735, 0x1F2D3C],
    orb: 0xE9E2C8,
    halo: None,
    water_top: 0x18304A,
    water: 0x142739,
    bank: [0x3C5244, 0x2C3D33, 0x1E2A23],
    wall_edge: 0x5C5C5C,
    wall: 0x3A3A3A,
    roof: 0x6B5340,
    server_edge: 0x5C5C5C,
    server: 0x2E3238,
    slot: 0x1C1F23,
    window: 0xE3B579,
    flow: (0x2C4A66, 0x244060),
    cloud: None,
};

/// The ferryman without eyes; they go on the three rows from the sixth.
#[rustfmt::skip]
const BODY: [&str; 15] = [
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
];

fn face(mood: Mood) -> [&'static str; 3] {
    match mood {
        Mood::Happy => ["......WWWW......", ".....WWWWWW.....", "....WEWWWEWW...."],
        Mood::Focused => ["......WWWW......", ".....WWWWWW.....", "....WEEWWEEW...."],
        Mood::Neutral => ["......WWWW......", ".....WEWWEW.....", "....WWEWWEWW...."],
        Mood::Worried => ["......WEWE......", ".....WWEWEW.....", "....WWWWWWWW...."],
    }
}

#[rustfmt::skip]
const CLOUDS: [(i32, i32); 3] = [(12, 10), (52, 20), (84, 6)];
/// Seconds a cloud takes to cross.
const CLOUD_SECONDS: [u64; 3] = [46, 62, 38];
const CLOUD_SHAPES: [&[&str]; 2] = [
    &[
        "...wwww.....",
        ".wwwwwwww...",
        "wwwwwwwwwwww",
        ".ssssssssss.",
    ],
    &["..wwww..", ".wwwwwww", "ssssssss"],
];

#[rustfmt::skip]
const STARS: [(i32, i32); 19] = [
    (8, 25), (22, 31), (41, 24), (57, 29), (73, 23), (95, 28), (110, 34), (18, 44), (66, 39),
    (86, 46), (121, 26), (35, 37), (14, 6), (47, 13), (80, 4), (103, 16), (124, 9), (60, 8),
    (30, 14),
];

fn hex(rgb: u32) -> Color32 {
    rgba(rgb, 1.0)
}

/// The still part: sky, sun or moon, water, banks, house and server.
fn grid(p: &Palette) -> Vec<u32> {
    let mut grid = vec![0u32; (SW * SH) as usize];
    let at = |x: i32, y: i32| (y * SW + x) as usize;
    for y in 0..SH {
        let f = y as f32 / WATER as f32;
        let band = [0.22, 0.45, 0.7, 0.88]
            .iter()
            .filter(|edge| f >= **edge)
            .count();
        for x in 0..SW {
            grid[at(x, y)] = p.sky[band];
        }
    }
    let (mx, my, mr) = (103, 28, 22);
    for y in my - 5..=my + 5 {
        for x in mx - 5..=mx + 5 {
            let d = (x - mx) * (x - mx) + (y - my) * (y - my);
            if d <= mr {
                grid[at(x, y)] = p.orb;
            } else if let Some(halo) = p.halo
                && d <= mr + 12
            {
                grid[at(x, y)] = halo;
            }
        }
    }
    for y in WATER..SH {
        for x in 0..SW {
            grid[at(x, y)] = if y < WATER + 5 { p.water_top } else { p.water };
        }
    }
    // `slope` is the side the bank steps down to the water on.
    let mut bank = |x0: i32, x1: i32, top: i32, slope: i32| {
        for y in top..SH {
            for x in x0..x1 {
                grid[at(x, y)] = p.bank[match y - top {
                    0 => 0,
                    1 | 2 => 1,
                    _ => 2,
                }];
            }
        }
        for k in 0..4 {
            let x = if slope > 0 { x1 + k } else { x0 - 1 - k };
            for y in top + k..SH {
                grid[at(x, y)] = if y == top + k { p.bank[0] } else { p.bank[2] };
            }
        }
    };
    bank(0, LEFT_BANK, LEFT_TOP, 1);
    bank(RIGHT_BANK, SW, RIGHT_TOP, -1);
    let (hx, hy) = HOUSE;
    for y in hy..hy + 9 {
        for x in hx..hx + 11 {
            let edge = y == hy || x == hx || x == hx + 10;
            grid[at(x, y)] = if edge { p.wall_edge } else { p.wall };
        }
    }
    for k in 1..=4 {
        for x in hx + k..hx + 11 - k {
            grid[at(x, hy - k)] = p.roof;
        }
    }
    let (vx, vy) = SERVER;
    for y in vy..vy + 16 {
        for x in vx..vx + 10 {
            let edge = x == vx || x == vx + 9 || y == vy;
            grid[at(x, y)] = if edge { p.server_edge } else { p.server };
        }
    }
    for y in [vy + 3, vy + 7, vy + 11] {
        for x in vx + 2..vx + 8 {
            grid[at(x, y)] = p.slot;
        }
    }
    grid
}

/// The ferry's left cell at `progress`.
fn ferry_at(progress: f32) -> i32 {
    let from = (LEFT_BANK + 3) as f32;
    let to = (RIGHT_BANK - 4 - 20) as f32;
    (from + progress * (to - from)).round() as i32
}

pub struct Scene {
    pub day: bool,
    pub mood: Mood,
    /// The ferry's old and new progress, and how much of the way between them.
    pub from: f32,
    pub to: f32,
    pub crossing: f32,
    /// The server's lamps, and whether the middle one blinks.
    pub lights: Color32,
    pub blink: bool,
    pub ms: u64,
}

pub fn paint(painter: &Painter, at: Pos2, s: &Scene) {
    let p = if s.day { &DAY } else { &NIGHT };
    let cell = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(at + vec2(x, y) * 2.0, vec2(w, h) * 2.0)
    };
    let mut parts = Vec::new();
    let still = grid(p);
    for y in 0..SH {
        let row = &still[(y * SW) as usize..((y + 1) * SW) as usize];
        let mut x = 0;
        for run in row.chunk_by(|a, b| a == b) {
            parts.push((cell(x as f32, y as f32, run.len() as f32, 1.0), hex(run[0])));
            x += run.len();
        }
    }
    pixel::blocks(painter, parts);

    let phase = |period: u64, lead: u64| ((s.ms + lead) % period) as f32 / period as f32;
    let clip = painter.with_clip_rect(Rect::from_min_size(at, vec2(SIZE.0, SIZE.1)));
    let mut parts = Vec::new();
    if let Some((white, shade)) = p.cloud {
        for (i, ((x, y), seconds)) in CLOUDS.into_iter().zip(CLOUD_SECONDS).enumerate() {
            let shape = CLOUD_SHAPES[i % 2];
            let span = (SW * 2 + shape[0].len() as i32 * 2) as f32;
            let start = (SW - x) as f32 * 2.0 / span;
            let f = (phase(seconds * 1000, 0) + start) % 1.0;
            let left = (SW as f32 * 2.0 - (f * span / 2.0).floor() * 2.0) / 2.0;
            pixel::sprite(
                &clip,
                at + vec2(left, y as f32) * 2.0,
                shape,
                2.0,
                |c| match c {
                    'w' => Some(hex(white)),
                    's' => Some(hex(shade)),
                    _ => None,
                },
            );
        }
    } else {
        for (i, (x, y)) in STARS.into_iter().enumerate() {
            if y >= WATER - 6 {
                continue;
            }
            let period = 2400 + (i as u64 % 4) * 500;
            let lead = (i as u64 * 530) % 3000;
            let dim = (0.63..0.81).contains(&phase(period, lead));
            let ink = rgba(0xA9BCD0, if dim { 0.18 } else { 1.0 });
            parts.push((cell(x as f32, y as f32, 1.0, 1.0), ink));
        }
    }
    pixel::blocks(&clip, parts);

    // Two kinds of ripple, drifting at their own pace.
    let left = (LEFT_BANK + 4) as f32 * 2.0;
    let width = (RIGHT_BANK - LEFT_BANK - 8) as f32 * 2.0;
    let water = painter.with_clip_rect(Rect::from_min_size(
        at + vec2(left, WATER as f32 * 2.0),
        vec2(width, (SH - WATER) as f32 * 2.0),
    ));
    let mut parts = Vec::new();
    for (k, y) in (WATER + 3..SH - 1).step_by(4).enumerate() {
        let odd = k % 2 == 1;
        let period = if odd { 3900 } else { 2600 };
        let shift = (phase(period, k as u64 * 700) * 13.0).floor() * 2.0;
        let ink = hex(if odd { p.flow.1 } else { p.flow.0 });
        let mut x = left - 26.0 + shift;
        while x < left + width {
            let (dx, w) = if odd { (12.0, 4.0) } else { (0.0, 6.0) };
            let min = at + vec2(x + dx, y as f32 * 2.0);
            parts.push((Rect::from_min_size(min, vec2(w, 2.0)), ink));
            x += 26.0;
        }
    }
    pixel::blocks(&water, parts);

    let mut parts = Vec::new();
    let flicker = match phase(4200, 0) {
        w if s.day || w < 0.39 => 1.0,
        w if w < 0.44 => 0.35,
        w if (0.71..0.74).contains(&w) => 0.55,
        _ => 1.0,
    };
    let (hx, hy) = HOUSE;
    parts.push((
        cell((hx + 3) as f32, (hy + 3) as f32, 2.0, 2.0),
        rgba(p.window, flicker),
    ));
    let (vx, vy) = SERVER;
    for (i, y) in [vy + 3, vy + 7, vy + 11].into_iter().enumerate() {
        let dim = i == 1 && s.blink && phase(1600, 0) >= 0.5;
        let ink = s.lights.gamma_multiply(if dim { 0.3 } else { 1.0 });
        parts.push((cell((vx + 6) as f32, y as f32, 1.0, 1.0), ink));
    }

    // The ferry moves in whole cells.
    let (bx0, bx1) = (ferry_at(s.from), ferry_at(s.to));
    let moved = (s.crossing.min(1.0) * (bx1 - bx0) as f32) as i32;
    let bx = bx0 + moved;
    let ferry_y = WATER - 1;
    for (x0, x1, y, rgb) in [
        (0, 20, 0, 0x7A5638),
        (1, 19, 1, 0x5A3E28),
        (3, 17, 2, 0x4A3220),
    ] {
        let r = cell(
            (bx + x0) as f32,
            (ferry_y + y) as f32,
            (x1 - x0) as f32,
            1.0,
        );
        parts.push((r, hex(rgb)));
    }
    // The pole.
    for k in 0..8 {
        let r = cell((bx + 17 + k / 2) as f32, (ferry_y + k - 4) as f32, 1.0, 1.0);
        parts.push((r, hex(0x9A7A58)));
    }
    pixel::blocks(painter, parts);

    let bob = if phase(1800, 0) >= 0.5 { 2.0 } else { 0.0 };
    let rider = at + vec2((bx + 2) as f32 * 2.0, (WATER - 1) as f32 * 2.0 - 30.0 + bob);
    let face = face(s.mood);
    // The eyes come on top of the body, so they can look aside and blink.
    pixel::sprite(painter, rider, &BODY, 2.0, |c| match c {
        'W' => Some(Color32::WHITE),
        'G' => Some(hex(0xE1E1E1)),
        _ => None,
    });
    let g = phase(6000, 0);
    let glance = if (0.31..0.46).contains(&g) {
        2.0
    } else if (0.63..0.77).contains(&g) {
        -2.0
    } else {
        0.0
    };
    let eyes: Vec<(usize, usize)> = face
        .iter()
        .enumerate()
        .flat_map(|(k, row)| {
            row.chars()
                .enumerate()
                .filter(|(_, c)| *c == 'E')
                .map(move |(x, _)| (x, 5 + k))
        })
        .collect();
    let ink = hex(0x1E1E1E);
    let dot = |x: usize, y: usize, w: usize| {
        let min = rider + vec2(glance + x as f32 * 2.0, y as f32 * 2.0);
        (Rect::from_min_size(min, vec2(w as f32 * 2.0, 2.0)), ink)
    };
    let shut = (0.91..0.95).contains(&phase(3700, 0));
    let parts: Vec<_> = if shut {
        let xs = eyes.iter().map(|e| e.0);
        match (xs.clone().min(), xs.max(), eyes.iter().map(|e| e.1).max()) {
            (Some(x0), Some(x1), Some(y)) => vec![dot(x0, y, x1 - x0 + 1)],
            _ => Vec::new(),
        }
    } else {
        eyes.iter().map(|&(x, y)| dot(x, y, 1)).collect()
    };
    pixel::blocks(painter, parts);
    // A thread of light over the ferryman.
    let top = (WATER - 1) as f32 * 2.0 - 34.0;
    let x = rider.x + 16.0;
    let parts = [(0.0, 8.0), (0.34, 6.0), (0.64, 4.0)].map(|(t, d): (f32, f32)| {
        let min = Pos2::new(x - d / 2.0, at.y + (t * top).round());
        (Rect::from_min_size(min, vec2(d, d)), hex(0xEDEDED))
    });
    pixel::blocks(painter, parts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_still_picture_fills_the_frame_and_the_ferry_stays_between_the_banks() {
        for palette in [&DAY, &NIGHT] {
            let still = grid(palette);
            assert_eq!(still.len(), (SW * SH) as usize);
            assert!(still.iter().all(|c| *c != 0));
        }
        assert!(ferry_at(0.0) > LEFT_BANK);
        assert!(ferry_at(1.0) + 20 < RIGHT_BANK);
    }
}
