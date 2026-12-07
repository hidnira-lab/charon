//! R2: draws the text runs dumped from the Home board (`scripts/board-text.py`)
//! at the board's positions and reports how far egui's widths are from the
//! browser's. CHARON_R2=<runs.tsv> opens it, CHARON_SHOT=<file> screenshots it.

use crate::fonts;
use eframe::egui::{self, Color32, FontFamily, FontId, pos2, text::LayoutJob, text::TextFormat};

pub fn ui(ui: &mut egui::Ui, runs: &str) {
    let ctx = ui.ctx().clone();
    ctx.set_pixels_per_point(1.0);
    let report = ctx.cumulative_frame_nr() == 2;
    let p = ui.painter();
    p.rect_filled(ctx.content_rect(), 0.0, Color32::from_rgb(0x16, 0x16, 0x16));
    let (mut worst, mut sum, mut n) = (0.0f32, 0.0f32, 0);
    for line in std::fs::read_to_string(runs).unwrap().lines() {
        let v: Vec<&str> = line.splitn(10, '\t').collect();
        let num = |i: usize| v[i].parse::<f32>().unwrap();
        let (x, y, w, h) = (num(0), num(1), num(2), num(3));
        let family = match (v[6], v[5]) {
            ("1", "700") => fonts::mono_bold(),
            ("1", _) => FontFamily::Monospace,
            (_, "600" | "700") => fonts::semibold(),
            (_, "500") => fonts::medium(),
            _ => FontFamily::Proportional,
        };
        let rgb = u32::from_str_radix(v[7], 16).unwrap();
        let color = Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let mut job = LayoutJob::default();
        job.append(
            v[9],
            0.0,
            TextFormat {
                font_id: FontId::new(num(4), family),
                color,
                extra_letter_spacing: num(8),
                ..Default::default()
            },
        );
        let galley = p.layout_job(job);
        let size = galley.size();
        p.galley(pos2(x, y + (h - size.y) / 2.0), galley, color);
        // The browser counts the letter spacing after the last letter, egui does not.
        let diff = size.x + num(8) - w;
        worst = worst.max(diff.abs());
        sum += diff.abs();
        n += 1;
        if report && diff.abs() > 2.0 {
            println!(
                "  {diff:+5.1} px of {w:5.1}  size {} {}  {:?}",
                v[4], v[5], v[9]
            );
        }
    }
    if report {
        println!(
            "{n} runs, width difference: mean {:.2} px, worst {worst:.2} px",
            sum / n as f32
        );
    }
}
