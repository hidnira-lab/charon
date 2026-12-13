//! Glass panels over the ambient background, as the board draws them:
//! `background: rgba(30,30,30,.55); backdrop-filter: blur(20px) saturate(140%)`.
//!
//! Only the ambient (smooth radial gradients over #121212) sits behind glass.
//! Blur and saturate are linear and #121212 is grey, so the glass backdrop is
//! computed once on the CPU as its own texture and drawn under each panel with
//! the same breathing transform as the ambient. The GPU only draws quads.

use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

/// Design canvas size (desktop board).
pub const CANVAS: Vec2 = Vec2::new(1024.0, 768.0);
const BASE: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
/// Texture pixels per CSS px. The ambient is smooth, so a quarter is enough.
const SCALE: f32 = 0.25;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Time {
    Morning,
    Day,
    Dusk,
    Night,
}

impl Time {
    /// The board's clock: morning from 5, day from 10, dusk from 15, night from 18.
    pub fn of_hour(hour: i8) -> Self {
        match hour {
            5..10 => Self::Morning,
            10..15 => Self::Day,
            15..18 => Self::Dusk,
            _ => Self::Night,
        }
    }
}

/// The edge of every glass card: the deep water at night, the sky otherwise.
pub fn edge(time: Time) -> Color32 {
    let (rgb, alpha) = match time {
        Time::Night => (0x3E5068u32, 102),
        Time::Morning => (0xA9CBEA, 51),
        Time::Day => (0x60A1D9, 51),
        Time::Dusk => (0x7D82AC, 51),
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// One `radial-gradient(ellipse rx ry at cx cy, color a, transparent 72%)`.
struct Layer {
    rx: f32,
    ry: f32,
    cx: f32,
    cy: f32,
    rgb: [f32; 3],
    a: f32,
}

fn hex(h: u32) -> [f32; 3] {
    [
        (h >> 16 & 255) as f32 / 255.0,
        (h >> 8 & 255) as f32 / 255.0,
        (h & 255) as f32 / 255.0,
    ]
}

/// The board's ambient for a time of day (HomeDesktop: AMB, G, ambient), with
/// the weaker strengths of the Light board. First layer is on top.
fn layers(time: Time, light: bool) -> (Vec<Layer>, Color32) {
    // (colour, alpha) for a, b, c, d: the sky, sun, far water and near water.
    let day = |sky: u32, sky_a, sun, water, far| {
        let edge =
            Color32::from_rgba_unmultiplied((sky >> 16) as u8, (sky >> 8) as u8, sky as u8, 51);
        ((sky, sky_a), (sun, 0.26), (water, 0.38), (far, 0.16), edge)
    };
    let (a, b, c, d, edge) = match time {
        Time::Night => (
            (0x2C3D53, 0.85),
            (0xE1E1E1, 0.10),
            (0x3E5068, 0.42),
            (0x2C3D53, 0.50),
            Color32::from_rgba_unmultiplied(0x3E, 0x50, 0x68, 102),
        ),
        Time::Morning => day(0xA9CBEA, 0.40, 0xF8E2CC, 0x8FB2D3, 0xB9D0E6),
        Time::Day => day(0x60A1D9, 0.46, 0xA3CBEC, 0x4E87B8, 0x6FA6D6),
        Time::Dusk => day(0x7D82AC, 0.40, 0xF4C49C, 0x7E6F93, 0xB88A9A),
    };
    let [main, top, side] = if light {
        [0.16, 0.12, 0.12]
    } else {
        [0.3, 0.22, 0.24]
    };
    let l = |rx, ry, cx, cy, (h, al): (u32, f32), k: f32| Layer {
        rx,
        ry,
        cx,
        cy,
        rgb: hex(h),
        a: al * k,
    };
    (
        vec![
            l(880.0, 640.0, 372.0, 226.0, a, main),
            l(520.0, 380.0, 542.0, 116.0, b, main),
            l(820.0, 460.0, 352.0, 516.0, c, main),
            l(820.0, 560.0, 852.0, 676.0, d, main),
            l(820.0, 200.0, 320.0, 0.0, a, top),
            l(150.0, 640.0, 0.0, 320.0, c, side),
        ],
        edge,
    )
}

/// Premultiplied RGBA, row major.
type Px = Vec<[f32; 4]>;

fn render(layers: &[Layer], w: usize, h: usize) -> Px {
    let mut out = vec![[0.0; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = ((x as f32 + 0.5) / SCALE, (y as f32 + 0.5) / SCALE);
            let mut dst = [0.0f32; 4];
            for l in layers.iter().rev() {
                let d = (((px - l.cx) / l.rx).powi(2) + ((py - l.cy) / l.ry).powi(2)).sqrt();
                let al = l.a * (1.0 - d / 0.72).max(0.0);
                for (d, c) in dst.iter_mut().zip(l.rgb) {
                    *d = c * al + *d * (1.0 - al);
                }
                dst[3] = al + dst[3] * (1.0 - al);
            }
            out[y * w + x] = dst;
        }
    }
    out
}

/// Separable gaussian, edges clamped.
fn blur(src: &Px, w: usize, h: usize, sigma: f32) -> Px {
    let r = (sigma * 3.0).ceil() as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let pass = |src: &Px, horizontal: bool| {
        let mut out = vec![[0.0; 4]; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0.0; 4];
                for (j, kv) in k.iter().enumerate() {
                    let o = j as isize - r;
                    let (sx, sy) = if horizontal {
                        ((x as isize + o).clamp(0, w as isize - 1) as usize, y)
                    } else {
                        (x, (y as isize + o).clamp(0, h as isize - 1) as usize)
                    };
                    let p = src[sy * w + sx];
                    for i in 0..4 {
                        acc[i] += p[i] * kv;
                    }
                }
                out[y * w + x] = acc.map(|v| v / sum);
            }
        }
        out
    };
    pass(&pass(src, true), false)
}

/// CSS `saturate(s)` matrix (Filter Effects spec), applied to premultiplied colour.
fn saturate(px: &mut Px, s: f32) {
    for p in px {
        let [r, g, b, a] = *p;
        let m = |cr: f32, cg: f32, cb: f32| (cr * r + cg * g + cb * b).clamp(0.0, a);
        *p = [
            m(0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s),
            m(0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s),
            m(0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s),
            a,
        ];
    }
}

fn image(px: &Px, w: usize, h: usize) -> ColorImage {
    let q = |v: f32| (v * 255.0).round() as u8;
    let pixels = px
        .iter()
        .map(|p| Color32::from_rgba_premultiplied(q(p[0]), q(p[1]), q(p[2]), q(p[3])))
        .collect();
    ColorImage::new([w, h], pixels)
}

pub struct Ambient {
    pub time: Time,
    pub light: bool,
    amb: TextureHandle,
    glass: TextureHandle,
    edge: Color32,
    pub build_ms: f32,
}

impl Ambient {
    pub fn new(ctx: &egui::Context, time: Time, light: bool) -> Self {
        let t0 = std::time::Instant::now();
        let (w, h) = ((CANVAS.x * SCALE) as usize, (CANVAS.y * SCALE) as usize);
        let (ls, edge) = layers(time, light);
        let amb = render(&ls, w, h);
        let mut glass = blur(&amb, w, h, 20.0 * SCALE);
        saturate(&mut glass, 1.4);
        let opts = TextureOptions::LINEAR;
        Self {
            time,
            light,
            amb: ctx.load_texture("ambient", image(&amb, w, h), opts),
            glass: ctx.load_texture("glass", image(&glass, w, h), opts),
            edge,
            build_ms: t0.elapsed().as_secs_f32() * 1000.0,
        }
    }
}

/// Breathing (`@keyframes amb`): opacity .82 to 1, scale 1 to 1.04 about (35%, 30%),
/// 11 s ease-in-out, alternate. `t` in seconds; None = static (reduced motion).
pub fn breath(t: Option<f64>) -> (f32, f32) {
    let Some(t) = t else { return (1.0, 1.0) };
    let ph = (t / 11.0) % 2.0;
    let x = if ph < 1.0 { ph } else { 2.0 - ph } as f32;
    let e = x * x * (3.0 - 2.0 * x); // close to CSS ease-in-out
    (0.82 + 0.18 * e, 1.0 + 0.04 * e)
}

/// Paints the canvas: base, ambient, and glass panels (rects in canvas px).
/// `to_screen` maps canvas px to screen points.
pub fn paint(
    p: &egui::Painter,
    amb: &Ambient,
    to_screen: egui::emath::RectTransform,
    panels: &[Rect],
    blur_on: bool,
    (opacity, scale): (f32, f32),
) {
    let canvas = Rect::from_min_size(Pos2::ZERO, CANVAS);
    let origin = Pos2::new(CANVAS.x * 0.35, CANVAS.y * 0.30);
    // uv of a canvas rect under the breathing transform (texture scaled about origin).
    let uv = |r: Rect| {
        let f = |q: Pos2| {
            let s = origin + (q - origin) / scale;
            Pos2::new(s.x / CANVAS.x, s.y / CANVAS.y)
        };
        Rect::from_min_max(f(r.min), f(r.max))
    };
    let o = (opacity * 255.0).round() as u8;
    let tint = Color32::from_rgba_premultiplied(o, o, o, o);

    // Light: the page is #F5F5F5, a panel is white .69 with a dark hairline inside.
    let (base, panel, hairline) = if amb.light {
        (
            Color32::from_gray(0xF5),
            Color32::from_white_alpha(176),
            Color32::from_black_alpha(10),
        )
    } else {
        (
            BASE,
            Color32::from_rgba_unmultiplied(30, 30, 30, 140),
            Color32::from_rgba_unmultiplied(255, 255, 255, 10),
        )
    };
    p.rect_filled(to_screen.transform_rect(canvas), 0.0, base);
    p.image(
        amb.amb.id(),
        to_screen.transform_rect(canvas),
        uv(canvas),
        tint,
    );
    for &r in panels {
        let sr = to_screen.transform_rect(r);
        if blur_on {
            p.rect_filled(sr, 0.0, base);
            p.image(amb.glass.id(), sr, uv(r), tint);
        }
        p.rect_filled(sr, 0.0, panel);
        let px = to_screen.scale().x;
        let hl = Rect::from_min_size(
            sr.min + Vec2::splat(px),
            Vec2::new(sr.width() - 2.0 * px, px),
        );
        p.rect_filled(hl, 0.0, hairline);
        p.rect_stroke(sr, 0.0, (px, amb.edge), egui::StrokeKind::Inside);
    }
}

/// The panels of the R3 reference page (canvas px).
pub const PANELS: [[f32; 4]; 4] = [
    [24.0, 60.0, 332.0, 364.0],
    [372.0, 60.0, 300.0, 200.0],
    [690.0, 400.0, 310.0, 340.0],
    [24.0, 440.0, 640.0, 300.0],
];

/// Backdrop for a small card over detailed content (the Home scene card:
/// `rgba(18,18,18,.72)` + `blur(10px)`): blurs the part of `src` under `r`
/// (x, y, w, h in image px), clamped at the card edge like Chrome. Works at
/// 1/`down` resolution (the blur hides the loss); draw it with LINEAR.
pub fn card_backdrop(
    src: &ColorImage,
    [x, y, w, h]: [usize; 4],
    sigma: f32,
    down: usize,
) -> ColorImage {
    let sw = src.resolution()[0];
    let (cw, ch) = (w / down, h / down);
    let mut crop = Vec::with_capacity(cw * ch);
    for cy in 0..ch {
        for cx in 0..cw {
            // Box downsample: average the down x down source pixels.
            let mut acc = [0.0f32; 4];
            for yy in 0..down {
                for xx in 0..down {
                    let c = src.pixels()[(y + cy * down + yy) * sw + x + cx * down + xx].to_array();
                    for i in 0..4 {
                        acc[i] += c[i] as f32;
                    }
                }
            }
            crop.push(acc.map(|v| v / (255.0 * (down * down) as f32)));
        }
    }
    image(&blur(&crop, cw, ch, sigma / down as f32), cw, ch)
}
