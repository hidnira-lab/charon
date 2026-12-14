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

pub const PLUS: &str = "M11 4h2v16h-2zM4 11h16v2H4z";
pub const TRASH: &str =
    "M18 22H6V20H18V22ZM9 6H15V4H17V6H22V8H20V20H18V8H6V20H4V8H2V6H7V4H9V6ZM15 4H9V2H15V4Z";
pub const EDIT: &str = "M4 16H6V18H8V20H10V22H2V14H4V16ZM12 20H10V18H12V20ZM14 18H12V16H14V18ZM10 16H8V14H10V16ZM16 16H14V14H16V16ZM6 14H4V12H6V14ZM12 14H10V12H12V14ZM18 14H16V12H18V14ZM8 12H6V10H8V12ZM14 12H12V10H14V12ZM20 12H18V10H20V12ZM10 10H8V8H10V10ZM18 10H16V8H18V10ZM22 10H20V8H22V10ZM12 8H10V6H12V8ZM16 8H14V6H16V8ZM20 8H18V6H20V8ZM14 6H12V4H14V6ZM18 6H16V4H18V6ZM16 4H14V2H16V4Z";
pub const LOCK: &str =
    "M5 8h14v2H5zm0 12h14v2H5zM3 10h2v10H3zm16 0h2v10h-2zM7 4h2v4H7zm2-2h6v2H9zm6 2h2v4h-2z";
pub const LINK: &str =
    "M4 6h7v2H4zm0 10h7v2H4zM2 8h2v8H2zm18-2h-7v2h7zm0 10h-7v2h7zm2-8h-2v8h2zM7 11h10v2H7z";
pub const CLIPBOARD: &str = "M4 6h2v14H4zm2 14h12v2H6zM18 6h2v14h-2zM6 4h2v2H6zm10 0h2v2h-2zm-6-2h4v2h-4zm0 4h4v2h-4zM8 2h2v6H8zm6 0h2v6h-2z";
pub const GLOBE: &str = "M6 2h12v2H6zm0 18h12v2H6zM4 4h2v2H4zm5 0h2v2H9zm0 14h2v2H9zm4 0h2v2h-2zM7 6h2v12H7zm8 0h2v12h-2zm-2-2h2v2h-2zm7 0h-2v2h2zM2 6h2v12H2zm20 0h-2v12h2zM4 18h2v2H4zm16 0h-2v2h2zM3 11h18v2H3z";
pub const HASH: &str = "M9 3h2v5H9zm6 0h2v5h-2zm-7 7h2v4H8zm6 0h2v4h-2zm-7 6h2v5H7zm6 0h2v5h-2zM3 8h18v2H3zm0 6h18v2H3z";
pub const WIFI: &str = "M11 19h2v2h-2zm-4-3h2v2H7zm8 0h2v2h-2zm-6-2h6v2H9zm-5-1h2v2H4zm2-2h2v2H6zm2-2h8v2H8zm-7 1h2v2H1zm20 0h2v2h-2zM3 8h2v2H3zm2-2h2v2H5zm2-2h10v2H7zm12 4h2v2h-2zm-2-2h2v2h-2zm1 7h2v2h-2zm-2-2h2v2h-2z";
pub const LAPTOP: &str = "M3 18h18v-2h2v4H1v-4h2v2Zm2-4h14V6h2v10H3V6h2v8Zm14-8H5V4h14v2Z";
pub const RELOAD: &str = "M12 4h6v2h-2v2h-2V6h-2zM6 6h6v2H8v2H6zM4 10h2v6H4zm14 0h2v6h-2zM6 16h2v2h4v2H6zm10 0h2v2h-2zm-4 2h4v2h-4z";
pub const CHECK: &str = "M10 18H8v-2h2v2Zm-2-2H6v-2h2v2Zm4-2v2h-2v-2h2Zm-6 0H4v-2h2v2Zm8 0h-2v-2h2v2Zm2-2h-2v-2h2v2Zm2-2h-2V8h2v2Zm2-2h-2V6h2v2Z";
pub const CLOSE: &str = "M7 19H5V17H7V19ZM19 19H17V17H19V19ZM9 15V17H7V15H9ZM17 17H15V15H17V17ZM11 15H9V13H11V15ZM15 15H13V13H15V15ZM13 13H11V11H13V13ZM11 11H9V9H11V11ZM15 11H13V9H15V11ZM9 9H7V7H9V9ZM17 9H15V7H17V9ZM7 7H5V5H7V7ZM19 7H17V5H19V7Z";
pub const UPLOAD: &str =
    "M19 21H5v-2h14v2ZM5 19H3v-4h2v4Zm16 0h-2v-4h2v4ZM13 5h2v2h2v2h-4v8h-2V9H7V7h2V5h2V3h2v2Z";
pub const DOWNLOAD: &str = "M21 15v4h-2v-4zm-2 4v2H5v-2zM5 15v4H3v-4zm8-12v14h-2V3zM7 11v2h10v-2zm2 2v2h2v-2zm4 0v2h2v-2zM15 11v2h2v-2z";
pub const QR: &str = "M3 3h8v8H3zm2 2v4h4V5zm8-2h8v8h-8zm2 2v4h4V5zM3 13h8v8H3zm2 2v4h4v-4zm8-2h2v2h-2zm4 0h4v2h-4zm-4 4h2v4h-2zm2 2h2v2h-2zm2-2h4v2h-4zm2 2h2v2h-2zM6 6h2v2H6zm10 0h2v2h-2zM6 16h2v2H6z";
pub const CHEV: &str = "M6 8h2v2H6zm2 2h2v2H8zm2 2h2v2h-2zm2 0h2v2h-2zm2-2h2v2h-2zm2-2h2v2h-2z";

pub const COPY: &str = "M8 6h12v2H8zM4 2h12v2H4zm2 6h2v12H6zM2 4h2v12H2zm6 16h12v2H8zM20 8h2v12h-2zm-4-4h2v2h-2zM4 16h2v2H4z";
pub const ARROW: &str =
    "M4 11v2h16v-2zm12 2v2h2v-2zm-2 2v2h2v-2zm-2 2v2h2v-2zm4-6V9h2v2zM14 15V7h2v8zm-2 2V5h2v12z";
pub const WINQ: &str = "M3 4h18v2H3zm0 2h2v14H3zm16 0h2v14h-2zM3 18h18v2H3zM5 8h14v2H5zm4 3h2v2H9zm2 2h2v2h-2zm2-2h2v2h-2zm-4 4h2v2H9zm4 0h2v2h-2z";
pub const ARROW_DOWN: &str =
    "M11 4h2v12h2v-2h2v-2h2v2h-2v2h-2v2h-2v2h-2v-2H9v-2H7v-2H5v-2h2v2h2v2h2z";
pub const POWER: &str = "M6 20h12v2H6zM6 2h12v2H6zm12 2h2v2h-2zM4 4h2v2H4zm0 14h2v2H4zm14 0h2v2h-2zM2 6h2v12H2zm18 0h2v12h-2zM9 15h6v2H9zM7 9h2v6H7zm8 0h2v6h-2zm-4-2h2v5h-2z";
pub const SERVICE: &str = "M10 2h4v3h-4zM10 19h4v3h-4zM2 10h3v4H2zM19 10h3v4h-3zM5 4h2v2H5zm12 0h2v2h-2zM5 18h2v2H5zm12 0h2v2h-2zM7 6h10v2H7zm0 10h10v2H7zM6 8h2v8H6zm10 0h2v8h-2zm-6 2h4v4h-4z";
pub const HOUSE: &str = "M11 2h2v2h-2zM9 4h2v2H9zm4 0h2v2h-2zM7 6h2v2H7zm8 0h2v2h-2zM5 8h2v2H5zm12 0h2v2h-2zM3 10h18v2H3zm2 2h2v8H5zm12 0h2v8h-2zM7 18h10v2H7zm3-4h4v4h-4z";
pub const DNS: &str = "M3 3h18v2H3zm0 2h2v4H3zm16 0h2v4h-2zM3 9h18v2H3zm4-3h2v2H7zM3 13h18v2H3zm0 2h2v4H3zm16 0h2v4h-2zM3 19h18v2H3zm4-3h2v2H7z";
pub const BLOCK: &str = "M8 2h8v2H8zM5 4h3v2H5zm11 0h3v2h-3zM3 6h2v3H3zm16 0h2v3h-2zM2 9h2v6H2zm18 0h2v6h-2zM3 15h2v3H3zm16 0h2v3h-2zM5 18h3v2H5zm11 0h3v2h-3zM8 20h8v2H8zM7 7h2v2H7zm2 2h2v2H9zm2 2h2v2h-2zm2 2h2v2h-2zm2 2h2v2h-2z";
pub const ADAPTER: &str =
    "M4 4h16v2H4zm0 14h16v2H4zM2 6h2v12H2zm18 0h2v12h-2zM7 9h4v2H7zm0 4h10v2H7zm6-4h4v2h-4z";
pub const SHIELD: &str = "M4 2h16v2H4zM2 4h2v10H2zm18 0h2v10h-2zM4 14h2v2H4zm2 2h2v2H6zm4 4h4v2h-4zm10-6h-2v2h2zm-2 2h-2v2h2zm-2 2h-2v2h2zm-6 0H8v2h2z";
pub const MONITOR: &str = "M2 4h20v13H2zM4 6v9h16V6zM8 19h8v2H8z";
pub const MOON: &str = "M18 22H8v-2h10v2ZM8 20H6v-2h2v2Zm12 0h-2v-2h2v2ZM6 18H4v-2h2v2Zm16 0h-2v-4h-2v-2h2v-2h2v8ZM4 16H2V6h2v10Zm14 0h-6v-2h6v2Zm-6-2h-2v-2h2v2Zm-2-2H8V6h2v6ZM6 6H4V4h2v2Zm8-2h-2v2h-2V4H6V2h8v2Z";
pub const SUN: &str = "M13 22h-2v-3h2v3Zm-6-3H5v-2h2v2Zm12 0h-2v-2h2v2Zm-4-2H9v-2h6v2Zm-6-2H7V9h2v6Zm8 0h-2V9h2v6ZM5 13H2v-2h3v2Zm17 0h-3v-2h3v2Zm-7-4H9V7h6v2ZM7 7H5V5h2v2Zm12 0h-2V5h2v2Zm-6-2h-2V2h2v3Z";
pub const PHONE: &str = "M6 2h12v2H6zM4 4h2v16H4zm14 0h2v16h-2zM6 20h12v2H6zm4-3h4v2h-4z";
pub const EXT: &str = "M11 5H5v2h6V5ZM5 7H3v12h2V7Zm12 12H5v2h12v-2Zm2-6h-2v6h2v-6Zm-8 0H9v2h2v-2Zm2-2h-2v2h2v-2Zm2-2h-2v2h2V9Zm2-2h-2v2h2V7Zm2-2h-2v2h2V5Zm2-2h-2v8h2V3ZM21 3h-8v2h8V3Z";
pub const FILE: &str = "M5 2h10v2H5zm10 2h2v2h-2zm2 2h2v16H5V4h2v16h10zm-4-4h2v6h4v2h-6z";
pub const CHEV_RIGHT: &str = "M16 13v-2h-2v2h2Zm-2-2V9h-2v2h2Zm0 4v-2h-2v2h2Zm-2-6V7h-2v2h2Zm0 8v-2h-2v2h2ZM10 7V5H8v2h2Zm0 12v-2H8v2h2Z";
pub const BOOK: &str = "M2 3h9v2H2zM0 19h11v2H0zM13 3h9v2h-9zm0 16h11v2H13zM11 5h2v18h-2zM0 5h2v14H0zm22 0h2v14h-2zm-7 2h5v2h-5zm0 4h5v2h-5zm0 4h2v2h-2z";
pub const WRENCH: &str = "M14 2h6v2h-6zm6 2h2v6h-2zm-4 2h2v2h-2zm-2-2h2v2h-2zm4 6h-6v-2h6zm-8 0h2v2h-2zm-2 2h2v2H8zm-2 2h2v2H6zm-2 2h2v2H4zm-2 2h2v2H2zm2 2h2v2H4z";
pub const EYE: &str = "M8 6h8v2H8zM4 8h4v2H4zm12 0h4v2h-4zM2 10h2v4H2zm18 0h2v4h-2zM4 14h4v2H4zm12 0h4v2h-4zM8 16h8v2H8zm2-6h4v4h-4z";

/// The 16 x 16 ghost with a face of the boards' FACES, rows 5 to 7.
fn ghost16(face: [&'static str; 3]) -> [&'static str; 16] {
    let mut rows = [
        "................",
        ".......WW.......",
        ".......WW.......",
        ".......WW.......",
        "......WWWW......",
        "",
        "",
        "",
        "..WWWWWWWWWWWW..",
        ".....WWWWWW.....",
        "......GGGG......",
        "......GGGG......",
        ".......GG.......",
        ".......GG.......",
        ".......GG.......",
        "................",
    ];
    rows[5..8].copy_from_slice(&face);
    rows
}

/// Two lines for eyes, as the Telemetry board draws a sleeper.
pub const ASLEEP: [&str; 3] = ["......WWWW......", ".....WWWWWW.....", "....WEEWWEEW...."];
pub const WORRIED: [&str; 3] = ["......WEWE......", ".....WWEWEW.....", "....WWWWWWWW...."];

/// The small ghost with `face`, `scale` pixels a cell, outlined on Light.
pub fn ghost(p: &Painter, at: Pos2, scale: f32, face: [&'static str; 3], light: bool) {
    let rows = ghost16(face);
    if light {
        let outline = Color32::from_rgb(0x2A, 0x2A, 0x2A);
        for d in [
            vec2(1.0, 0.0),
            vec2(-1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(0.0, -1.0),
        ] {
            sprite(p, at + d * scale, &rows, scale, |c| {
                (c != '.').then_some(outline)
            });
        }
    }
    sprite(p, at, &rows, scale, |c| match c {
        'W' => Some(Color32::WHITE),
        'G' => Some(Color32::from_rgb(0xE1, 0xE1, 0xE1)),
        'E' => Some(Color32::from_rgb(0x1E, 0x1E, 0x1E)),
        _ => None,
    });
}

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
            PLUS,
            TRASH,
            EDIT,
            LOCK,
            LINK,
            CLIPBOARD,
            GLOBE,
            HASH,
            WIFI,
            LAPTOP,
            RELOAD,
            CHECK,
            CLOSE,
            UPLOAD,
            DOWNLOAD,
            QR,
            CHEV,
        ] {
            assert!(area(d) >= 24, "{d}");
        }
    }
}
