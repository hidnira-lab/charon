//! The desktop window: the service client, the chrome and the current page.
//! The pages themselves come next (F3 stages 3 to 5); for now each shows its
//! name, and Home a temporary button to drive the service.
//!
//! Until Settings exists: `CHARON_LANG=en|id|zh`, `CHARON_THEME=light`,
//! `CHARON_PIPE=<name>` (the fake core's is `\\.\pipe\charon-fake`), and for
//! screenshots `CHARON_SHOT=<file>`, `CHARON_PAGE=servers|..`, `CHARON_SIDEBAR=1`.

use crate::client::{Client, Link, Snapshot};
use crate::shell::{Action, Model, Page, Shell, rect, text};
use crate::theme::{Colors, DARK, LIGHT};
use crate::tr::Lang;
use crate::ui_state::UiState;
use crate::{fonts, glass, shot_after_frames};
use charon_core::proto::{Empty, command::Kind as Cmd};
use charon_service::pipe::{Conn, win};
use eframe::egui::{self, Align2, FontId, Stroke, StrokeKind, pos2};
use std::sync::Arc;
use std::time::Duration;

/// The one animation clock: 8 frames a second, the pace of the pixel art.
const FPS: f64 = 8.0;

pub struct App {
    client: Client,
    lang: Lang,
    colors: &'static Colors,
    ambient: glass::Ambient,
    shell: Shell,
    shot: Option<String>,
}

fn now_time() -> glass::Time {
    glass::Time::of_hour(jiff::ZonedDateTime::now().hour())
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        fonts::install(&cc.egui_ctx);
        round_corners(cc);
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let colors = if env("CHARON_THEME") == "light" {
            &LIGHT
        } else {
            &DARK
        };
        cc.egui_ctx.set_theme(if colors.light {
            egui::Theme::Light
        } else {
            egui::Theme::Dark
        });
        let pipe = match env("CHARON_PIPE") {
            p if p.is_empty() => win::DEFAULT_PIPE_NAME.into(),
            p => p,
        };
        let wake = cc.egui_ctx.clone();
        let client = Client::start(
            move || win::connect(&pipe).map(|c| Arc::new(c) as Arc<dyn Conn>),
            move || wake.request_repaint(),
        );
        let page = match env("CHARON_PAGE").as_str() {
            "servers" => Page::Servers,
            "split" => Page::Split,
            "telemetry" => Page::Telemetry,
            "settings" => Page::Settings,
            _ => Page::Home,
        };
        Self {
            client,
            lang: Lang::from_code(&env("CHARON_LANG")),
            colors,
            ambient: glass::Ambient::new(&cc.egui_ctx, now_time(), colors.light),
            shell: Shell {
                page,
                open: env("CHARON_SIDEBAR") == "1",
            },
            shot: std::env::var("CHARON_SHOT").ok(),
        }
    }

    /// Breathing light behind everything. Nothing moves while the window is
    /// not looked at.
    fn background(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let time = now_time();
        if time != self.ambient.time {
            self.ambient = glass::Ambient::new(&ctx, time, self.colors.light);
        }
        let (focused, minimized, now) = ctx.input(|i| {
            (
                i.viewport().focused.unwrap_or(true),
                i.viewport().minimized.unwrap_or(false),
                i.time,
            )
        });
        let tick = (now * FPS).floor();
        if focused && !minimized {
            let next = (tick + 1.0) / FPS - now;
            ctx.request_repaint_after(Duration::from_secs_f64(next.max(0.001)));
        }
        let screen = rect(0.0, 0.0, glass::CANVAS.x, glass::CANVAS.y);
        glass::paint(
            ui.painter(),
            &self.ambient,
            egui::emath::RectTransform::identity(screen),
            &[],
            false,
            glass::breath(Some(tick / FPS)),
        );
    }

    fn page(&mut self, ui: &mut egui::Ui, s: &Snapshot, state: UiState) {
        let p = ui.painter().clone();
        text(
            &p,
            pos2(96.0, 56.0),
            Align2::LEFT_TOP,
            self.shell.page.title(self.lang),
            FontId::new(28.0, fonts::semibold()),
            self.colors.text,
            -0.4,
        );
        // Temporary, until the Home, Service and Splash screens exist.
        if self.shell.page != Page::Home {
            return;
        }
        let line = match s.link {
            Link::Ready => format!("{state:?} · service {}", s.service_version),
            Link::Connecting => "waiting for the service".into(),
            Link::NeedsUpdate { service_protocol } => {
                format!("the service speaks protocol {service_protocol}")
            }
        };
        text(
            &p,
            pos2(96.0, 100.0),
            Align2::LEFT_TOP,
            &line,
            FontId::monospace(11.0),
            self.colors.text2,
            0.0,
        );
        let idle = matches!(
            state,
            UiState::Disconnected | UiState::CouldNotReach | UiState::TunnelLost
        );
        let (label, cmd) = if idle {
            (self.lang.action_connect(), Cmd::Connect(Empty {}))
        } else {
            (self.lang.action_disconnect(), Cmd::Disconnect(Empty {}))
        };
        let button = rect(96.0, 126.0, 160.0, 36.0);
        if s.link == Link::Ready && ui.put(button, egui::Button::new(label)).clicked() {
            self.client.send(cmd);
        }
    }

    fn model(&self, s: &Snapshot) -> Model {
        let state = UiState::project(&s.status, !s.config.servers.is_empty());
        let active = if s.status.active_server_id.is_empty() {
            &s.config.chosen_server_id
        } else {
            &s.status.active_server_id
        };
        let settings = s.config.settings.clone().unwrap_or_default();
        Model {
            state,
            code: if active.is_empty() {
                "—".into()
            } else {
                active.clone()
            },
            meta: meta(self.lang, s, state),
            servers: s.config.servers.len(),
            armed: u8::from(settings.kill_switch) + u8::from(settings.auto_reconnect),
        }
    }
}

/// The note after the server code (board: sideMeta).
fn meta(lang: Lang, s: &Snapshot, state: UiState) -> String {
    use UiState::*;
    let st = &s.status;
    match state {
        Connected | CheckingNetwork | OnBackup | Verifying => {
            // Counted from the service's own timestamps, plus the time since.
            let since = s.status_at.map_or(0, |t| t.elapsed().as_millis() as i64);
            clock((st.service_now_ms - st.phase_since_ms + since) / 1000)
        }
        Disconnected | Disconnecting => lang.rail_meta_ready().into(),
        Blocked => lang.rail_meta_held().into(),
        NoServer => lang.rail_meta_none().into(),
        Reconnecting | ReconnectingHeld => {
            let max = if st.max_attempts > 0 {
                st.max_attempts
            } else {
                5
            };
            lang.rail_meta_try(st.attempt, max)
        }
        Switching => lang.rail_meta_verifying().into(),
        TunnelLost => lang.rail_meta_lost().into(),
        CouldNotReach => lang.rail_meta_failed().into(),
        WakingUp => lang.rail_meta_waking().into(),
    }
}

fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    let tail = format!("{:02}:{:02}", s / 60 % 60, s % 60);
    if s >= 3600 {
        format!("{:02}:{tail}", s / 3600)
    } else {
        tail
    }
}

/// Windows 11 does not round a window without a frame unless asked.
fn round_corners(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    if let Ok(handle) = cc.window_handle()
        && let RawWindowHandle::Win32(h) = handle.as_raw()
    {
        let preference = DWMWCP_ROUND;
        // SAFETY: a live window of this process and a value of the stated size.
        unsafe {
            DwmSetWindowAttribute(
                h.hwnd.get() as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const preference).cast(),
                size_of_val(&preference) as u32,
            );
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Toasts come with the tray (stage 6); until then notices are dropped.
        self.client.take_notices();
        let snapshot = self.client.snapshot();
        let model = self.model(&snapshot);

        self.background(ui);
        self.page(ui, &snapshot, model.state);
        match self.shell.ui(ui, self.colors, self.lang, &model) {
            Some(Action::Drag) => ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag),
            Some(Action::Hide) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(Action::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            None => {}
        }
        ui.painter().rect_stroke(
            rect(0.0, 0.0, glass::CANVAS.x, glass::CANVAS.y),
            8.0,
            Stroke::new(1.0, self.colors.divider),
            StrokeKind::Inside,
        );

        if let Some(path) = &self.shot
            && ctx.input(|i| i.time) > 1.5
        {
            shot_after_frames(&ctx, path.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_shows_hours_only_when_there_are_some() {
        assert_eq!(clock(-3), "00:00");
        assert_eq!(clock(65), "01:05");
        assert_eq!(clock(3 * 3600 + 7), "03:00:07");
    }
}
