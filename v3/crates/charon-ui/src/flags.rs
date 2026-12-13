//! The pixel flags of the Flags board, 12 x 8 each, by ISO 3166 code.
//! Generated from the board.

use crate::pixel;
use eframe::egui::{Color32, Painter, Pos2};

type Flag = (&'static str, &'static [(char, u32)], [&'static str; 8]);

#[rustfmt::skip]
const FLAGS: &[Flag] = &[
    ("SG", &[('r', 0xEF3340), ('w', 0xFFFFFF)], ["rrrrrrrrrrrr", "rwwrwrrrrrrr", "rwrwrwrrrrrr", "rwwrwrrrrrrr", "wwwwwwwwwwww", "wwwwwwwwwwww", "wwwwwwwwwwww", "wwwwwwwwwwww"]),
    ("JP", &[('w', 0xFFFFFF), ('j', 0xBC002D)], ["wwwwwwwwwwww", "wwwwwjjwwwww", "wwwwjjjjwwww", "wwwjjjjjjwww", "wwwjjjjjjwww", "wwwwjjjjwwww", "wwwwwjjwwwww", "wwwwwwwwwwww"]),
    ("CN", &[('r', 0xEE1C25), ('y', 0xFFDE00)], ["rrrrrrrrrrrr", "rryrryrrrrrr", "ryyyrryrrrrr", "ryryrryrrrrr", "rrrrryrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr"]),
    ("ID", &[('r', 0xCE1126), ('w', 0xFFFFFF)], ["rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "wwwwwwwwwwww", "wwwwwwwwwwww", "wwwwwwwwwwww", "wwwwwwwwwwww"]),
    ("HK", &[('r', 0xDE2910), ('w', 0xFFFFFF)], ["rrrrrrrrrrrr", "rrrrrwwrrrrr", "rrrwrwwrrrrr", "rrwwrrrrwwrr", "rrrrrrrrwrrr", "rrrwwrrwwrrr", "rrrrwrrwrrrr", "rrrrrrrrrrrr"]),
    ("KR", &[('w', 0xFFFFFF), ('k', 0x000000), ('r', 0xCD2E3A), ('b', 0x0047A0)], ["wwwwwwwwwwww", "wkwwwwwwwwkw", "wwkwwrrwwkww", "wwwwrrrrwwww", "wwwwbbbbwwww", "wwkwwbbwwkww", "wkwwwwwwwwkw", "wwwwwwwwwwww"]),
    ("TW", &[('r', 0xFE0000), ('b', 0x000095), ('w', 0xFFFFFF)], ["bbbbbbrrrrrr", "bbwwbbrrrrrr", "bbwwbbrrrrrr", "bbbbbbrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr"]),
    ("MY", &[('r', 0xCC0001), ('w', 0xFFFFFF), ('b', 0x010066), ('y', 0xFFCC00)], ["bbbbbbrrrrrr", "byybbbwwwwww", "bybbybrrrrrr", "byybbbwwwwww", "bbbbbbrrrrrr", "wwwwwwwwwwww", "rrrrrrrrrrrr", "wwwwwwwwwwww"]),
    ("IN", &[('o', 0xFF9933), ('w', 0xFFFFFF), ('g', 0x138808), ('n', 0x000080)], ["oooooooooooo", "oooooooooooo", "oooooooooooo", "wwwwwnnwwwww", "wwwwwnnwwwww", "gggggggggggg", "gggggggggggg", "gggggggggggg"]),
    ("US", &[('r', 0xB22234), ('w', 0xFFFFFF), ('b', 0x3C3B6E)], ["bwbwbrrrrrrr", "bbbbbwwwwwww", "bwbwbrrrrrrr", "bbbbbwwwwwww", "rrrrrrrrrrrr", "wwwwwwwwwwww", "rrrrrrrrrrrr", "wwwwwwwwwwww"]),
    ("CA", &[('r', 0xD52B1E), ('w', 0xFFFFFF)], ["rrrwwwwwwrrr", "rrrwwrrwwrrr", "rrrwrrrrwrrr", "rrrwrrrrwrrr", "rrrwwrrwwrrr", "rrrwwwrwwrrr", "rrrwwwwwwrrr", "rrrwwwwwwrrr"]),
    ("DE", &[('k', 0x000000), ('r', 0xDD0000), ('y', 0xFFCE00)], ["kkkkkkkkkkkk", "kkkkkkkkkkkk", "kkkkkkkkkkkk", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "yyyyyyyyyyyy", "yyyyyyyyyyyy", "yyyyyyyyyyyy"]),
    ("NL", &[('r', 0xAE1C28), ('w', 0xFFFFFF), ('b', 0x21468B)], ["rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "wwwwwwwwwwww", "wwwwwwwwwwww", "bbbbbbbbbbbb", "bbbbbbbbbbbb", "bbbbbbbbbbbb"]),
    ("GB", &[('b', 0x012169), ('w', 0xFFFFFF), ('r', 0xC8102E)], ["wbbbwrrwbbbw", "bwwbwrrwbwwb", "wwwwwrrwwwww", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "wwwwwrrwwwww", "bwwbwrrwbwwb", "wbbbwrrwbbbw"]),
    ("FR", &[('b', 0x0055A4), ('w', 0xFFFFFF), ('r', 0xEF4135)], ["bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr", "bbbbwwwwrrrr"]),
    ("FI", &[('w', 0xFFFFFF), ('b', 0x002F6C)], ["wwwbbwwwwwww", "wwwbbwwwwwww", "wwwbbwwwwwww", "bbbbbbbbbbbb", "bbbbbbbbbbbb", "wwwbbwwwwwww", "wwwbbwwwwwww", "wwwbbwwwwwww"]),
    ("RU", &[('w', 0xFFFFFF), ('b', 0x0039A6), ('r', 0xD52B1E)], ["wwwwwwwwwwww", "wwwwwwwwwwww", "wwwwwwwwwwww", "bbbbbbbbbbbb", "bbbbbbbbbbbb", "rrrrrrrrrrrr", "rrrrrrrrrrrr", "rrrrrrrrrrrr"]),
    ("AU", &[('b', 0x012169), ('w', 0xFFFFFF), ('r', 0xE4002B)], ["wbwrbwbbbwbb", "wwwrwwbbwwwb", "rrrrrrbbbwbb", "wbwrbwbbbbbw", "bbbbbbbwbbbb", "bbwbbbbbbwbb", "bwwwbbbbwwwb", "bbwbbbbbbwbb"]),
];

/// Every code with a flag, in the order of the board.
pub fn codes() -> impl Iterator<Item = &'static str> {
    FLAGS.iter().map(|f| f.0)
}

/// Whether the board has a flag for `code`.
pub fn has(code: &str) -> bool {
    FLAGS.iter().any(|f| f.0.eq_ignore_ascii_case(code))
}

/// Draws the flag of `code` with its top left corner at `at`, 12 x 8 pixels
/// times `scale`. False when the board has no flag for it.
pub fn flag(p: &Painter, at: Pos2, scale: f32, code: &str) -> bool {
    let Some((_, palette, rows)) = FLAGS.iter().find(|f| f.0.eq_ignore_ascii_case(code)) else {
        return false;
    };
    pixel::sprite(p, at, rows, scale, |c| {
        let (_, rgb) = palette.iter().find(|(k, _)| *k == c)?;
        let [_, r, g, b] = rgb.to_be_bytes();
        Some(Color32::from_rgb(r, g, b))
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_whole_and_every_cell_has_a_colour() {
        assert_eq!(FLAGS.len(), 18);
        for (code, palette, rows) in FLAGS {
            for row in rows {
                assert_eq!(row.len(), 12, "{code}");
                for c in row.chars() {
                    assert!(palette.iter().any(|(k, _)| *k == c), "{code} {c}");
                }
            }
        }
    }
}
