//! R4: a screen shaped like the desktop Home board (title bar, nav, scene,
//! connection panel, three cards, breathing ambient) to measure what egui
//! costs. The scene is a stand-in of the same size and motion, not the art.
//!
//! Rules under test: one animation clock for everything (8 fps, the board's
//! pixel-art pace), nothing moves while the window is unfocused or minimized,
//! and the scene is one CPU-drawn texture instead of thousands of rects.

use crate::glass;
use eframe::egui::{
    self, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    TextureHandle, TextureOptions, pos2, vec2,
};

const FPS: f64 = 8.0;
const CELL: usize = 6;
const SCENE: [usize; 2] = [558, 364];
const SCENE_AT: Pos2 = pos2(96.0, 56.0);
const CARD: [usize; 4] = [12, 12, 250, 80];

pub struct Home {
    amb: glass::Ambient,
    scene_img: ColorImage,
    scene: TextureHandle,
    card: TextureHandle,
    tick: Option<u64>,
    reduce: bool,
}

pub fn fonts(ctx: &egui::Context, han: bool) {
    let mut f = FontDefinitions::empty();
    let font = |b: &'static [u8]| std::sync::Arc::new(FontData::from_static(b));
    f.font_data.insert(
        "inter".into(),
        font(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
    );
    f.font_data.insert(
        "inter-sb".into(),
        font(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
    );
    f.font_data.insert(
        "mono".into(),
        font(include_bytes!("../assets/fonts/SpaceMono-Regular.ttf")),
    );
    f.families
        .insert(FontFamily::Proportional, vec!["inter".into()]);
    f.families
        .insert(FontFamily::Monospace, vec!["mono".into(), "inter".into()]);
    f.families
        .insert(FontFamily::Name("semibold".into()), vec!["inter-sb".into()]);
    if han && let Ok(b) = std::fs::read("C:/Windows/Fonts/msyh.ttc") {
        f.font_data
            .insert("han".into(), std::sync::Arc::new(FontData::from_owned(b)));
        for fam in f.families.values_mut() {
            fam.push("han".into());
        }
    }
    ctx.set_fonts(f);
}

impl Home {
    pub fn new(ctx: &egui::Context, reduce: bool) -> Self {
        let scene_img = ColorImage::filled(SCENE, Color32::BLACK);
        let blank = ColorImage::filled([CARD[2] / 5, CARD[3] / 5], Color32::BLACK);
        Self {
            amb: glass::Ambient::new(ctx, glass::Time::Night),
            scene: ctx.load_texture("scene", scene_img.clone(), TextureOptions::NEAREST),
            card: ctx.load_texture("card", blank, TextureOptions::LINEAR),
            scene_img,
            tick: None,
            reduce,
        }
    }

    /// Redraws the stand-in scene for animation tick `t` into `scene_img`.
    fn draw_scene(&mut self, t: u64) {
        let [w, h] = SCENE;
        let px = self.scene_img.pixels_mut();
        let mut rect = |cx: usize, cy: usize, cw: usize, ch: usize, c: Color32| {
            for y in (cy * CELL)..((cy + ch) * CELL).min(h) {
                for x in (cx * CELL)..((cx + cw) * CELL).min(w) {
                    px[y * w + x] = c;
                }
            }
        };
        let (cols, rows) = (w / CELL + 1, h / CELL + 1);
        let sky = [0x121A26, 0x1D2737, 0x2C3D53]
            .map(|c| Color32::from_hex(&format!("#{c:06X}")).unwrap());
        for r in 0..rows {
            rect(0, r, cols, 1, sky[(r * 3 / 40).min(2)]);
        }
        let hash = |a: u64| a.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        for s in 0..40u64 {
            if (hash(s * 7 + t / 3) & 3) != 0 {
                rect(
                    (hash(s) % cols as u64) as usize,
                    (hash(s + 99) % 26) as usize,
                    1,
                    1,
                    Color32::from_gray(225),
                );
            }
        }
        rect(70, 6, 4, 4, Color32::from_gray(225)); // moon
        for (i, y) in [(0u64, 8usize), (1, 14), (2, 20)] {
            let x = ((t / (2 + i) + i * 31) % (cols as u64 + 12)) as usize;
            rect(x.saturating_sub(12), y, 12, 2, Color32::from_gray(70));
            rect(x.saturating_sub(10), y - 1, 8, 1, Color32::from_gray(80));
        }
        rect(0, 34, cols, 4, Color32::from_hex("#18212E").unwrap());
        rect(0, 38, cols, 4, Color32::from_hex("#10161F").unwrap());
        for r in 42..rows {
            rect(
                0,
                r,
                cols,
                1,
                Color32::from_hex(if r % 2 == 0 { "#1D2838" } else { "#141C28" }).unwrap(),
            );
            let off = ((t + r as u64 * 3) % 9) as usize;
            for x in (off..cols).step_by(9) {
                rect(x, r, 2, 1, Color32::from_hex("#3E5068").unwrap());
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (focused, minimized) = ctx.input(|i| {
            (
                i.viewport().focused.unwrap_or(true),
                i.viewport().minimized.unwrap_or(false),
            )
        });
        let animate = !self.reduce && focused && !minimized;
        let now = ctx.input(|i| i.time);
        let tick = (now * FPS) as u64;
        if self.tick.is_none() || (animate && self.tick != Some(tick)) {
            self.draw_scene(tick);
            self.scene
                .set(self.scene_img.clone(), TextureOptions::NEAREST);
            self.card.set(
                glass::card_backdrop(&self.scene_img, CARD, 10.0, 5),
                TextureOptions::LINEAR,
            );
            self.tick = Some(tick);
        }
        if animate {
            // Wake exactly on the next tick of the shared clock.
            let next = (tick + 1) as f64 / FPS - now;
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(next.max(0.001)));
        }

        let p = ui.painter().clone();
        let screen = ctx.content_rect();
        let to_screen = egui::emath::RectTransform::from_to(
            Rect::from_min_size(Pos2::ZERO, glass::CANVAS),
            Rect::from_min_size(screen.min, glass::CANVAS),
        );
        let r = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(pos2(x, y), vec2(w, h));
        let conn = r(668.0, 56.0, 332.0, 364.0);
        let cards = [
            r(96.0, 434.0, 292.0, 314.0),
            r(402.0, 434.0, 292.0, 314.0),
            r(708.0, 434.0, 292.0, 314.0),
        ];
        let breath = glass::breath((!self.reduce).then(|| self.tick.unwrap_or(0) as f64 / FPS));
        let mut panels = vec![conn];
        panels.extend(cards);
        glass::paint(&p, &self.amb, to_screen, &panels, !self.reduce, breath);

        // Title bar and nav.
        p.rect_filled(
            r(0.0, 0.0, 1024.0, 36.0),
            0.0,
            Color32::from_rgba_unmultiplied(14, 14, 14, 128),
        );
        p.text(
            pos2(36.0, 18.0),
            egui::Align2::LEFT_CENTER,
            "Charon",
            FontId::new(16.0, FontFamily::Name("semibold".into())),
            Color32::from_gray(237),
        );
        for i in 0..6 {
            p.rect_filled(
                r(16.0, 56.0 + i as f32 * 52.0, 40.0, 40.0),
                6.0,
                Color32::from_gray(if i == 0 { 48 } else { 30 }),
            );
        }

        // Scene and its card.
        let scene_rect = Rect::from_min_size(SCENE_AT, vec2(SCENE[0] as f32, SCENE[1] as f32));
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        p.image(self.scene.id(), scene_rect, uv, Color32::WHITE);
        let card = r(SCENE_AT.x + 12.0, SCENE_AT.y + 12.0, 250.0, 80.0);
        if !self.reduce {
            p.image(self.card.id(), card, uv, Color32::WHITE);
        }
        p.rect_filled(card, 0.0, Color32::from_rgba_unmultiplied(18, 18, 18, 184));
        let mono = FontId::monospace(10.0);
        p.text(
            card.min + vec2(14.0, 14.0),
            egui::Align2::LEFT_TOP,
            "> GOOD NIGHT",
            mono.clone(),
            Color32::from_gray(138),
        );
        p.text(
            card.min + vec2(14.0, 34.0),
            egui::Align2::LEFT_TOP,
            "Home to SRV-01",
            FontId::proportional(15.0),
            Color32::from_gray(237),
        );

        // Connection panel.
        let t = |pos: Pos2, s: &str, size: f32, c: u8| {
            p.text(
                pos,
                egui::Align2::LEFT_TOP,
                s,
                FontId::proportional(size),
                Color32::from_gray(c),
            );
        };
        t(conn.min + vec2(20.0, 20.0), "Connected", 22.0, 237);
        t(
            conn.min + vec2(20.0, 54.0),
            "SRV-01 · Example region",
            13.0,
            163,
        );
        for (i, (k, v)) in [
            ("Down", "1.2 MB/s"),
            ("Up", "84 KB/s"),
            ("Latency", "212 ms"),
            ("Session", "01:24:07"),
        ]
        .iter()
        .enumerate()
        {
            let y = 110.0 + i as f32 * 44.0;
            p.text(
                conn.min + vec2(20.0, y),
                egui::Align2::LEFT_TOP,
                *k,
                mono.clone(),
                Color32::from_gray(138),
            );
            t(conn.min + vec2(20.0, y + 14.0), v, 17.0, 237);
        }
        let mut reduce = self.reduce;
        ui.put(
            r(688.0, 360.0, 292.0, 40.0),
            egui::Button::new("Disconnect"),
        );
        ui.put(
            r(688.0, 330.0, 292.0, 24.0),
            egui::Checkbox::new(&mut reduce, "Reduce effects"),
        );
        if reduce != self.reduce {
            self.reduce = reduce;
            self.tick = None;
        }

        // Cards.
        for (i, c) in cards.iter().enumerate() {
            let title = ["This month", "Active node", "Safety"][i];
            t(c.min + vec2(18.0, 16.0), title, 13.0, 163);
            t(
                c.min + vec2(18.0, 40.0),
                ["412 GB of 2 TB", "Server 02", "Kill switch on"][i],
                20.0,
                237,
            );
            for l in 0..6 {
                p.text(
                    c.min + vec2(18.0, 90.0 + l as f32 * 30.0),
                    egui::Align2::LEFT_TOP,
                    format!("> line {l}: 192.0.2.{l}"),
                    mono.clone(),
                    Color32::from_gray(138),
                );
            }
        }
    }
}
