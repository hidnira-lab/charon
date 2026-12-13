//! Pixel art: sprites from rows of characters, and the 24 x 24 icons of the
//! boards from their SVG path data. Hard edges, no smoothing.

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, vec2};

/// Hard edged rectangles as one mesh: egui smooths its own rectangles, which
/// leaves seams between neighbours when the screen scale is not a whole number.
pub fn blocks(p: &Painter, parts: impl IntoIterator<Item = (Rect, Color32)>) {
    let mut mesh = Mesh::default();
    for (rect, color) in parts {
        mesh.add_colored_rect(rect, color);
    }
    p.add(mesh);
}

/// Rows of equal characters become one rectangle each.
pub fn sprite(
    p: &Painter,
    at: Pos2,
    rows: &[&str],
    scale: f32,
    palette: impl Fn(char) -> Option<Color32>,
) {
    let mut parts = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let cells: Vec<char> = row.chars().collect();
        let mut x = 0;
        while x < cells.len() {
            let mut end = x + 1;
            while end < cells.len() && cells[end] == cells[x] {
                end += 1;
            }
            if let Some(color) = palette(cells[x]) {
                let min = at + vec2(x as f32, y as f32) * scale;
                let size = vec2((end - x) as f32 * scale, scale);
                parts.push((Rect::from_min_size(min, size), color));
            }
            x = end;
        }
    }
    blocks(p, parts);
}

/// The 16 x 16 mark of the title bar and the rail, with its eyes.
const MARK: [&str; 16] = [
    "................",
    ".......WW.......",
    ".......WW.......",
    ".......WW.......",
    "......WWWW......",
    "......WWWW......",
    ".....WEWWEW.....",
    "....WWEWWEWW....",
    "..WWWWWWWWWWWW..",
    ".....WWWWWW.....",
    "......GGGG......",
    "......GGGG......",
    ".......GG.......",
    ".......GG.......",
    ".......GG.......",
    "................",
];

/// Charon's ghost. On a light surface it gets a dark one pixel outline.
pub fn logo(p: &Painter, at: Pos2, scale: f32, light: bool) {
    if light {
        let outline = Color32::from_rgb(0x2A, 0x2A, 0x2A);
        for d in [
            vec2(1.0, 0.0),
            vec2(-1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(0.0, -1.0),
        ] {
            sprite(p, at + d * scale, &MARK, scale, |c| {
                (c != '.').then_some(outline)
            });
        }
    }
    sprite(p, at, &MARK, scale, |c| match c {
        'W' => Some(Color32::WHITE),
        'G' => Some(Color32::from_rgb(0xE1, 0xE1, 0xE1)),
        'E' => Some(Color32::from_rgb(0x1E, 0x1E, 0x1E)),
        _ => None,
    });
}

pub const NAV_HOME: &str = "M4 20h16v2H4zm16-10h2v10h-2zM2 10h2v10H2zm2-2h2v2H4zm2-2h2v2H6zm2-2h2v2H8zm2-2h4v2h-4zm4 2h2v2h-2zm2 2h2v2h-2zm2 2h2v2h-2zM8 14h2v6H8zm2-2h4v2h-4zm4 2h2v6h-2z";
pub const NAV_SERVERS: &str =
    "M6 7h4v2H6zm0 8h4v2H6zM2 5h2v14H2zm18 0h2v14h-2zM4 19h16v2H4zM4 3h16v2H4zm0 8h16v2H4z";
pub const NAV_SPLIT: &str = "M4 14h4v2H4zm0 6h4v2H4zm-2-4h2v4H2zm6 0h2v4H8zm8-14h4v2h-4zm0 6h4v2h-4zm-2-4h2v4h-2zm6 0h2v4h-2zm-8 13h5v2h-5zm5-5h2v5h-2zM5 2h2v10H5z";
pub const NAV_TELEMETRY: &str =
    "M4 2h16v2H4zm0 18h16v2H4zM2 4h2v16H2zm18 0h2v16h-2zm-9 8h2v6h-2zm-4 2h2v4H7zm8-8h2v12h-2z";
pub const NAV_SETTINGS: &str = "M8 14H7v6H5v-6H2v-2h6v2Zm5 6h-2V10h2v10Zm9-2h-3v2h-2v-2h-1v-2h6v2Zm-3-4h-2V4h2v10ZM7 10H5V4h2v6Zm6-4h2v2H9V6h2V4h2v2Z";
pub const EXPAND: &str = "M20 4v16h2V4zM2 11v2h16v-2zm12 2v2h2v-2zm-2 2v2h2v-2zm-2 2v2h2v-2zm4-8v2h2V9zm-2-2v2h2V7zm-2-2v2h2V5z";
pub const COLLAPSE: &str = "M4 4v16H2V4zm18 7v2H6v-2zm-12 2v2H8v-2zm2 2v2h-2v-2zm2 2v2h-2v-2zm-4-8v2H8V9zm2-2v2h-2V7zm2-2v2h-2V5z";

/// The filled cells of an icon on its 24 x 24 grid, as (x, y, length) runs.
/// The paths only move along the axes, so the winding of a cell is the signed
/// count of the vertical edges to its right.
fn cells(path: &str) -> Vec<(u8, u8, u8)> {
    // Vertical edges (x, y0, y1); y1 < y0 means it runs upwards.
    let mut edges: Vec<(i32, i32, i32)> = Vec::new();
    let (mut x, mut y, mut start_x, mut start_y) = (0, 0, 0, 0);
    let mut command = ' ';
    let mut rest = path.trim_start();
    let number = |rest: &mut &str| -> i32 {
        let s = rest.trim_start_matches([' ', ',']);
        let len = s
            .char_indices()
            .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && c == '-')))
            .map_or(s.len(), |(i, _)| i);
        let n = s[..len].parse().expect("a whole number in an icon path");
        *rest = s[len..].trim_start_matches([' ', ',']);
        n
    };
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_alphabetic() {
            command = c;
            rest = &rest[1..];
        }
        let relative = command.is_ascii_lowercase();
        let (from_x, from_y) = (x, y);
        match command.to_ascii_uppercase() {
            'M' => {
                let (nx, ny) = (number(&mut rest), number(&mut rest));
                (x, y) = if relative { (x + nx, y + ny) } else { (nx, ny) };
                (start_x, start_y) = (x, y);
                command = if relative { 'l' } else { 'L' };
                continue;
            }
            'H' => x = number(&mut rest) + if relative { x } else { 0 },
            'V' => y = number(&mut rest) + if relative { y } else { 0 },
            'L' => {
                let (nx, ny) = (number(&mut rest), number(&mut rest));
                (x, y) = if relative { (x + nx, y + ny) } else { (nx, ny) };
            }
            'Z' => (x, y) = (start_x, start_y),
            other => panic!("icon path command {other:?}"),
        }
        assert!(x == from_x || y == from_y, "a slanted edge in an icon path");
        if y != from_y {
            edges.push((x, from_y, y));
        }
    }

    let filled = |cx: i32, cy: i32| {
        let winding: i32 = edges
            .iter()
            .filter(|&&(x, y0, y1)| x > cx && cy >= y0.min(y1) && cy < y0.max(y1))
            .map(|&(_, y0, y1)| (y1 - y0).signum())
            .sum();
        winding != 0
    };
    let mut out = Vec::new();
    for cy in 0..24 {
        let mut cx = 0;
        while cx < 24 {
            let run = (cx..24).take_while(|&x| filled(x, cy)).count() as i32;
            if run > 0 {
                out.push((cx as u8, cy as u8, run as u8));
            }
            cx += run.max(1);
        }
    }
    out
}

/// Draws an icon into `rect` (24 x 24 keeps the pixels crisp).
pub fn icon(p: &Painter, rect: Rect, path: &str, color: Color32) {
    let unit = rect.width() / 24.0;
    let parts = cells(path).into_iter().map(|(x, y, len)| {
        let min = rect.min + vec2(x as f32, y as f32) * unit;
        let size = vec2(len as f32, 1.0) * unit;
        (Rect::from_min_size(min, size), color)
    });
    blocks(p, parts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_paths_become_the_drawn_pixels() {
        // Two posts, three bars, two dots: exactly the rectangles of the path.
        let area = |d| cells(d).iter().map(|c| c.2 as u32).sum::<u32>();
        assert_eq!(area(NAV_SERVERS), 8 + 8 + 28 + 28 + 32 + 32 + 32);
        for d in [
            NAV_HOME,
            NAV_SPLIT,
            NAV_TELEMETRY,
            NAV_SETTINGS,
            EXPAND,
            COLLAPSE,
        ] {
            assert!(area(d) > 40, "{d}");
        }
    }
}
