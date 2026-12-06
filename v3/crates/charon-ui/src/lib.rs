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

#[cfg(target_os = "android")]
mod vpn;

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
}

impl Probe {
    fn new(cc: &eframe::CreationContext<'_>, ime: Ime) -> Self {
        load_han_font(&cc.egui_ctx);
        Self {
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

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
        ui.monospace(vpn::STATUS.lock().unwrap().as_str());
        if let Some((up, down)) = vpn::traffic() {
            ui.monospace(format!("up {up} B, down {down} B"));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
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

/// Han glyphs come from a system font for the probe. R2 bundles the board font.
fn load_han_font(ctx: &egui::Context) {
    let (path, index) = if cfg!(target_os = "android") {
        ("/system/fonts/NotoSansCJK-Regular.ttc", 2) // face 2 = Simplified Chinese
    } else {
        ("C:/Windows/Fonts/msyh.ttc", 0)
    };
    let Ok(bytes) = std::fs::read(path) else {
        log::warn!("no Han font at {path}");
        return;
    };
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("han".into(), data.into());
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.get_mut(&family).unwrap().push("han".into());
    }
    ctx.set_fonts(fonts);
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1024.0, 768.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "Charon",
        opts,
        Box::new(|cc| {
            Ok(Box::new(Probe::new(
                cc,
                Ime {
                    last: String::new(),
                },
            )))
        }),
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
    let opts = eframe::NativeOptions {
        android_app: Some(app.clone()),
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
