//! The desktop window: the service client, the chrome, the current page and
//! the window's own settings.
//!
//! For tests by eye: `CHARON_PIPE=<name>` (the fake core's is
//! `\\.\pipe\charon-fake`), `CHARON_LANG=en|id|zh`, `CHARON_THEME=light`, and for
//! screenshots `CHARON_SHOT=<file>` (after `CHARON_SHOT_AT` seconds),
//! `CHARON_PAGE=servers|..`, `CHARON_SIDEBAR=1`, `CHARON_TRAY=1` (tray and
//! notifications against the fake core).

use crate::client::{Client, Link, Snapshot};
use crate::home::{Frame, Home};
use crate::home_view::{Do, HomeView, clock};
use crate::prefs::{Prefs, ThemeChoice};
use crate::quit_dialog::{self, Choice};
use crate::servers::{self, Servers};
use crate::service::{self, Busy, Service};
use crate::settings::{self, LocationStatus, Machine, Settings, SubPage};
use crate::setup::{self, Setup};
use crate::setup_view::Step;
use crate::shell::{Action, Model, Page, Shell, rect, text};
use crate::splash::{self, Splash};
use crate::split::{self, Split};
use crate::telemetry::{self, Telemetry};
use crate::theme::{Colors, DARK, LIGHT};
use crate::toast_view;
use crate::tr::Lang;
use crate::tray::Tray;
use crate::tray_view::{self, Command};
use crate::ui_state::UiState;
use crate::undo_toast::{self, Press, Toast};
use crate::updates::{self, Updates};
use crate::updates_view::{self, Sent};
use crate::window::{self, Instance, Toasts};
use crate::{fonts, glass, paint, shot_after_frames, system, trust};
use charon_core::proto::{
    ApplyUpdate, ApplyWhen, Config, Empty, Phase, ServerRef, Settings as Rules, UpdateKind,
    UpdateStage, command::Kind as Cmd,
};
use charon_service::pipe::{Conn, win};
use eframe::egui::{self, Align2, Stroke, StrokeKind};
use jiff::tz::TimeZone;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The one animation clock: 8 frames a second, the pace of the pixel art.
const RELEASES: &str = "https://github.com/hidnira-lab/charon/releases";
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
    settings: Settings,
    prefs: Prefs,
    machine: Machine,
    /// The theme last told to egui.
    theme: Option<ThemeChoice>,
    locating: Option<Receiver<system::Located>>,
    restart: Option<Receiver<()>>,
    /// The page lying over Settings or Telemetry.
    sub: Option<SubPage>,
    updates: Updates,
    /// The parts of the diagnostics report that are ticked.
    parts: [bool; 7],
    licence: Option<usize>,
    os: Option<String>,
    /// Until when "Copied" shows.
    copied_until: f64,
    choosing: Option<Receiver<system::Chosen>>,
    installing: Option<Receiver<system::Elevated>>,
    /// Over everything while the window starts.
    splash: Option<Splash>,
    /// The first run, in place of the pages.
    setup: Option<Setup>,
    /// A screenshot run asked for this step of it.
    setup_asked: Option<Step>,
    service: Service,
    /// How tall the Service screen's column was, to centre it.
    service_height: f32,
    starting: Option<Receiver<bool>>,
    repairing: Option<Receiver<system::Elevated>>,
    /// "Install" was pressed and the service has not handed over the file yet.
    install_wanted: bool,
    /// Connect again as soon as the disconnect asked for is done.
    reconnect: bool,
    zone: TimeZone,
    shot: Option<String>,
    hwnd: usize,
    /// `None` without a tray: closing then quits, and hiding minimizes.
    tray: Option<Tray>,
    toasts: Option<Toasts>,
    /// The try the retry notification shows, while it is up.
    retry_toast: Option<u32>,
    /// The "still connected" question is open.
    asking_quit: bool,
    /// Quit once the disconnect asked for is done, or at this time.
    quit_by: Option<Instant>,
    quitting: bool,
    /// The bar at the bottom: what was just done to the servers.
    toast: Option<Toast>,
    /// The page on screen and since when, for it to fade in.
    shown: ((Page, Option<SubPage>), f64),
}

fn now_time() -> glass::Time {
    glass::Time::of_hour(jiff::ZonedDateTime::now().hour())
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, instance: Option<Instance>) -> Self {
        fonts::install(&cc.egui_ctx);
        let hwnd = window_handle(cc);
        round_corners(hwnd);
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let mut prefs = Prefs::load();
        if env("CHARON_THEME") == "light" {
            prefs.theme = ThemeChoice::Light;
        }
        // The first frame puts the theme of the settings in place.
        let colors = &DARK;
        // A fake core or a screenshot run does not ask Windows where it is.
        let real = is_real();
        let machine = Machine {
            at_sign_in: system::starts_at_sign_in(),
            system_language: system::system_language(),
            ..Machine::default()
        };
        let lang = match env("CHARON_LANG") {
            code if code.is_empty() => system::language(prefs.language),
            code => Lang::from_code(&code),
        };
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
        if let Some(instance) = instance {
            instance.watch(hwnd, cc.egui_ctx.clone());
        }
        // A run against a fake core keeps to itself unless asked.
        let present = real || env("CHARON_TRAY") == "1";
        let tray = present.then(|| Tray::new(&cc.egui_ctx, hwnd)).flatten();
        let toasts = present.then(|| Toasts::new(&cc.egui_ctx, hwnd));
        let mut home = Home::new();
        home.prefs = prefs.clone();
        let mut app = Self {
            client,
            lang,
            colors,
            ambient: glass::Ambient::new(&cc.egui_ctx, now_time(), colors.light),
            shell: Shell {
                page,
                open: env("CHARON_SIDEBAR") == "1",
                ..Shell::default()
            },
            home,
            split: Split::default(),
            servers: Servers::default(),
            telemetry: Telemetry::default(),
            settings: Settings::default(),
            prefs,
            machine,
            theme: None,
            locating: None,
            restart: None,
            sub: match std::env::var("CHARON_PAGE").as_deref() {
                Ok("updates") => Some(SubPage::Updates),
                Ok("privacy") => Some(SubPage::Privacy),
                Ok("licences") => Some(SubPage::Licences),
                Ok("diagnostics") => Some(SubPage::Diagnostics),
                _ => None,
            },
            updates: Updates::default(),
            parts: trust::DEFAULT_PARTS,
            licence: Some(0),
            os: None,
            copied_until: 0.0,
            choosing: None,
            installing: None,
            splash: (real || env("CHARON_PAGE") == "splash").then(Splash::default),
            setup: None,
            setup_asked: match env("CHARON_PAGE").as_str() {
                "setup" => Some(Step::Welcome),
                "setup-server" => Some(Step::Server),
                "setup-safety" => Some(Step::Safety),
                "setup-yours" => Some(Step::Yours),
                "setup-connect" => Some(Step::Connect),
                _ => None,
            },
            service: Service::default(),
            service_height: 0.0,
            starting: None,
            repairing: None,
            install_wanted: false,
            reconnect: false,
            zone: TimeZone::system(),
            shot: std::env::var("CHARON_SHOT").ok(),
            hwnd,
            tray,
            toasts,
            retry_toast: None,
            asking_quit: env("CHARON_PAGE") == "quit",
            quit_by: None,
            quitting: false,
            toast: None,
            shown: ((Page::Home, None), f64::MIN),
        };
        if real && app.prefs.detect_city {
            app.locate(&cc.egui_ctx);
        }
        app
    }

    fn locate(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.machine.location = LocationStatus::Looking;
        self.locating = Some(system::locate(move || ctx.request_repaint()));
    }

    /// Takes in what Windows and the settings have changed since the last frame.
    fn sync(&mut self, ctx: &egui::Context) {
        if self.theme != Some(self.prefs.theme) {
            self.theme = Some(self.prefs.theme);
            ctx.set_theme(match self.prefs.theme {
                ThemeChoice::System => egui::ThemePreference::System,
                ThemeChoice::Dark => egui::ThemePreference::Dark,
                ThemeChoice::Light => egui::ThemePreference::Light,
            });
        }
        // "Reduce effects" stops egui's own motion, and the drawer and pills
        // that follow it.
        let motion = if self.prefs.reduce_effects {
            0.0
        } else {
            1.0 / 12.0
        };
        if ctx.global_style().animation_time != motion {
            ctx.all_styles_mut(|s| s.animation_time = motion);
        }
        let light = ctx.theme() == egui::Theme::Light;
        if light != self.colors.light {
            self.colors = if light { &LIGHT } else { &DARK };
            self.ambient = glass::Ambient::new(ctx, now_time(), light);
        }
        self.machine.system_dark = !light;
        if let Some(found) = self.locating.as_ref().and_then(|r| r.try_recv().ok()) {
            self.locating = None;
            self.machine.location = match found {
                Ok((city, country)) => {
                    let mut next = self.prefs.clone();
                    next.city = city;
                    next.country_code = country;
                    self.keep(ctx, next);
                    LocationStatus::Found
                }
                Err(system::Position::Denied) => LocationStatus::Denied,
                Err(_) => LocationStatus::Unavailable,
            };
        }
        if self.restart.as_ref().is_some_and(|r| r.try_recv().is_ok()) {
            self.restart = None;
        }
        self.machine.restarting = self.restart.is_some();
    }

    /// The update file being chosen and the installer being run.
    fn follow_updates(&mut self, ctx: &egui::Context, s: &Snapshot) {
        if let Some(chosen) = self.choosing.as_ref().and_then(|r| r.try_recv().ok()) {
            self.choosing = None;
            match chosen {
                system::Chosen::Nothing => {}
                system::Chosen::Unusable => self.updates.sent = Sent::Unusable,
                system::Chosen::File(data) => self.upload(&data),
            }
        }
        if self.install_wanted {
            let app = updates_view::state(s, UpdateKind::App);
            if app.stage() == UpdateStage::UpdateApplying && !app.staged_installer.is_empty() {
                self.install_wanted = false;
                let ctx = ctx.clone();
                let wake = move || ctx.request_repaint();
                self.installing = Some(system::install(app.staged_installer, wake));
            } else if s.error.is_some() {
                self.install_wanted = false;
            }
        }
        if let Some(end) = self.installing.as_ref().and_then(|r| r.try_recv().ok()) {
            self.installing = None;
            let (stage, key) = match end {
                system::Elevated::Done => (UpdateStage::UpdateUpdated, ""),
                system::Elevated::Declined => (UpdateStage::UpdateReady, ""),
                system::Elevated::Failed => (UpdateStage::UpdateCannotCheck, "error.update.failed"),
            };
            self.client.set_app_stage(stage, key);
            ctx.request_repaint();
        }
    }

    fn upload(&mut self, data: &[u8]) {
        let Some(kind) = updates_view::bundle_kind(data) else {
            self.updates.sent = Sent::Unusable;
            return;
        };
        self.updates.sent = Sent::To(kind, data.len() as u64);
        for cmd in updates_view::chunks(kind, data) {
            self.client.send(cmd);
        }
    }

    fn sub_page(&mut self, ui: &mut egui::Ui, s: &Snapshot, sub: SubPage, tick: f64) {
        let c = self.colors;
        let ctx = ui.ctx().clone();
        let act = match sub {
            SubPage::Updates if s.link == Link::Ready => return self.updates_page(ui, s, tick),
            SubPage::Updates => return,
            SubPage::Privacy => trust::privacy(ui, c, self.lang),
            SubPage::Licences => trust::licences(ui, c, self.lang, &mut self.licence),
            SubPage::Diagnostics => {
                let os = self.os.get_or_insert_with(system::os_name);
                let facts = trust::Diagnostics {
                    snapshot: s,
                    os,
                    zone: &self.zone,
                };
                trust::diagnostics(ui, c, self.lang, &facts, &mut self.parts)
            }
        };
        match act {
            Some(trust::Act::Back) => self.sub = None,
            Some(trust::Act::Url(url)) => system::open_url(url),
            Some(trust::Act::Copied) => {
                self.sub = None;
                self.copied_until = ctx.input(|i| i.time) + 2.0;
            }
            None => {}
        }
    }

    fn updates_page(&mut self, ui: &mut egui::Ui, s: &Snapshot, tick: f64) {
        let ctx = ui.ctx().clone();
        let frame = updates::Frame {
            c: self.colors,
            lang: self.lang,
            snapshot: s,
            edge: glass::edge(self.ambient.time),
            ms: (tick * 1000.0 / FPS) as u64,
        };
        match self.updates.show(ui, &frame) {
            Some(updates::Act::Back) => self.sub = None,
            Some(updates::Act::Send(cmd)) => {
                self.client.send(cmd);
            }
            Some(updates::Act::Save(config)) => self.save(s, *config),
            Some(updates::Act::Install) if self.installing.is_none() => {
                self.install_wanted = self.client.send(Cmd::ApplyUpdate(ApplyUpdate {
                    kind: UpdateKind::App as i32,
                    when: ApplyWhen::ApplyNow as i32,
                }));
            }
            Some(updates::Act::ChooseFile) if self.choosing.is_none() => {
                let wake = move || ctx.request_repaint();
                self.choosing = Some(system::choose_file(wake));
            }
            Some(updates::Act::Releases) => system::open_url(RELEASES),
            Some(updates::Act::EditServers) => {
                self.sub = None;
                self.shell.page = Page::Servers;
            }
            Some(updates::Act::Install | updates::Act::ChooseFile) | None => {}
        }
    }

    /// Saves changed settings and applies them.
    fn keep(&mut self, ctx: &egui::Context, next: Prefs) {
        let detect = next.detect_city && !self.prefs.detect_city;
        if next.language != self.prefs.language {
            self.lang = system::language(next.language);
        }
        next.save();
        self.home.prefs = next.clone();
        self.prefs = next;
        if detect {
            self.locate(ctx);
        } else if !self.prefs.detect_city {
            self.locating = None;
        }
    }

    /// Back to a fresh start: the service's settings and servers, then the window's.
    fn erase(&mut self, s: &Snapshot) {
        if s.status.phase() != Phase::Idle {
            self.client.send(Cmd::Disconnect(Empty {}));
        }
        let fresh = Config {
            version: s.config.version,
            settings: Some(Rules {
                auto_reconnect: true,
                allow_local_network: true,
                ..Rules::default()
            }),
            ..Config::default()
        };
        self.save(s, fresh);
        self.toast = Some(Toast::new(self.lang.toast_erased()));
        self.prefs.erase();
        self.home.prefs = self.prefs.clone();
        self.setup = None;
        self.settings = Settings::default();
        self.lang = system::language(self.prefs.language);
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
        let still = self.prefs.reduce_effects;
        let fps = if still { 1.0 } else { FPS };
        let tick = (now * fps).floor();
        // egui does not know of a window hidden with Win32 calls.
        if focused && !minimized && window::visible(self.hwnd) {
            let next = (tick + 1.0) / fps - now;
            ctx.request_repaint_after(Duration::from_secs_f64(next.max(0.001)));
        }
        let screen = rect(0.0, 0.0, glass::CANVAS.x, glass::CANVAS.y);
        glass::paint(
            ui.painter(),
            &self.ambient,
            egui::emath::RectTransform::identity(screen),
            &[],
            false,
            glass::breath((!still).then_some(tick / FPS)),
        );
        if still { 0.0 } else { tick }
    }

    fn splash_page(&mut self, ui: &mut egui::Ui, s: &Snapshot) {
        let ready = s.link == Link::Ready;
        let hour = self.zone.to_datetime(jiff::Timestamp::now()).hour();
        let frame = splash::Frame {
            c: self.colors,
            lang: self.lang,
            settled: s.tried || s.link != Link::Connecting,
            answered: ready,
            servers: ready.then_some(s.config.servers.len()),
            first_run: !self.prefs.setup_done && ready && s.config.servers.is_empty(),
            hour,
            reduce: self.prefs.reduce_effects,
        };
        let Some(splash) = &mut self.splash else {
            return;
        };
        match splash.show(ui, &frame) {
            Some(splash::Act::Retry) => self.client.retry_now(),
            Some(splash::Act::OpenFolder) => system::open_data_folder(),
            Some(splash::Act::Quit) => {
                let ctx = ui.ctx().clone();
                self.quit(&ctx);
            }
            None => {}
        }
    }

    /// What the window is doing about a service it cannot use.
    fn follow_service(&mut self, ctx: &egui::Context, s: &Snapshot) {
        let now = ctx.input(|i| i.time);
        if let Some(started) = self.starting.as_ref().and_then(|r| r.try_recv().ok()) {
            self.starting = None;
            if started {
                self.service.launched(now);
            } else {
                self.service.gave_up(true);
            }
        }
        if let Some(end) = self.repairing.as_ref().and_then(|r| r.try_recv().ok()) {
            self.repairing = None;
            match end {
                system::Elevated::Done => self.service.launched(now),
                system::Elevated::Declined => self.service.gave_up(false),
                system::Elevated::Failed => self.service.gave_up(true),
            }
        }
        if s.tried || s.link != Link::Connecting {
            self.service.follow(s.link, now);
        }
        if self.service.awaiting.is_some() {
            self.client.retry_now();
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn service_page(&mut self, ui: &mut egui::Ui, s: &Snapshot, tick: f64) {
        // Nothing to say before the first try has ended.
        if !s.tried && s.link == Link::Connecting && self.service.busy == Busy::Nothing {
            return;
        }
        let Some(kind) = self.service.kind(s.link) else {
            return;
        };
        let ids = [&s.status.active_server_id, &s.status.chosen_server_id];
        let frame = service::Frame {
            c: self.colors,
            lang: self.lang,
            server: ids.into_iter().find(|i| !i.is_empty()).map(String::as_str),
            ms: (tick * 1000.0 / FPS) as u64,
        };
        let ctx = ui.ctx().clone();
        let wake = move || ctx.request_repaint();
        match service::show(ui, &frame, kind, &mut self.service_height) {
            Some(service::Act::Start) => {
                self.service.busy = Busy::Starting;
                self.starting = Some(system::start_service(wake));
            }
            Some(service::Act::Repair) => {
                self.service.busy = Busy::Repairing;
                self.repairing = Some(system::repair_service(wake));
            }
            Some(service::Act::OpenGuide) => {
                system::open_url(&settings::guide(self.lang, "b10-troubleshooting.md"));
            }
            Some(service::Act::Update) => system::open_url(RELEASES),
            Some(service::Act::OpenCharon) => self.service.recovered = None,
            Some(service::Act::ReleaseTool) => system::open_release_tool(),
            None => {}
        }
    }

    /// The first run starts by itself when nothing says it was done and the
    /// service has answered with no server.
    fn follow_setup(&mut self, ctx: &egui::Context, s: &Snapshot) {
        // The Config is there once it is as new as the service says.
        let loaded = s.link == Link::Ready && s.config.version >= s.status.config_version;
        if self.setup.is_some() || !loaded {
            return;
        }
        let config = &s.config;
        let at_sign_in = self.machine.at_sign_in;
        if let Some(step) = self.setup_asked.take() {
            self.setup = Some(Setup::new(config, at_sign_in).at(step));
        } else if !self.prefs.setup_done {
            if config.servers.is_empty() {
                self.setup = Some(Setup::new(config, at_sign_in));
            } else {
                let mut next = self.prefs.clone();
                next.setup_done = true;
                self.keep(ctx, next);
            }
        }
    }

    fn setup_page(&mut self, ui: &mut egui::Ui, s: &Snapshot, tick: f64) {
        let ctx = ui.ctx().clone();
        let hour = self.zone.to_datetime(jiff::Timestamp::now()).hour();
        let frame = setup::Frame {
            c: self.colors,
            lang: self.lang,
            snapshot: s,
            edge: glass::edge(self.ambient.time),
            time: self.ambient.time,
            day: (6..18).contains(&hour),
            ms: (tick * 1000.0 / FPS) as u64,
            still: self.prefs.reduce_effects,
        };
        let Some(mut flow) = self.setup.take() else {
            return;
        };
        match flow.show(ui, &frame) {
            Some(setup::Act::Apply { connect }) => {
                let config = flow.apply(&s.config);
                self.save(s, config);
                if flow.boot() != self.machine.at_sign_in
                    && system::set_start_at_sign_in(flow.boot())
                {
                    self.machine.at_sign_in = flow.boot();
                }
                let next = flow.prefs(&self.prefs);
                self.keep(&ctx, next);
                if !connect {
                    return self.end_setup(&ctx);
                }
                if self.client.send(Cmd::Connect(Empty {})) {
                    flow.verifying(s, ctx.input(|i| i.time));
                }
            }
            Some(setup::Act::Cancel) => {
                self.client.send(Cmd::Cancel(Empty {}));
            }
            Some(setup::Act::Done) => return self.end_setup(&ctx),
            Some(setup::Act::Url(url)) => system::open_url(&url),
            None => {}
        }
        self.setup = Some(flow);
    }

    fn end_setup(&mut self, ctx: &egui::Context) {
        let mut next = self.prefs.clone();
        next.setup_done = true;
        self.keep(ctx, next);
        self.shell.page = Page::Home;
        ctx.request_repaint();
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn hide(&self, ctx: &egui::Context) {
        if self.tray.is_some() {
            window::hide(self.hwnd);
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Closing: at rest Charon just quits. While a session runs it asks, since
    /// the tunnel lives in the service and goes on.
    fn request_close(&mut self, ctx: &egui::Context, s: &Snapshot) {
        if asks_before_quit(s) {
            // The question needs a window, also when this came from the tray.
            window::show(self.hwnd);
            self.asking_quit = true;
            ctx.request_repaint();
        } else {
            self.quit(ctx);
        }
    }

    fn answer_quit(&mut self, ctx: &egui::Context, choice: Choice) {
        self.asking_quit = false;
        match choice {
            Choice::HideToTray => self.hide(ctx),
            Choice::QuitWindow => self.quit(ctx),
            Choice::DisconnectAndQuit => {
                self.client.send(Cmd::Disconnect(Empty {}));
                // The command goes out on another thread: leave when the
                // service says it is done.
                let patience = Duration::from_secs(5);
                self.quit_by = Some(Instant::now() + patience);
                ctx.request_repaint_after(patience);
            }
            Choice::Cancel => {}
        }
    }

    /// The notifications for what happened while nobody was looking.
    fn follow_toasts(&mut self, s: &Snapshot, state: UiState) {
        let notices = self.client.take_notices();
        if self.toasts.is_none() {
            return;
        }
        let looking = window::in_front(self.hwnd);
        let view = self.view(s, state);
        let told: Vec<_> = notices
            .iter()
            .filter(|_| !looking)
            .filter_map(|n| toast_view::for_notice(&view, n))
            .collect();
        let retry = toast_view::reconnecting(&view);
        let attempt = s.status.attempt;
        let Some(toasts) = &self.toasts else { return };
        for spec in &told {
            toasts.show(spec, false);
        }
        // The notification of a retry comes with it and goes when it ends.
        match retry {
            Some(spec) => {
                if !looking && self.retry_toast != Some(attempt) {
                    toasts.show(&spec, self.retry_toast.is_some());
                    self.retry_toast = Some(attempt);
                }
            }
            None => {
                if self.retry_toast.take().is_some() {
                    toasts.remove(toast_view::Kind::Reconnecting);
                }
            }
        }
    }

    fn follow_toast_buttons(&mut self, ctx: &egui::Context) {
        let pressed = self
            .toasts
            .as_ref()
            .map(Toasts::pressed)
            .unwrap_or_default();
        for act in pressed {
            use toast_view::Act;
            let cmd = match act {
                Act::SwitchNow => Cmd::SwitchNow(Empty {}),
                Act::Stop => Cmd::Disconnect(Empty {}),
                Act::Try(server_id) => Cmd::TryServer(ServerRef { server_id }),
                Act::RetryNow => Cmd::RetryNow(Empty {}),
                Act::Release => Cmd::Release(Empty {}),
                Act::Connect => Cmd::Connect(Empty {}),
                // The window already came up.
                Act::Open | Act::Dismiss => continue,
                Act::SeeUsage => {
                    self.shell.page = Page::Telemetry;
                    self.sub = None;
                    ctx.request_repaint();
                    continue;
                }
            };
            self.client.send(cmd);
        }
    }

    /// Shows the state on the tray and runs what was picked there.
    fn follow_tray(&mut self, ctx: &egui::Context, s: &Snapshot, state: UiState) {
        if self.tray.is_none() {
            return;
        }
        let model = if s.link == Link::Ready {
            tray_view::model(&self.view(s, state))
        } else {
            tray_view::unreachable(self.lang)
        };
        let light = !self.machine.system_dark;
        let Some(tray) = &mut self.tray else { return };
        let picked = tray.picked();
        tray.update(model, light);
        for command in picked {
            let cmd = match command {
                Command::Connect => Cmd::Connect(Empty {}),
                Command::Disconnect => Cmd::Disconnect(Empty {}),
                Command::Cancel => Cmd::Cancel(Empty {}),
                Command::RetryNow => Cmd::RetryNow(Empty {}),
                Command::SwitchNow => Cmd::SwitchNow(Empty {}),
                Command::Release => Cmd::Release(Empty {}),
                Command::Open => {
                    window::show(self.hwnd);
                    ctx.request_repaint();
                    continue;
                }
                Command::CopyEgress => {
                    ctx.copy_text(s.status.egress_address.clone());
                    continue;
                }
                Command::Select(server_id) => {
                    self.choose(s, server_id);
                    continue;
                }
                Command::KillSwitch | Command::AutoReconnect => {
                    let mut config = s.config.clone();
                    let rules = config.settings.get_or_insert_default();
                    if command == Command::KillSwitch {
                        rules.kill_switch = !rules.kill_switch;
                    } else {
                        rules.auto_reconnect = !rules.auto_reconnect;
                    }
                    self.save(s, config);
                    continue;
                }
                Command::Quit => {
                    self.request_close(ctx, s);
                    continue;
                }
            };
            self.client.send(cmd);
        }
    }

    /// How far the page has faded in, in 240 ms after another one was picked.
    fn page_fade(&mut self, ctx: &egui::Context) -> f32 {
        let now = ctx.input(|i| i.time);
        let here = (self.shell.page, self.sub);
        if self.shown.0 != here {
            // The first page of the window is simply there.
            let first = self.shown.1 == f64::MIN && here == (Page::Home, None);
            self.shown = (here, if first { f64::MIN } else { now });
        }
        let t = ((now - self.shown.1) / 0.24).clamp(0.0, 1.0) as f32;
        if self.prefs.reduce_effects || t >= 1.0 {
            return 1.0;
        }
        ctx.request_repaint();
        1.0 - (1.0 - t).powi(3)
    }

    fn copied_note(&self, ui: &egui::Ui) {
        let c = self.colors;
        let words = self.lang.trust_diag_copied();
        let p = ui.painter();
        let w = paint::pill_width(p, words, paint::bold(12.0), 18.0);
        let r = rect(548.0 - w / 2.0, 708.0, w, 36.0);
        p.rect_filled(r, 18.0, c.text);
        let anchor = Align2::CENTER_CENTER;
        let font = paint::bold(12.0);
        text(p, r.center(), anchor, words, font, c.bg, 0.0);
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
        if let Some(sub) = self.sub {
            return self.sub_page(ui, s, sub, tick);
        }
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
                Some(servers::Act::Save(config)) => {
                    let up = s.status.phase() == Phase::Up;
                    let carrying = up.then_some(s.status.active_server_id.as_str());
                    let told = undo_toast::of_change(self.lang, &s.config, &config, carrying);
                    self.save(s, config);
                    self.toast = told;
                }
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
            if let Some(telemetry::Act::Diagnostics) = self.telemetry.show(ui, &frame) {
                self.sub = Some(SubPage::Diagnostics);
            }
            return;
        }
        if self.shell.page == Page::Settings && s.link == Link::Ready {
            let frame = settings::Frame {
                c: self.colors,
                view: self.view(s, state),
                edge: glass::edge(self.ambient.time),
                prefs: &self.prefs,
                machine: self.machine,
            };
            let ctx = ui.ctx().clone();
            match self.settings.show(ui, &frame) {
                Some(settings::Act::Save(config)) => self.save(s, *config),
                Some(settings::Act::Prefs(prefs)) => self.keep(&ctx, *prefs),
                Some(settings::Act::LaunchAtStartup(on)) => {
                    if system::set_start_at_sign_in(on) {
                        self.machine.at_sign_in = on;
                    }
                }
                Some(settings::Act::RestartService) => {
                    let wake = move || ctx.request_repaint();
                    self.restart = Some(system::restart_service(wake));
                }
                Some(settings::Act::Erase) => self.erase(s),
                Some(settings::Act::Url(url)) => system::open_url(&url),
                Some(settings::Act::Open(sub)) => self.sub = Some(sub),
                None => {}
            }
        }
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
            // Home opens its sheet itself.
            Do::ChooseServer => return,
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
            animate: false,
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

/// A run against the installed service, not a test by eye against the fake core.
pub(crate) fn is_real() -> bool {
    ["CHARON_PIPE", "CHARON_SHOT"]
        .iter()
        .all(|name| std::env::var(name).map_or(true, |v| v.is_empty()))
}

fn asks_before_quit(s: &Snapshot) -> bool {
    let state = UiState::project(&s.status, !s.config.servers.is_empty());
    s.link == Link::Ready && tray_view::session_runs(state)
}

fn window_handle(cc: &eframe::CreationContext<'_>) -> usize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
        _ => 0,
    }
}

/// Windows 11 does not round a window without a frame unless asked.
fn round_corners(hwnd: usize) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    let preference = DWMWCP_ROUND;
    // SAFETY: a live window of this process (or none, which fails) and a value
    // of the stated size.
    unsafe {
        DwmSetWindowAttribute(
            hwnd as _,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const preference).cast(),
            size_of_val(&preference) as u32,
        );
    }
}

impl eframe::App for App {
    /// Runs before every frame, and instead of one while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.sync(ctx);
        let snapshot = self.client.snapshot();
        self.follow_updates(ctx, &snapshot);
        self.follow_service(ctx, &snapshot);
        self.follow_setup(ctx, &snapshot);
        if self.reconnect && snapshot.status.phase() == Phase::Idle {
            self.reconnect = false;
            self.client.send(Cmd::Connect(Empty {}));
        }
        let state = UiState::project(&snapshot.status, !snapshot.config.servers.is_empty());
        self.follow_toasts(&snapshot, state);
        self.follow_toast_buttons(ctx);
        self.follow_tray(ctx, &snapshot, state);
        if let Some(by) = self.quit_by
            && (snapshot.status.phase() == Phase::Idle || Instant::now() >= by)
        {
            self.quit_by = None;
            self.quit(ctx);
        }
        // Alt+F4 and the taskbar close the window the same way the cross does.
        // An installer this window started must get its way, or it cannot
        // replace the program; so must a screenshot run.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.installing.is_none() && self.shot.is_none() && asks_before_quit(&snapshot) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.request_close(ctx, &snapshot);
            } else {
                self.quitting = true;
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        // Dropping the icon takes it off the taskbar.
        self.tray = None;
        if let Some(toasts) = &self.toasts {
            toasts.clear();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let snapshot = self.client.snapshot();
        let mut model = self.model(&snapshot);
        let looked_at = ctx.input(|i| {
            i.viewport().focused.unwrap_or(true) && !i.viewport().minimized.unwrap_or(false)
        });
        model.animate = looked_at && !self.prefs.reduce_effects && window::visible(self.hwnd);
        let still = self.prefs.reduce_effects;
        let pressed = undo_toast::show(&ctx, self.colors.light, self.lang, still, &mut self.toast);
        if let Some(Press::Undo(removed)) = pressed
            && let Some(config) = removed.restore(snapshot.config.clone())
        {
            self.save(&snapshot, config);
        }

        let tick = self.background(ui);
        let now = ctx.input(|i| i.time);
        let still = self.prefs.reduce_effects;
        let alpha = self.splash.as_ref().and_then(|s| s.alpha(now, still));
        if alpha.is_none() {
            self.splash = None;
        }
        let covered = self.splash.as_ref().is_some_and(|s| !s.fading(now));
        let action = if covered {
            self.splash_page(ui, &snapshot);
            self.shell.title_bar(ui, self.colors, self.lang)
        } else {
            let usable = snapshot.link == Link::Ready && self.service.recovered.is_none();
            let action = if usable && self.setup.is_some() {
                self.setup_page(ui, &snapshot, tick);
                let action = self.shell.title_bar(ui, self.colors, self.lang);
                setup::title_tag(ui, self.colors, self.lang);
                action
            } else if usable {
                let fade = self.page_fade(&ctx);
                ui.scope(|ui| {
                    ui.multiply_opacity(fade);
                    self.page(ui, &snapshot, model.state, tick);
                });
                if ctx.input(|i| i.time) < self.copied_until {
                    self.copied_note(ui);
                }
                let action = self.shell.ui(ui, self.colors, self.lang, &model);
                if std::mem::take(&mut self.shell.tabbed) && self.sub.take().is_some() {
                    ctx.request_repaint();
                }
                // A question covers the chrome too.
                let state = UiState::project(&snapshot.status, !snapshot.config.servers.is_empty());
                let view = self.view(&snapshot, state);
                if self.shell.page == Page::Home
                    && let Some(act) = self.home.overlay(ui, self.colors, &view)
                {
                    self.perform(&snapshot, act);
                }
                action
            } else {
                self.service_page(ui, &snapshot, tick);
                self.shell.title_bar(ui, self.colors, self.lang)
            };
            if let Some(alpha) = alpha {
                ui.scope(|ui| {
                    ui.multiply_opacity(alpha);
                    self.splash_page(ui, &snapshot);
                });
            }
            action
        };
        if self.asking_quit
            && let Some(choice) = quit_dialog::show(&ctx, self.colors, self.lang)
        {
            self.answer_quit(&ctx, choice);
        }
        match action {
            Some(Action::Drag) => ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag),
            Some(Action::Hide) => self.hide(&ctx),
            Some(Action::Quit) => self.request_close(&ctx, &snapshot),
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
