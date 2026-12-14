//! The desktop window: the service client, the chrome and the current page.
//! Home is done; the other pages show their name until F3 stages 4 and 5.
//!
//! Until Settings exists: `CHARON_LANG=en|id|zh`, `CHARON_THEME=light`,
//! `CHARON_PIPE=<name>` (the fake core's is `\\.\pipe\charon-fake`), and for
//! screenshots `CHARON_SHOT=<file>` (after `CHARON_SHOT_AT` seconds), `CHARON_PAGE=servers|..`, `CHARON_SIDEBAR=1`.

use crate::client::{Client, Link, Snapshot};
use crate::home::{Frame, Home};
use crate::home_view::{Do, HomeView, clock};
use crate::servers::{self, Servers};
use crate::shell::{Action, Model, Page, Shell, rect, text};
use crate::split::{self, Split};
use crate::telemetry::{self, Telemetry};
use crate::theme::{Colors, DARK, LIGHT};
use crate::tr::Lang;
use crate::ui_state::UiState;
use crate::{fonts, glass, shot_after_frames};
use charon_core::proto::{Config, Empty, Phase, ServerRef, command::Kind as Cmd};
use charon_service::pipe::{Conn, win};
use eframe::egui::{self, Align2, FontId, Stroke, StrokeKind, pos2};
use jiff::tz::TimeZone;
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
    home: Home,
    split: Split,
    servers: Servers,
    telemetry: Telemetry,
    /// Connect again as soon as the disconnect asked for is done.
    reconnect: bool,
    zone: TimeZone,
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
            home: Home::new(),
            split: Split::default(),
            servers: Servers::default(),
            telemetry: Telemetry::default(),
            reconnect: false,
            zone: TimeZone::system(),
            shot: std::env::var("CHARON_SHOT").ok(),
        }
    }

    /// Breathing light behind everything. Nothing moves while the window is
    /// not looked at. Returns the animation tick.
    fn background(&mut self, ui: &mut egui::Ui) -> f64 {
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
        tick
    }

    fn view<'a>(&self, s: &'a Snapshot, state: UiState) -> HomeView<'a> {
        // The service's clock: the last time it gave, plus the time since.
        let since = s.status_at.map_or(0, |t| t.elapsed().as_millis() as i64);
        HomeView {
            lang: self.lang,
            snapshot: s,
            state,
            now_ms: s.status.service_now_ms + since,
            zone: self.zone.clone(),
        }
    }

    fn page(&mut self, ui: &mut egui::Ui, s: &Snapshot, state: UiState, tick: f64) {
        if self.shell.page == Page::Home && s.link == Link::Ready {
            let frame = Frame {
                c: self.colors,
                view: self.view(s, state),
                time: self.ambient.time,
                edge: glass::edge(self.ambient.time),
                ms: (tick * 1000.0 / FPS) as u64,
            };
            if let Some(act) = self.home.show(ui, &frame) {
                self.perform(s, act);
            }
            return;
        }
        if self.shell.page == Page::Servers && s.link == Link::Ready {
            let frame = servers::Frame {
                c: self.colors,
                lang: self.lang,
                snapshot: s,
                edge: glass::edge(self.ambient.time),
            };
            match self.servers.show(ui, &frame) {
                Some(servers::Act::Save(config)) => self.save(s, config),
                Some(servers::Act::Choose(id)) => self.choose(s, id),
                Some(servers::Act::Disconnect) => {
                    self.client.send(Cmd::Disconnect(Empty {}));
                }
                None => {}
            }
            return;
        }
        if self.shell.page == Page::Split && s.link == Link::Ready {
            let frame = split::Frame {
                c: self.colors,
                lang: self.lang,
                snapshot: s,
                edge: glass::edge(self.ambient.time),
            };
            match self.split.show(ui, &frame) {
                Some(split::Act::Save(config)) => self.save(s, config),
                Some(split::Act::Reconnect) => {
                    self.reconnect = self.client.send(Cmd::Disconnect(Empty {}));
                }
                None => {}
            }
            return;
        }
        if self.shell.page == Page::Telemetry && s.link == Link::Ready {
            let frame = telemetry::Frame {
                c: self.colors,
                view: self.view(s, state),
                edge: glass::edge(self.ambient.time),
                ms: (tick * 1000.0 / FPS) as u64,
            };
            // Diagnostics opens with the Trust pages.
            let _ = self.telemetry.show(ui, &frame);
            return;
        }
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
        // Temporary, until the Service and Splash screens exist.
        let line = match s.link {
            Link::Ready => return,
            Link::Connecting => "waiting for the service".into(),
            Link::NeedsUpdate { service_protocol } => {
                format!("the service speaks protocol {service_protocol}")
            }
        };
        let at = pos2(96.0, 100.0);
        let font = FontId::monospace(11.0);
        text(
            &p,
            at,
            Align2::LEFT_TOP,
            &line,
            font,
            self.colors.text2,
            0.0,
        );
    }

    /// Sends a changed Config: the service takes exactly the next version.
    fn save(&mut self, s: &Snapshot, mut config: Config) {
        config.version = config.version.max(s.status.config_version) + 1;
        self.client.send(Cmd::SetConfig(config));
    }

    /// "Use": a running tunnel is moved by the service; at rest the choice is
    /// only saved.
    fn choose(&mut self, s: &Snapshot, server_id: String) {
        if s.status.phase() == Phase::Idle {
            let mut config = s.config.clone();
            config.chosen_server_id = server_id;
            self.save(s, config);
        } else {
            self.client.send(Cmd::MoveTo(ServerRef { server_id }));
        }
    }

    /// What a button asks: a command for the service, or another page.
    fn perform(&mut self, s: &Snapshot, act: Do) {
        let server = |server_id| ServerRef { server_id };
        let cmd = match act {
            Do::Connect => Cmd::Connect(Empty {}),
            Do::Disconnect => Cmd::Disconnect(Empty {}),
            Do::Cancel => Cmd::Cancel(Empty {}),
            Do::RetryNow => Cmd::RetryNow(Empty {}),
            Do::Release => Cmd::Release(Empty {}),
            Do::SwitchNow => Cmd::SwitchNow(Empty {}),
            Do::MoveTo(id) => Cmd::MoveTo(server(id)),
            Do::TryServer(id) => Cmd::TryServer(server(id)),
            Do::TurnOnAutoReconnect => {
                let mut config = s.config.clone();
                config.settings.get_or_insert_default().auto_reconnect = true;
                return self.save(s, config);
            }
            Do::OpenServers => return self.shell.page = Page::Servers,
            Do::OpenTelemetry => return self.shell.page = Page::Telemetry,
            Do::OpenSettings => return self.shell.page = Page::Settings,
        };
        self.client.send(cmd);
    }

    fn model(&self, s: &Snapshot) -> Model {
        let state = UiState::project(&s.status, !s.config.servers.is_empty());
        let view = self.view(s, state);
        let settings = s.config.settings.clone().unwrap_or_default();
        Model {
            state,
            code: view.active().map_or_else(|| "—".into(), |s| s.id.clone()),
            meta: meta(&view),
            servers: s.config.servers.len(),
            armed: u8::from(settings.kill_switch) + u8::from(settings.auto_reconnect),
        }
    }
}

/// The note after the server code (board: sideMeta).
fn meta(view: &HomeView) -> String {
    use UiState::*;
    let lang = view.lang;
    let st = &view.snapshot.status;
    match view.state {
        Connected | CheckingNetwork | OnBackup | Verifying => clock(view.elapsed().unwrap_or(0)),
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
        if self.reconnect && snapshot.status.phase() == Phase::Idle {
            self.reconnect = false;
            self.client.send(Cmd::Connect(Empty {}));
        }

        let tick = self.background(ui);
        self.page(ui, &snapshot, model.state, tick);
        let action = self.shell.ui(ui, self.colors, self.lang, &model);
        // A question covers the chrome too.
        if self.shell.page == Page::Home
            && let Some(act) = self.home.overlay(ui, self.colors, self.lang)
        {
            self.perform(&snapshot, act);
        }
        match action {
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
            && ctx.input(|i| i.time)
                > std::env::var("CHARON_SHOT_AT")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1.5)
        {
            shot_after_frames(&ctx, path.clone());
        }
    }
}
