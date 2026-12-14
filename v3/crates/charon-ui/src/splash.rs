//! The first moments of the window (board: Splash*): the living logo, then what
//! is still being waited for, then the shape of the page about to appear.

use crate::dial::{self, Eyes};
use crate::paint::{self, bold, mono, sans, semibold, wrapped};
use crate::pixel;
use crate::shell::{area, rect, text};
use crate::theme::{Colors, rgba};
use crate::tr::Lang;
use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, pos2, vec2,
};

/// Seconds: the logo's intro, then when the wait is worth explaining and when
/// it counts as failed.
const INTRO: f64 = 1.9;
const SLOW: f64 = 5.0;
const FAILED: f64 = 15.0;
/// After the page is known: the skeleton shows, then the splash fades.
const FADE_AFTER: f64 = 0.38;
const GONE_AFTER: f64 = 0.62;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Intro,
    Starting,
    Slow,
    Failed,
    Done,
}

/// `waited` counts from the last "Retry".
pub fn step(elapsed: f64, waited: f64, settled: bool, intro: f64) -> Step {
    if elapsed < intro {
        Step::Intro
    } else if settled {
        Step::Done
    } else if waited >= FAILED {
        Step::Failed
    } else if waited < SLOW {
        Step::Starting
    } else {
        Step::Slow
    }
}

pub struct Frame<'a> {
    pub c: &'a Colors,
    pub lang: Lang,
    /// The service has answered, or the first try to reach it has failed.
    pub settled: bool,
    pub answered: bool,
    /// Saved servers, once the config is here.
    pub servers: Option<usize>,
    pub first_run: bool,
    /// Local hour, for the light.
    pub hour: i8,
    pub reduce: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Retry,
    OpenFolder,
    Quit,
}

#[derive(Default)]
pub struct Splash {
    start: Option<f64>,
    retry_at: f64,
    skipped: bool,
    done_at: Option<f64>,
}

impl Splash {
    /// How solid the splash still is. None once it is over.
    pub fn alpha(&self, now: f64, reduce: bool) -> Option<f32> {
        let Some(done) = self.done_at else {
            return Some(1.0);
        };
        if reduce {
            return None;
        }
        let since = now - done;
        (since < GONE_AFTER).then(|| (1.0 - (since - FADE_AFTER) / 0.2).clamp(0.0, 1.0) as f32)
    }

    /// True while the page behind it should already be drawn.
    pub fn fading(&self, now: f64) -> bool {
        self.done_at.is_some_and(|d| now - d >= FADE_AFTER)
    }

    pub fn show(&mut self, ui: &mut Ui, f: &Frame) -> Option<Act> {
        let now = ui.input(|i| i.time);
        let start = *self.start.get_or_insert(now);
        let elapsed = now - start;
        let c = f.c;
        let l = f.lang;
        let intro = if f.reduce { 0.3 } else { INTRO };
        let mut at = step(elapsed, elapsed - self.retry_at, f.settled, intro);
        if self.skipped && f.settled {
            at = Step::Done;
        }
        if at == Step::Done {
            self.done_at.get_or_insert(now);
        }
        // Still frames show the logo arrived.
        let ms = if f.reduce {
            INTRO * 1000.0
        } else {
            elapsed * 1000.0
        } as u64;

        let p = ui.painter().clone();
        p.rect_filled(rect(0.0, 0.0, 1024.0, 768.0), 8.0, c.bg);
        let light = lights(f.hour);
        for ((w, h, x, y), (rgb, alpha)) in LIGHTS.into_iter().zip(light.glows) {
            let color = rgba(rgb, 1.0);
            paint::glow(&p, pos2(x, y), w / 2.0, h / 2.0, color, alpha * 0.3);
        }

        let mut act = None;
        if let Some(done) = self.done_at {
            // The shape of what comes next.
            let t = if f.reduce {
                1.0
            } else {
                ((now - done) / 0.24).clamp(0.0, 1.0) as f32
            };
            let mut q = p.clone();
            q.multiply_opacity(t);
            skeleton(&q, c, &light, f.first_run);
        } else {
            if at == Step::Failed {
                let origin = pos2(463.0, 156.0);
                dial::big_ghost(&p, origin, 3.0, Eyes::Open, blink(ms), c.light);
            } else {
                logo(&p, c, ms);
            }
            let (y, skip) = (if at == Step::Failed { 272.0 } else { 468.0 }, f.settled);
            // Under the buttons, so that a click beside them skips the intro.
            if skip {
                let all = rect(0.0, 36.0, 1024.0, 732.0);
                if area(ui, all, "skip", l.spl_skip()).clicked() {
                    self.skipped = true;
                }
            }
            match at {
                Step::Starting => {
                    let dots = if f.reduce { 3 } else { (ms % 1200) / 400 + 1 };
                    let words = format!("> {}{}", l.spl_starting(), ".".repeat(dots as usize));
                    let at = pos2(512.0, y + 8.0);
                    text(
                        &p,
                        at,
                        Align2::CENTER_CENTER,
                        &words,
                        mono(12.0),
                        c.text3,
                        0.0,
                    );
                }
                Step::Slow => {
                    if slow(ui, f, &light, y, ms) {
                        act = Some(Act::Quit);
                    }
                }
                Step::Failed => {
                    act = failed(ui, f, y);
                    if act == Some(Act::Retry) {
                        self.retry_at = elapsed;
                    }
                }
                Step::Intro | Step::Done => {}
            }
        }
        ui.ctx().request_repaint();
        act
    }
}

struct Light {
    glows: [(u32, f32); 4],
    edge: Color32,
    scene: [u32; 2],
}

/// Width, height and centre of the four glows.
const LIGHTS: [(f32, f32, f32, f32); 4] = [
    (880.0, 640.0, 372.0, 226.0),
    (520.0, 380.0, 542.0, 116.0),
    (820.0, 460.0, 352.0, 516.0),
    (820.0, 560.0, 852.0, 676.0),
];

fn lights(hour: i8) -> Light {
    let make = |glows: [(u32, f32); 4], edge: u32, alpha: f32, scene: [u32; 2]| Light {
        glows,
        edge: rgba(edge, alpha),
        scene,
    };
    match hour {
        5..10 => make(
            [
                (0xA9CBEA, 0.40),
                (0xF8E2CC, 0.26),
                (0x8FB2D3, 0.38),
                (0xB9D0E6, 0.16),
            ],
            0xA9CBEA,
            0.20,
            [0xA9CBEA, 0xB9D0E6],
        ),
        10..15 => make(
            [
                (0x60A1D9, 0.46),
                (0xA3CBEC, 0.26),
                (0x4E87B8, 0.38),
                (0x6FA6D6, 0.16),
            ],
            0x60A1D9,
            0.20,
            [0x60A1D9, 0x4E87B8],
        ),
        15..18 => make(
            [
                (0x7D82AC, 0.40),
                (0xF4C49C, 0.26),
                (0x7E6F93, 0.38),
                (0xB88A9A, 0.16),
            ],
            0x7D82AC,
            0.20,
            [0x7D82AC, 0x7E6F93],
        ),
        _ => make(
            [
                (0x2C3D53, 0.85),
                (0xE1E1E1, 0.10),
                (0x3E5068, 0.42),
                (0x2C3D53, 0.50),
            ],
            0x3E5068,
            0.40,
            [0x1D2737, 0x141C28],
        ),
    }
}

/// The 22 x 27 ghost of the living logo, eyes included.
const GHOST: [&str; 27] = [
    "..........WW..........",
    "..........WW..........",
    "..........WW..........",
    "..........WW..........",
    "..........WW..........",
    "..........WW..........",
    ".........WWWW.........",
    ".........WWWW.........",
    "........WWWWWW........",
    "........WWWWWW........",
    ".......WWWWWWWW.......",
    "......WWWWWWWWWW......",
    ".....WWWEEWWEEWWW.....",
    "....WWWWEEWWEEWWWW....",
    "..WWWWWWEEWWEEWWWWWW..",
    "WWWWWWWWWWWWWWWWWWWWWW",
    "...WWWWWWWWWWWWWWWW...",
    ".....GWGWGWGWGWGW.....",
    ".......GGGGGGGG.......",
    "........GGGGGG........",
    "........GGGGGG........",
    ".........GGGG.........",
    ".........GGGG.........",
    ".........GGGG.........",
    "..........GG..........",
    "..........GG..........",
    "..........GG..........",
];

/// The ghost grows in the middle and then makes room for the name.
fn ghost_at(ms: u64) -> (f32, f32, f32) {
    let t = (ms as f64 / 1000.0).clamp(0.0, 1.0);
    if t < 0.28 {
        let k = (t / 0.28) as f32;
        (k, 1.0, 0.6 + 0.4 * k)
    } else if t < 0.42 {
        (1.0, 1.0, 1.0)
    } else {
        let k = cubic(0.65, 0.0, 0.35, 1.0, (t - 0.42) / 0.58);
        (1.0, 1.0 - k as f32, 1.0)
    }
}

fn blink(ms: u64) -> bool {
    let t = (ms.saturating_sub(400) % 2600) as f64 / 2600.0;
    ms >= 400 && (0.88..0.95).contains(&t)
}

fn glance(ms: u64) -> f32 {
    if ms < 900 {
        return 0.0;
    }
    let t = ((ms - 900) % 3200) as f64 / 3200.0;
    if (0.27..0.41).contains(&t) {
        1.0
    } else if (0.59..0.73).contains(&t) {
        -1.0
    } else {
        0.0
    }
}

/// CSS `cubic-bezier`, solved for x by halving.
fn cubic(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let at = |a: f64, b: f64, t: f64| {
        3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

fn logo(p: &Painter, c: &Colors, ms: u64) {
    let (alpha, slide, scale) = ghost_at(ms);
    let px = 4.0 * scale;
    // Grows about its middle: 22 x 27 pixels of 4 px at (341, 312).
    let middle = pos2(385.0 + 126.0 * slide, 366.0);
    let origin = middle - vec2(11.0 * px, 13.5 * px);
    let mut q = p.clone();
    q.multiply_opacity(alpha);
    let ink = |ch: char| match ch {
        'W' => Some(Color32::WHITE),
        'G' => Some(Color32::from_rgb(0xE1, 0xE1, 0xE1)),
        _ => None,
    };
    let body: Vec<String> = GHOST.iter().map(|r| r.replace('E', "W")).collect();
    let body: Vec<&str> = body.iter().map(String::as_str).collect();
    if c.light {
        let edge = Color32::from_rgb(0x2A, 0x2A, 0x2A);
        for d in [
            vec2(1.0, 0.0),
            vec2(-1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(0.0, -1.0),
        ] {
            pixel::sprite(&q, origin + d * px, &body, px, |ch| {
                (ch != '.').then_some(edge)
            });
        }
    }
    pixel::sprite(&q, origin, &body, px, ink);
    // Open eyes are rows 12 to 14; a blink keeps the last one.
    let eyes: Vec<&str> = GHOST
        .iter()
        .enumerate()
        .map(|(y, r)| if blink(ms) && y != 14 { "" } else { *r })
        .collect();
    let look = vec2(glance(ms) * px, 0.0);
    let dark = Color32::from_rgb(0x1E, 0x1E, 0x1E);
    pixel::sprite(&q, origin + look, &eyes, px, |ch| {
        (ch == 'E').then_some(dark)
    });

    // The letters rise in one after another.
    let font = FontId::new(64.0, crate::fonts::semibold());
    let mut x = 453.0;
    for (i, ch) in "Charon".chars().enumerate() {
        let letter = ch.to_string();
        let galley = p.layout_no_wrap(letter, font.clone(), c.text);
        let width = galley.size().x;
        let t = (ms as f64 - (600.0 + i as f64 * 55.0)) / 480.0;
        let k = cubic(0.2, 0.7, 0.2, 1.0, t.clamp(0.0, 1.0)) as f32;
        let at: Pos2 = pos2(x, 366.0 - galley.size().y / 2.0 + 14.0 * (1.0 - k));
        let mut q = p.clone();
        q.multiply_opacity(k);
        q.galley(at, galley, c.text);
        x += width - 1.3;
    }
}

/// The two things being waited for, when it takes a while.
fn slow(ui: &Ui, f: &Frame, light: &Light, y: f32, ms: u64) -> bool {
    let p = ui.painter();
    let c = f.c;
    let l = f.lang;
    let card = rect(312.0, y, 400.0, 72.0);
    p.rect_filled(card, 16.0, c.surface.gamma_multiply(0.55));
    let stroke = Stroke::new(1.0, light.edge);
    p.rect_stroke(card, 16.0, stroke, StrokeKind::Inside);
    let settings = if !f.answered {
        l.spl_check_settings_wait().to_owned()
    } else if f.first_run {
        l.spl_check_settings_first().to_owned()
    } else {
        f.servers.map_or_else(
            || l.spl_check_settings_wait().to_owned(),
            |n| l.spl_check_settings_servers(n as u64),
        )
    };
    let service = if f.answered {
        l.spl_check_service_ok()
    } else {
        l.spl_check_service_wait()
    };
    let rows = [
        (l.spl_check_service(), service.to_owned(), f.answered),
        (
            l.spl_check_settings(),
            settings,
            f.answered && (f.first_run || f.servers.is_some()),
        ),
    ];
    // The waiting squares breathe.
    let pulse = 0.675 + 0.325 * ((ms % 1600) as f32 / 1600.0 * std::f32::consts::TAU).cos();
    for (i, (name, value, ok)) in rows.into_iter().enumerate() {
        let mid = y + 23.0 + 26.0 * i as f32;
        let square = if ok {
            c.accent_text
        } else {
            c.transition.dot.gamma_multiply(pulse)
        };
        p.rect_filled(rect(328.0, mid - 4.0, 8.0, 8.0), 0.0, square);
        let ink = if ok { c.text } else { c.transition.text };
        let at = pos2(346.0, mid);
        text(p, at, Align2::LEFT_CENTER, name, mono(12.0), ink, 0.0);
        let at = pos2(696.0, mid);
        text(
            p,
            at,
            Align2::RIGHT_CENTER,
            &value,
            mono(12.0),
            c.text3,
            0.0,
        );
    }
    let note = wrapped(
        p,
        l.spl_slow_note(),
        sans(13.0),
        c.text2,
        420.0,
        3,
        19.0,
        0.0,
    );
    let height = note.size().y;
    let at = pos2(512.0 - note.size().x / 2.0, card.bottom() + 12.0);
    p.galley(at, note, c.text2);
    let quit = l.spl_quit();
    let w = paint::pill_width(p, quit, sans(13.0), 16.0);
    let r = rect(512.0 - w / 2.0, at.y + height + 12.0, w, 34.0);
    let response = area(ui, r, "quit-slow", quit);
    let mid = r.center();
    text(
        p,
        mid,
        Align2::CENTER_CENTER,
        quit,
        sans(13.0),
        c.text2,
        0.0,
    );
    response.clicked()
}

fn failed(ui: &Ui, f: &Frame, y: f32) -> Option<Act> {
    let p = ui.painter();
    let c = f.c;
    let l = f.lang;
    let chip = l.spl_failed_chip();
    let w = paint::pill_width(p, chip, bold(11.0), 10.0) + 24.0;
    let tag = rect((512.0 - w / 2.0).round(), y, w, 24.0);
    p.rect_filled(tag, 6.0, c.transition.soft);
    let square = rect(tag.left() + 10.0, y + 8.0, 8.0, 8.0);
    p.rect_filled(square, 0.0, c.transition.text);
    let at = pos2(tag.left() + 26.0, tag.center().y);
    let ink = c.transition.text;
    text(p, at, Align2::LEFT_CENTER, chip, bold(11.0), ink, 0.7);
    let mut y = y + 38.0;
    let at = pos2(512.0, y + 14.0);
    let title = l.spl_failed_title();
    text(
        p,
        at,
        Align2::CENTER_CENTER,
        title,
        semibold(22.0),
        c.text,
        0.0,
    );
    y += 42.0;
    let words = wrapped(
        p,
        l.spl_failed_desc(),
        sans(14.0),
        c.text2,
        440.0,
        4,
        21.0,
        0.0,
    );
    let height = words.size().y;
    p.galley(pos2(512.0 - words.size().x / 2.0, y), words, c.text2);
    y += height + 20.0;

    let list = [
        (l.spl_retry(), Act::Retry),
        (l.spl_open_data_folder(), Act::OpenFolder),
        (l.spl_quit(), Act::Quit),
    ];
    let width = |s: &str| paint::pill_width(p, s, sans(14.0), 18.0);
    let total: f32 = list.iter().map(|(s, _)| width(s) + 8.0).sum::<f32>() - 8.0;
    let mut x = (512.0 - total / 2.0).round();
    let mut pressed = None;
    for (name, act) in list {
        let r = Rect::from_min_size(pos2(x, y), egui::vec2(width(name), 40.0));
        x = r.right() + 8.0;
        let response = area(ui, r, name, name);
        let ink = match act {
            Act::Retry => {
                p.rect_filled(r, 20.0, c.text);
                c.bg
            }
            Act::OpenFolder => {
                let stroke = Stroke::new(1.0, c.control_border);
                p.rect_stroke(r, 20.0, stroke, StrokeKind::Inside);
                c.text
            }
            Act::Quit => c.text2,
        };
        let mid = r.center();
        text(p, mid, Align2::CENTER_CENTER, name, sans(14.0), ink, 0.0);
        if response.clicked() {
            pressed = Some(act);
        }
    }
    let foot = format!("> {}", l.spl_failed_foot());
    let at = pos2(512.0, y + 62.0);
    text(
        p,
        at,
        Align2::CENTER_CENTER,
        &foot,
        mono(10.0),
        c.text3,
        0.0,
    );
    pressed
}

/// Grey blocks where the next page's cards will be.
fn skeleton(p: &Painter, c: &Colors, light: &Light, first_run: bool) {
    #[derive(Clone, Copy)]
    enum Block {
        Chrome,
        Glass,
        Bar,
        Soft,
        Pill,
        Scene,
    }
    use Block::{Bar, Chrome, Glass, Pill, Scene, Soft};
    let first: &[(Block, f32, f32, f32, f32)] = &[
        (Chrome, 0.0, 0.0, 300.0, 732.0),
        (Glass, 20.0, 20.0, 259.0, 70.0),
        (Glass, 20.0, 616.0, 259.0, 68.0),
        (Bar, 336.0, 40.0, 300.0, 28.0),
        (Soft, 336.0, 84.0, 420.0, 14.0),
        (Glass, 336.0, 147.0, 341.0, 302.0),
        (Glass, 689.0, 147.0, 297.0, 302.0),
        (Glass, 336.0, 461.0, 650.0, 52.0),
        (Pill, 336.0, 658.0, 162.0, 48.0),
    ];
    let home: &[(Block, f32, f32, f32, f32)] = &[
        (Chrome, 0.0, 0.0, 72.0, 732.0),
        (Scene, 96.0, 20.0, 558.0, 364.0),
        (Glass, 668.0, 20.0, 332.0, 364.0),
        (Glass, 96.0, 398.0, 217.0, 84.0),
        (Glass, 325.0, 398.0, 217.0, 84.0),
        (Glass, 553.0, 398.0, 217.0, 84.0),
        (Glass, 782.0, 398.0, 217.0, 84.0),
        (Glass, 96.0, 496.0, 321.0, 213.0),
        (Glass, 429.0, 496.0, 279.0, 213.0),
        (Glass, 719.0, 496.0, 279.0, 213.0),
    ];
    for &(block, x, y, w, h) in if first_run { first } else { home } {
        let r = rect(x, y + 36.0, w, h);
        match block {
            Chrome => {
                p.rect_filled(r, 0.0, c.bg.gamma_multiply(0.45));
                let stroke = Stroke::new(1.0, c.divider.gamma_multiply(0.5));
                p.vline(r.right() - 0.5, r.y_range(), stroke);
            }
            Glass => {
                p.rect_filled(r, 16.0, c.surface.gamma_multiply(0.55));
                let stroke = Stroke::new(1.0, light.edge);
                p.rect_stroke(r, 16.0, stroke, StrokeKind::Inside);
            }
            Bar => {
                p.rect_filled(r, 8.0, c.text.gamma_multiply(0.08));
            }
            Soft => {
                p.rect_filled(r, 7.0, c.text.gamma_multiply(0.05));
            }
            Pill => {
                p.rect_filled(r, r.height() / 2.0, c.text);
            }
            Scene => {
                // Two bands of the sky, rounded at the outer corners.
                let top = rect(r.left(), r.top(), r.width(), r.height() / 2.0);
                let low = rect(r.left(), top.bottom(), r.width(), r.height() / 2.0);
                let round = |a: u8, b: u8| egui::CornerRadius {
                    nw: a,
                    ne: a,
                    sw: b,
                    se: b,
                };
                p.rect_filled(top, round(16, 0), rgba(light.scene[0], 1.0));
                p.rect_filled(low, round(0, 16), rgba(light.scene[1], 1.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_long_enough_before_it_calls_it_failed() {
        assert_eq!(step(1.0, 1.0, true, INTRO), Step::Intro);
        assert_eq!(step(2.0, 2.0, true, INTRO), Step::Done);
        assert_eq!(step(2.0, 2.0, false, INTRO), Step::Starting);
        assert_eq!(step(6.0, 6.0, false, INTRO), Step::Slow);
        assert_eq!(step(16.0, 16.0, false, INTRO), Step::Failed);
        assert_eq!(step(20.0, 1.0, false, INTRO), Step::Starting);
    }
}
