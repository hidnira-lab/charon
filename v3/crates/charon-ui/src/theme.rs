//! The colours of boards 01 Color and 01b Light Mode.

use eframe::egui::Color32;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// A colour with its alpha, as CSS `rgba` writes it.
pub fn rgba(rgb: u32, alpha: f32) -> Color32 {
    let c = hex(rgb);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0).round() as u8)
}

/// The text, soft fill and dot of one state colour family.
#[derive(Clone, Copy)]
pub struct Tone {
    pub text: Color32,
    pub soft: Color32,
    pub dot: Color32,
}

const fn tone(text: u32, soft: u32, dot: u32) -> Tone {
    Tone {
        text: hex(text),
        soft: hex(soft),
        dot: hex(dot),
    }
}

pub struct Colors {
    pub light: bool,
    pub bg: Color32,
    pub surface: Color32,
    pub surface2: Color32,
    /// The body of a dialog, and the veil behind it.
    pub raised: Color32,
    pub scrim: Color32,
    pub divider: Color32,
    pub control_border: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub accent_text: Color32,
    pub connected: Tone,
    pub transition: Tone,
    pub critical: Tone,
    pub idle: Tone,
}

pub const DARK: Colors = Colors {
    light: false,
    bg: hex(0x121212),
    surface: hex(0x1E1E1E),
    surface2: hex(0x262626),
    raised: hex(0x1A1A1A),
    scrim: Color32::from_rgba_premultiplied(6, 6, 6, 0xBD),
    divider: hex(0x333333),
    control_border: hex(0x737373),
    text: hex(0xEDEDED),
    text2: hex(0xA3A3A3),
    text3: hex(0x8A8A8A),
    accent: hex(0x60A1D9),
    on_accent: hex(0x121212),
    accent_text: hex(0x60A1D9),
    connected: tone(0x60A1D9, 0x29333C, 0x60A1D9),
    transition: tone(0xE3B579, 0x3E362D, 0xE3B579),
    critical: tone(0xE58B8C, 0x3C2D2D, 0xDC7C7D),
    idle: tone(0xA3A3A3, 0x303030, 0x8A8A8A),
};

pub const LIGHT: Colors = Colors {
    light: true,
    bg: hex(0xF5F5F5),
    surface: hex(0xFFFFFF),
    surface2: hex(0xEBEBEB),
    raised: hex(0xFAFAFA),
    scrim: Color32::from_rgba_premultiplied(6, 6, 6, 0x47),
    divider: hex(0xE1E1E1),
    control_border: hex(0xA3A3A3),
    text: hex(0x1A1A1A),
    text2: hex(0x5C5C5C),
    text3: hex(0x6B6B6B),
    accent: hex(0x60A1D9),
    on_accent: hex(0x121212),
    accent_text: hex(0x2B6894),
    connected: tone(0x2B6894, 0xE6F0F9, 0x60A1D9),
    transition: tone(0x905B2F, 0xFBF1E3, 0xE3B579),
    critical: tone(0xA03F41, 0xFAEBEB, 0xC24548),
    idle: tone(0x5C5C5C, 0xEFEFEF, 0x8A8A8A),
};
