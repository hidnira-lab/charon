//! The shapes the pages share: glass cards with their glows, wrapped text,
//! stepped corners and pill buttons.

use crate::shell::{notch, text};
use crate::theme::{Colors, rgba};
use crate::{fonts, pixel};
use eframe::egui::{
    Align2, Color32, FontId, Galley, Mesh, Painter, Pos2, Rect, Stroke, StrokeKind, pos2,
    text::LayoutJob, text::TextFormat, vec2,
};
use std::sync::Arc;

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, fonts::mono_bold())
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, fonts::semibold())
}

pub fn sans(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Text that wraps at `width` into at most `rows` lines of `height`, ending in
/// an ellipsis when there is more.
#[allow(clippy::too_many_arguments)]
pub fn wrapped(
    p: &Painter,
    s: &str,
    font: FontId,
    color: Color32,
    width: f32,
    rows: usize,
    height: f32,
    tracking: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    let format = TextFormat {
        font_id: font,
        color,
        extra_letter_spacing: tracking,
        line_height: Some(height),
        ..Default::default()
    };
    job.append(s, 0.0, format);
    p.layout_job(job)
}

/// One ellipsized line, centred on `y`. Returns how wide it came out.
pub fn line(p: &Painter, x: f32, y: f32, s: &str, font: FontId, color: Color32, width: f32) -> f32 {
    let height = font.size * 1.4;
    let galley = wrapped(p, s, font, color, width, 1, height, 0.0);
    let size = galley.size();
    p.galley(pos2(x, y - size.y / 2.0), galley, color);
    size.x
}

/// A board label: mono bold 10 with its letter spacing, centred on `y`.
pub fn label(p: &Painter, x: f32, y: f32, s: &str, color: Color32) -> Rect {
    text(
        p,
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        bold(10.0),
        color,
        0.8,
    )
}

/// `radial-gradient(ellipse rx ry, color, transparent 70%)` around `at`.
pub fn glow(p: &Painter, at: Pos2, rx: f32, ry: f32, color: Color32, alpha: f32) {
    const STEPS: u32 = 40;
    if alpha <= 0.0 {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.colored_vertex(at, color.gamma_multiply(alpha));
    for i in 0..STEPS {
        let angle = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        let edge = at + vec2(rx * 0.7 * angle.cos(), ry * 0.7 * angle.sin());
        mesh.colored_vertex(edge, Color32::TRANSPARENT);
    }
    for i in 0..STEPS {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % STEPS);
    }
    p.add(mesh);
}

/// A light inside a card: where it sits as a part of the card, how far it
/// reaches, and how strong it is.
pub struct Glow {
    pub at: (f32, f32),
    pub reach: (f32, f32),
    pub color: Color32,
    pub alpha: f32,
}

pub fn glass_fill(c: &Colors) -> Color32 {
    if c.light {
        rgba(0xFFFFFF, 0.69)
    } else {
        rgba(0x1E1E1E, 0.55)
    }
}

/// The gradients of a card as one mesh that keeps to its shape. `inset` says
/// how far the sides are pulled in at a distance from the top or bottom edge.
fn glows(p: &Painter, r: Rect, inset: impl Fn(f32) -> f32, list: &[Glow]) {
    const COLUMNS: u32 = 32;
    // Close rows over the corners, on both sides of each step of a notch.
    const CORNER: [f32; 11] = [0.0, 2.0, 4.0, 6.0, 7.99, 8.0, 10.0, 12.0, 14.0, 15.99, 16.0];
    let middle = ((r.height() - 32.0) / 12.0).ceil().max(1.0);
    let rows: Vec<f32> = CORNER
        .into_iter()
        .chain((1..middle as u32).map(|i| 16.0 + (r.height() - 32.0) * i as f32 / middle))
        .chain(CORNER.into_iter().rev().map(|d| r.height() - d))
        .collect();
    for g in list.iter().filter(|g| g.alpha > 0.0) {
        let center = r.min + vec2(g.at.0 * r.width(), g.at.1 * r.height());
        let mut mesh = Mesh::default();
        for &y in &rows {
            let side = inset(y.min(r.height() - y));
            for i in 0..=COLUMNS {
                let x = side + (r.width() - 2.0 * side) * i as f32 / COLUMNS as f32;
                let at = r.min + vec2(x, y);
                let d = (at - center) / vec2(g.reach.0, g.reach.1);
                let fade = (1.0 - d.length() / 0.7).max(0.0);
                mesh.colored_vertex(at, g.color.gamma_multiply(g.alpha * fade));
            }
        }
        let stride = COLUMNS + 1;
        for row in 0..rows.len() as u32 - 1 {
            for i in 0..COLUMNS {
                let a = row * stride + i;
                mesh.add_triangle(a, a + 1, a + stride);
                mesh.add_triangle(a + 1, a + stride + 1, a + stride);
            }
        }
        p.add(mesh);
    }
}

/// A rounded glass card with its hairline edge.
pub fn card(p: &Painter, r: Rect, c: &Colors, edge: Color32, list: &[Glow]) {
    p.rect_filled(r, 16.0, glass_fill(c));
    let round = |d: f32| 16.0 - (256.0 - (16.0 - d.min(16.0)).powi(2)).sqrt();
    glows(p, r, round, list);
    let top = if c.light {
        rgba(0x000000, 0.05)
    } else {
        rgba(0xFFFFFF, 0.05)
    };
    p.hline(
        r.left() + 12.0..=r.right() - 12.0,
        r.top() + 1.5,
        Stroke::new(1.0, top),
    );
    p.rect_stroke(r, 16.0, Stroke::new(1.0, edge), StrokeKind::Inside);
}

/// A glass card with stepped corners, `a` deep, and no edge.
pub fn notched_card(p: &Painter, r: Rect, a: f32, c: &Colors, list: &[Glow]) {
    notch(p, r, a, glass_fill(c));
    let step = |d: f32| {
        if d < a / 2.0 {
            a
        } else if d < a {
            a / 2.0
        } else {
            0.0
        }
    };
    glows(p, r, step, list);
}

/// The dotted surface of the dial strip and the empty slots: 2 px dots, 8 apart.
pub fn dots(p: &Painter, r: Rect, color: Color32) {
    let count = |len: f32| (len / 8.0) as usize;
    let parts = (0..count(r.height())).flat_map(|y| {
        (0..count(r.width())).map(move |x| {
            let at = r.min + vec2(x as f32 * 8.0 + 3.0, y as f32 * 8.0 + 3.0);
            (Rect::from_min_size(at, vec2(2.0, 2.0)), color)
        })
    });
    pixel::blocks(p, parts);
}

/// The width of a pill around `label`: the text and `pad` on both sides.
pub fn pill_width(p: &Painter, label: &str, font: FontId, pad: f32) -> f32 {
    let galley = p.layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    (galley.size().x + 2.0 * pad).round()
}

/// A stadium button's surface and label: filled when it is the main one.
pub fn pill(p: &Painter, r: Rect, c: &Colors, label: &str, font: FontId, primary: bool, hot: bool) {
    let radius = r.height() / 2.0;
    let ink = if primary {
        p.rect_filled(r, radius, c.text);
        c.bg
    } else {
        if hot {
            p.rect_filled(r, radius, c.surface2);
        }
        let edge = Stroke::new(1.0, c.control_border);
        p.rect_stroke(r, radius, edge, StrokeKind::Inside);
        c.text
    };
    text(p, r.center(), Align2::CENTER_CENTER, label, font, ink, 0.0);
}
