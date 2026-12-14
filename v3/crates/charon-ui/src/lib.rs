//! Charon UI (egui). For now: the R1 probe, which checks text input on a real
//! Android phone (soft keyboard, Chinese IME, paste, Back, keyboard insets).
//!
//! winit 0.30 on Android drops GameActivity's TextEvent, so soft keyboard text
//! never reaches egui on its own. The probe mirrors the GameActivity text input
//! state into the focused field instead (see `Ime`).

use eframe::egui;
use std::collections::VecDeque;

#[cfg(target_os = "android")]
use android_activity::AndroidApp;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod city;
pub mod client;
pub mod config_edit;
pub mod dial;
pub mod flags;
mod fonts;
pub mod form;
mod glass;
pub mod home;
mod home_mock;
pub mod home_view;
pub mod paint;
pub mod pixel;
pub mod prefs;
mod r2;
pub mod scene;
#[cfg(test)]
mod screen_tests;
pub mod server_dialogs;
pub mod server_form;
pub mod servers;
pub mod service;
pub mod settings;
pub mod setup;
pub mod setup_scene;
pub mod setup_view;
pub mod shell;
pub mod splash;
pub mod split;
pub mod split_view;
#[cfg(windows)]
mod system;
pub mod telemetry;
pub mod telemetry_view;
pub mod theme;
pub mod tr;
#[cfg(windows)]
mod tray;
pub mod trust;
pub mod ui_state;
pub mod updates;
pub mod updates_view;
#[cfg(target_os = "android")]
mod vpn;

/// R3 view state: the glass panels over the ambient.
struct GlassView {
    amb: glass::Ambient,
    blur: bool,
    breathe: bool,
    /// Desktop only: save a screenshot here (raw RGBA + size) and quit.
    shot: Option<String>,
    frames: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Link,
    Name,
    Pass,
}

pub struct Probe {
    link: String,
    name: String,
    pass: String,
    focused: Option<Field>,
    log: VecDeque<String>,
    ime: Ime,
    glass: Option<GlassView>,
    home: Option<home_mock::Home>,
    #[cfg(windows)]
    tray: Option<tray::Tray>,
}

impl Probe {
    fn new(cc: &eframe::CreationContext<'_>, ime: Ime) -> Self {
        #[cfg(target_os = "android")]
        vpn::watch(cc.egui_ctx.clone());
        fonts::install(&cc.egui_ctx);
        mark("fonts set");
        // CHARON_HOME=1 opens the R4 Home stand-in (CHARON_REDUCE=1 starts with
        // reduced effects).
        let home = std::env::var("CHARON_HOME").is_ok().then(|| {
            let h = home_mock::Home::new(&cc.egui_ctx, std::env::var("CHARON_REDUCE").is_ok());
            mark("home built (ambient textures)");
            h
        });
        // Desktop: CHARON_R3=day|night opens the glass view static, CHARON_R3_SHOT=<file> screenshots it.
        let glass = std::env::var("CHARON_R3").ok().map(|t| {
            cc.egui_ctx.set_pixels_per_point(1.0);
            let time = if t == "night" {
                glass::Time::Night
            } else {
                glass::Time::Day
            };
            GlassView {
                amb: glass::Ambient::new(&cc.egui_ctx, time, false),
                blur: std::env::var("CHARON_R3_BLUR").as_deref() != Ok("off"),
                breathe: false,
                shot: std::env::var("CHARON_R3_SHOT").ok(),
                frames: 0,
            }
        });
        // CHARON_TRAY=1 adds the R7 tray; closing the window then hides it
        // (CHARON_TRIM=1 also trims the working set while hidden).
        #[cfg(windows)]
        let tray = std::env::var("CHARON_TRAY").is_ok().then(|| {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let RawWindowHandle::Win32(h) = cc.window_handle().unwrap().as_raw() else {
                unreachable!()
            };
            tray::register_aumid();
            tray::Tray::new(&cc.egui_ctx, h.hwnd.get() as _)
        });
        Self {
            #[cfg(windows)]
            tray,
            home,
            glass,
            link: String::new(),
            name: String::new(),
            pass: String::new(),
            focused: None,
            log: VecDeque::new(),
            ime,
        }
    }

    fn note(&mut self, s: String) {
        log::info!("{s}");
        if self.log.len() == 12 {
            self.log.pop_front();
        }
        self.log.push_back(s);
    }

    fn field(&mut self, f: Field) -> &mut String {
        match f {
            Field::Link => &mut self.link,
            Field::Name => &mut self.name,
            Field::Pass => &mut self.pass,
        }
    }
}

impl eframe::App for Probe {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.cumulative_frame_nr() < 2
            || std::env::var("CHARON_TIMING").as_deref() == Ok("frames")
        {
            // cpu: the previous frame's ui + tessellation time, as eframe measures it.
            let cpu = frame.info().cpu_usage.unwrap_or(0.0) * 1000.0;
            mark(&format!(
                "frame {} cpu {cpu:.2} ms",
                ctx.cumulative_frame_nr()
            ));
        }
        #[cfg(windows)]
        if let Some(t) = &mut self.tray {
            tray_ui(ui, t);
        }
        // Android Back: close the open sub view, or at the root send the task to
        // the background. The activity is never finished, because winit cannot
        // make a second event loop in a process that the VPN service keeps alive (R8).
        #[cfg(target_os = "android")]
        if ctx.input(|i| i.key_pressed(egui::Key::BrowserBack)) {
            if self.home.is_some() || self.glass.is_some() {
                self.home = None;
                self.glass = None;
            } else if let Err(e) = vpn::activity_call(&self.ime.app, jni::jni_str!("moveToBack")) {
                self.note(format!("moveToBack failed: {e}"));
            } else {
                self.note("Back: moved to background".into());
            }
        }
        if let Some(h) = &mut self.home {
            h.ui(ui);
            if let Ok(path) = std::env::var("CHARON_SHOT") {
                shot_after_frames(&ctx, path);
            }
            return;
        }
        if let Ok(runs) = std::env::var("CHARON_R2") {
            r2::ui(ui, &runs);
            if let Ok(path) = std::env::var("CHARON_SHOT") {
                shot_after_frames(&ctx, path);
            }
            return;
        }
        if let Ok(cells) = std::env::var("CHARON_R3_CELLS") {
            card_probe(ui, &cells);
            return;
        }
        if self.glass.is_some() {
            self.glass_ui(ui);
            return;
        }

        // Keys egui saw (hardware keys, Back, and whatever the IME sends as key events).
        let keys: Vec<String> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key, pressed: true, ..
                    } => Some(format!("key {key:?}")),
                    egui::Event::Text(t) => Some(format!("text {t:?}")),
                    egui::Event::Paste(t) => Some(format!("paste {} chars", t.chars().count())),
                    egui::Event::Ime(e) => Some(format!("ime {e:?}")),
                    _ => None,
                })
                .collect()
        });
        for k in keys {
            self.note(k);
        }

        let mut now_focused = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.add_space(24.0);
            if ui.button("R4 home").clicked() {
                self.home = Some(home_mock::Home::new(ui.ctx(), false));
            }
            if ui.button("R3 glass").clicked() {
                self.glass = Some(GlassView {
                    amb: glass::Ambient::new(ui.ctx(), glass::Time::Night, false),
                    blur: true,
                    breathe: true,
                    shot: None,
                    frames: 0,
                });
            }
            self.ime.vpn_panel(ui);
            ui.heading("Charon v3 · R1 input probe");
            ui.label("Tempel tautan server  ·  粘贴服务器链接  ·  Paste a server link");
            ui.add_space(8.0);

            for (f, label, password) in [
                (Field::Link, "Link (vless://…)", false),
                (Field::Name, "Name · Nama · 名称", false),
                (Field::Pass, "Passphrase", true),
            ] {
                ui.label(label);
                let text = self.field(f);
                let r = ui.add(
                    egui::TextEdit::singleline(text)
                        .password(password)
                        .desired_width(f32::INFINITY),
                );
                if r.has_focus() {
                    now_focused = Some(f);
                }
                ui.add_space(6.0);
            }

            ui.separator();
            ui.monospace(format!("focused: {:?}", self.focused));
            ui.monospace(format!(
                "link: {} chars, name: {:?}",
                self.link.chars().count(),
                self.name
            ));
            ui.monospace(format!("screen: {:?}", ctx.content_rect()));
            ui.monospace(self.ime.debug());
            ui.separator();
            for l in &self.log {
                ui.monospace(l);
            }
        });

        if now_focused != self.focused {
            self.note(format!("focus {:?} -> {:?}", self.focused, now_focused));
            self.focused = now_focused;
            if let Some(f) = now_focused {
                let text = self.field(f).clone();
                self.ime.begin(&text);
            } else {
                self.ime.end();
            }
        } else if let Some(f) = self.focused {
            let mut text = std::mem::take(self.field(f));
            if let Some(change) = self.ime.sync(&mut text) {
                self.note(change);
            }
            *self.field(f) = text;
        }

        if self.focused.is_some() && self.ime.polls() {
            // winit does not wake us for IME changes, so poll while a field is focused.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

impl Probe {
    fn glass_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let g = self.glass.as_mut().unwrap();
        let screen = ctx.content_rect();
        // Fit the 1024x768 canvas into the screen width (phone) or 1:1 (desktop).
        let s = (screen.width() / glass::CANVAS.x).min(1.0);
        let to_screen = egui::emath::RectTransform::from_to(
            egui::Rect::from_min_size(egui::Pos2::ZERO, glass::CANVAS),
            egui::Rect::from_min_size(
                screen.min + egui::vec2(0.0, 40.0 * (1.0 - s)),
                glass::CANVAS * s,
            ),
        );
        let panels: Vec<egui::Rect> = glass::PANELS
            .iter()
            .map(|[x, y, w, h]| egui::Rect::from_min_size(egui::pos2(*x, *y), egui::vec2(*w, *h)))
            .collect();
        let t = g.breathe.then(|| ctx.input(|i| i.time));
        glass::paint(
            ui.painter(),
            &g.amb,
            to_screen,
            &panels,
            g.blur,
            glass::breath(t),
        );
        if g.breathe {
            ctx.request_repaint();
        }

        if let Some(path) = g.shot.clone() {
            g.frames += 1;
            if g.frames == 3 {
                let c = ctx.clone();
                let cb = egui::ScreenshotCallback::new(move |img| {
                    let mut raw = format!(
                        "{} {}
",
                        img.resolution()[0],
                        img.resolution()[1]
                    )
                    .into_bytes();
                    raw.extend(img.pixels().iter().flat_map(|c| c.to_array()));
                    std::fs::write(&path, raw).unwrap();
                    c.send_viewport_cmd(egui::ViewportCommand::Close);
                    c.request_repaint();
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(cb));
            }
            ctx.request_repaint();
            return;
        }

        let mut back = false;
        egui::Area::new(egui::Id::unique("r3"))
            .fixed_pos(screen.left_bottom() + egui::vec2(8.0, -160.0))
            .show(&ctx, |ui| {
                ui.monospace(format!("ambient built in {:.1} ms", g.amb.build_ms));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut g.blur, "blur");
                    ui.checkbox(&mut g.breathe, "breathe");
                    if ui.button(format!("{:?}", g.amb.time)).clicked() {
                        let next = match g.amb.time {
                            glass::Time::Night => glass::Time::Day,
                            _ => glass::Time::Night,
                        };
                        g.amb = glass::Ambient::new(&ctx, next, false);
                    }
                    back = ui.button("back").clicked();
                });
            });
        if back {
            self.glass = None;
        }
    }
}

/// Desktop R3 card check: draws the pixel scene from `cells` (x y #rrggbb per line,
/// 6 px blocks, 558x364), the card backdrop blurred on the CPU, screenshots, quits.
fn card_probe(ui: &mut egui::Ui, cells: &str) {
    use egui::{Color32, ColorImage, Pos2, Rect, TextureOptions, vec2};
    let ctx = ui.ctx().clone();
    ctx.set_pixels_per_point(1.0);
    let id = egui::Id::unique("card_textures");
    let tex: Option<(egui::TextureHandle, egui::TextureHandle, f32)> = ctx.data(|d| d.get_temp(id));
    let (scene, back, ms) = tex.unwrap_or_else(|| {
        let mut img = ColorImage::filled([558, 364], Color32::from_rgb(0x12, 0x12, 0x12));
        for line in std::fs::read_to_string(cells).unwrap().lines() {
            let v: Vec<&str> = line.split_whitespace().collect();
            let (x, y): (usize, usize) = (v[0].parse().unwrap(), v[1].parse().unwrap());
            let c = u32::from_str_radix(&v[2][1..], 16).unwrap();
            let col = Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
            for yy in y..(y + 6).min(364) {
                for xx in x..(x + 6).min(558) {
                    img.pixels_mut()[yy * 558 + xx] = col;
                }
            }
        }
        let t0 = std::time::Instant::now();
        let down = std::env::var("CHARON_R3_DOWN").map_or(1, |v| v.parse().unwrap());
        let b = glass::card_backdrop(&img, [12, 12, 250, 80], 10.0, down);
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        let t = (
            ctx.load_texture("scene", img, TextureOptions::NEAREST),
            ctx.load_texture("card", b, TextureOptions::LINEAR),
            ms,
        );
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let p = ui.painter();
    let full = Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0));
    p.image(
        scene.id(),
        Rect::from_min_size(Pos2::ZERO, vec2(558.0, 364.0)),
        full,
        Color32::WHITE,
    );
    let card = Rect::from_min_size(egui::pos2(12.0, 12.0), vec2(250.0, 80.0));
    p.image(back.id(), card, full, Color32::WHITE);
    p.rect_filled(card, 0.0, Color32::from_rgba_unmultiplied(18, 18, 18, 184));
    log::info!("card backdrop blur took {ms:.2} ms");
    if let Ok(path) = std::env::var("CHARON_R3_SHOT") {
        let n = ctx.data_mut(|d| {
            let n: &mut u32 = d.get_temp_mut_or_default(egui::Id::unique("n"));
            *n += 1;
            *n
        });
        if n == 3 {
            let c = ctx.clone();
            println!("card backdrop blur took {ms:.2} ms");
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let mut raw = format!(
                        "{} {}
",
                        img.resolution()[0],
                        img.resolution()[1]
                    )
                    .into_bytes();
                    raw.extend(img.pixels().iter().flat_map(|c| c.to_array()));
                    std::fs::write(&path, raw).unwrap();
                    c.send_viewport_cmd(egui::ViewportCommand::Close);
                    c.request_repaint();
                }),
            ));
        }
        ctx.request_repaint();
    }
}

/// Process start (desktop), for the startup timeline printed by `mark`.
static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Prints ms since start when CHARON_TIMING is set.
fn mark(what: &str) {
    if std::env::var("CHARON_TIMING").is_ok() {
        let t = START.get_or_init(std::time::Instant::now).elapsed();
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        eprintln!(
            "[timing] {:>7.1} ms  wall {wall}  {what}",
            t.as_secs_f64() * 1000.0
        );
    }
}

/// R7: close hides to the tray; shows what the tray and the toast sent.
#[cfg(windows)]
fn tray_ui(ui: &mut egui::Ui, t: &mut tray::Tray) {
    let ctx = ui.ctx().clone();
    if ctx.input(|i| i.viewport().close_requested()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        tray::hide_window(t.hwnd());
        if std::env::var("CHARON_TRIM").is_ok() {
            tray::trim_memory();
        }
    }
    while let Ok(a) = t.asks.try_recv() {
        t.log.push(format!("{a:?}"));
    }
    if let Some(a) = tray::LAST_ACTION.lock().unwrap().take() {
        t.log.push(format!("toast button: {a}"));
    }
    egui::Area::new(egui::Id::unique("tray_log"))
        .fixed_pos(egui::pos2(700.0, 6.0))
        .show(&ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Connect").clicked() {
                    tray::set_state(true);
                    t.log.push("connected".into());
                }
                ui.label(
                    t.log
                        .iter()
                        .rev()
                        .take(2)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
            });
        });
}

/// Desktop checks: on the third frame, saves a screenshot (header "W H\n", RGBA) and quits.
fn shot_after_frames(ctx: &egui::Context, path: String) {
    let n = ctx.data_mut(|d| {
        let n: &mut u32 = d.get_temp_mut_or_default(egui::Id::unique("shot_frames"));
        *n += 1;
        *n
    });
    if n == 3 {
        let c = ctx.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
            egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let mut raw = format!(
                    "{w} {h}
"
                )
                .into_bytes();
                raw.extend(img.pixels().iter().flat_map(|c| c.to_array()));
                std::fs::write(&path, raw).unwrap();
                c.send_viewport_cmd(egui::ViewportCommand::Close);
                c.request_repaint();
            }),
        ));
    }
    ctx.request_repaint();
}

/// Mirrors the Android IME buffer into the focused egui field. No-op on desktop.
struct Ime {
    #[cfg(target_os = "android")]
    app: AndroidApp,
    /// Last IME text we saw or set, to tell which side changed.
    last: String,
}

impl Ime {
    fn polls(&self) -> bool {
        cfg!(target_os = "android")
    }

    #[cfg(target_os = "android")]
    fn begin(&mut self, text: &str) {
        use android_activity::input::{TextInputState, TextSpan};
        // GameTextInput counts UTF-16 units ("你好" ends at 2), not bytes.
        let end = text.encode_utf16().count();
        self.app.set_text_input_state(TextInputState {
            text: text.to_owned(),
            selection: TextSpan { start: end, end },
            compose_region: None,
        });
        self.last = text.to_owned();
        self.app.show_soft_input(true);
    }

    #[cfg(target_os = "android")]
    fn end(&mut self) {
        self.app.hide_soft_input(false);
    }

    /// One frame: if the IME changed, its text wins; if egui changed the
    /// field (key events), push the field to the IME.
    #[cfg(target_os = "android")]
    fn sync(&mut self, field: &mut String) -> Option<String> {
        let state = self.app.text_input_state();
        if state.text != self.last {
            let msg = format!(
                "ime -> field {:?} sel {}..{} compose {:?}",
                state.text, state.selection.start, state.selection.end, state.compose_region
            );
            *field = state.text.clone();
            self.last = state.text;
            Some(msg)
        } else if *field != self.last {
            let text = field.clone();
            self.begin(&text);
            Some(format!("field -> ime {text:?}"))
        } else {
            None
        }
    }

    #[cfg(target_os = "android")]
    fn debug(&self) -> String {
        let s = self.app.text_input_state();
        format!(
            "ime: {:?} sel {}..{} compose {:?} content_rect {:?}",
            s.text,
            s.selection.start,
            s.selection.end,
            s.compose_region,
            self.app.content_rect()
        )
    }

    /// R5 probe: Connect / Disconnect and the Xray byte counters.
    #[cfg(target_os = "android")]
    fn vpn_panel(&self, ui: &mut egui::Ui) {
        ui.heading("R5 Xray probe");
        ui.horizontal(|ui| {
            if ui.button("Connect").clicked() {
                vpn::request(&self.app, true);
            }
            if ui.button("Disconnect").clicked() {
                vpn::request(&self.app, false);
            }
        });
        // The tunnel lives in the `:vpn` process; this is what it reports (R8).
        let r = vpn::REMOTE.lock().unwrap().clone();
        if !r.connected {
            ui.monospace("core: not running (no :vpn process)");
        } else if let Some(st) = &r.status {
            let phase = charon_core::proto::Phase::try_from(st.phase)
                .map_or("?".into(), |p| format!("{p:?}"));
            let secs = (st.service_now_ms - st.phase_since_ms) / 1000;
            ui.monospace(format!(
                "core: {phase} for {secs} s (pid of UI {})",
                std::process::id()
            ));
            if let Some(t) = &r.throughput {
                ui.monospace(format!("down {} B/s, up {} B/s", t.down_bps, t.up_bps));
            }
        }
        ui.separator();
    }

    #[cfg(not(target_os = "android"))]
    fn vpn_panel(&self, _: &mut egui::Ui) {}
    #[cfg(not(target_os = "android"))]
    fn begin(&mut self, _: &str) {}
    #[cfg(not(target_os = "android"))]
    fn end(&mut self) {}
    #[cfg(not(target_os = "android"))]
    fn sync(&mut self, _: &mut String) -> Option<String> {
        None
    }
    #[cfg(not(target_os = "android"))]
    fn debug(&self) -> String {
        format!("ime: desktop ({} chars last)", self.last.len())
    }
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    // The F0 probes stay reachable through their switches.
    #[cfg(windows)]
    if ![
        "CHARON_PROBE",
        "CHARON_HOME",
        "CHARON_R2",
        "CHARON_R3",
        "CHARON_R3_CELLS",
        "CHARON_TRAY",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some())
    {
        return run_app();
    }
    START.get_or_init(std::time::Instant::now);
    mark("main");
    let opts = eframe::NativeOptions {
        // CHARON_SYSFONTS=0 skips the background scan of every installed font.
        system_font_fallback: std::env::var("CHARON_SYSFONTS").as_deref() != Ok("0"),
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 768.0])
            .with_resizable(false),
        // CHARON_RENDERER=glow picks OpenGL; the default is wgpu.
        renderer: if std::env::var("CHARON_RENDERER").as_deref() == Ok("glow") {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        ..Default::default()
    };
    eframe::run_native(
        "Charon",
        opts,
        Box::new(|cc| {
            mark("app create");
            Ok(Box::new(Probe::new(
                cc,
                Ime {
                    last: String::new(),
                },
            )))
        }),
    )
}

/// The app: a fixed window that draws its own title bar (board HomeDesktop).
#[cfg(windows)]
fn run_app() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 768.0])
            .with_resizable(false)
            .with_decorations(false),
        // Glow: a third of wgpu's memory and quicker to appear (plan, R4).
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Charon",
        opts,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("charon"),
    );
    static ENTRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = ENTRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    log::info!("android_main entry {n} in pid {}", std::process::id());
    START.get_or_init(std::time::Instant::now);
    // Probe switches: files/probe.conf holds NAME=value lines (CHARON_HOME,
    // CHARON_RENDERER, CHARON_TIMING, ...), the same switches as desktop env vars.
    if let Some(conf) = app
        .internal_data_path()
        .and_then(|d| std::fs::read_to_string(d.join("probe.conf")).ok())
    {
        for (k, v) in conf.lines().filter_map(|l| l.trim().split_once('=')) {
            log::info!("probe.conf: {k}={v}");
            // SAFETY: set once at start, before this code starts any thread that reads them.
            unsafe { std::env::set_var(k, v) };
        }
    }
    mark("android_main");
    let opts = eframe::NativeOptions {
        android_app: Some(app.clone()),
        renderer: if std::env::var("CHARON_RENDERER").as_deref() == Ok("glow") {
            eframe::Renderer::Glow
        } else {
            eframe::Renderer::Wgpu
        },
        ..Default::default()
    };
    let res = eframe::run_native(
        "Charon",
        opts,
        Box::new(move |cc| {
            Ok(Box::new(Probe::new(
                cc,
                Ime {
                    app,
                    last: String::new(),
                },
            )))
        }),
    );
    if let Err(e) = res {
        log::error!("eframe: {e}");
    }
}
