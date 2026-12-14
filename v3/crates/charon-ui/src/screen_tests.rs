//! Real clicks on the screens: a control is found by its
//! accessible name, and what the screen asks for is checked.

use crate::client::{Link, Logs, Snapshot};
use crate::config_edit;
use crate::home_view::HomeView;
use crate::prefs::{Prefs, ThemeChoice};
use crate::server_sheet::{self, Pick};
use crate::servers::{self, Servers};
use crate::settings::{self, Machine, Settings};
use crate::setup::{self, Setup};
use crate::split::{self, Split};
use crate::telemetry::{self, Telemetry};
use crate::theme::DARK;
use crate::tr::Lang;
use crate::ui_state::UiState;
use crate::updates::{self, Updates};
use crate::{fonts, shell, trust};
use charon_core::proto::{
    ApplyWhen, Config, LogLine, Phase, Server, UpdateKind, UpdateStage, UpdateState,
    command::Kind as Cmd,
};
use eframe::egui::{self, Color32, Event, Key, Modifiers, PointerButton, Pos2, accesskit, pos2};

struct Window<S, A> {
    ctx: egui::Context,
    screen: S,
    show: fn(&mut S, &mut egui::Ui, &Snapshot) -> Option<A>,
    snapshot: Snapshot,
    nodes: Vec<(String, accesskit::Rect)>,
    /// The last text put on the clipboard.
    copied: String,
}

impl<S, A> Window<S, A> {
    fn new(
        screen: S,
        show: fn(&mut S, &mut egui::Ui, &Snapshot) -> Option<A>,
        config: Config,
    ) -> Self {
        let ctx = egui::Context::default();
        fonts::install(&ctx);
        ctx.enable_accesskit();
        let snapshot = Snapshot {
            link: Link::Ready,
            config,
            ..Default::default()
        };
        let mut window = Self {
            ctx,
            screen,
            show,
            snapshot,
            nodes: Vec::new(),
            copied: String::new(),
        };
        window.settle();
        window
    }

    fn frame(&mut self, events: Vec<Event>) -> Option<A> {
        let input = egui::RawInput {
            screen_rect: Some(shell::rect(0.0, 0.0, 1024.0, 768.0)),
            events,
            ..Default::default()
        };
        let mut act = None;
        let mut output = self.ctx.run_ui(input, |ui| {
            act = act
                .take()
                .or((self.show)(&mut self.screen, ui, &self.snapshot));
        });
        if let Some(tree) = output.platform_output.accesskit_update.take() {
            self.nodes = tree
                .nodes
                .iter()
                .filter_map(|(_, n)| Some((n.label()?.to_owned(), n.bounds()?)))
                .collect();
        }
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.copied = text.clone();
            }
        }
        // Nothing paints here, so the font textures are thrown away.
        output.textures_delta.clear();
        act
    }

    /// A dialog takes a few frames to find its size.
    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    /// The middle of the lowest control with this name: a dialog's buttons sit
    /// under the ones that opened it.
    fn find(&self, label: &str) -> Option<Pos2> {
        self.nodes
            .iter()
            .filter(|(name, _)| name == label)
            .max_by(|a, b| a.1.y1.total_cmp(&b.1.y1))
            .map(|(_, r)| pos2((r.x0 + r.x1) as f32 / 2.0, (r.y0 + r.y1) as f32 / 2.0))
    }

    fn click(&mut self, label: &str) -> Option<A> {
        let at = self.find(label).unwrap_or_else(|| panic!("no {label:?}"));
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut act = None;
        for events in [
            vec![Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ] {
            act = act.or(self.frame(events));
        }
        self.settle();
        act
    }

    fn type_in(&mut self, text: &str) {
        self.frame(vec![Event::Paste(text.into())]);
        self.settle();
    }

    fn key(&mut self, key: Key) -> Option<A> {
        let act = self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        self.settle();
        act
    }
}

fn config() -> Config {
    let server = |id: &str, address: &str| Server {
        id: id.into(),
        display_name: id.into(),
        address: address.into(),
        port: 443,
        ..Default::default()
    };
    Config {
        servers: vec![
            server("SRV-01", "203.0.113.1"),
            server("SRV-02", "203.0.113.2"),
        ],
        chosen_server_id: "SRV-01".into(),
        ..Default::default()
    }
}

fn servers_window() -> Window<Servers, servers::Act> {
    let show = |s: &mut Servers, ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = servers::Frame {
            c: &DARK,
            lang: Lang::En,
            snapshot,
            edge: Color32::GRAY,
        };
        s.show(ui, &frame)
    };
    Window::new(Servers::default(), show, config())
}

fn split_window() -> Window<Split, split::Act> {
    let show = |s: &mut Split, ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = split::Frame {
            c: &DARK,
            lang: Lang::En,
            snapshot,
            edge: Color32::GRAY,
        };
        s.show(ui, &frame)
    };
    Window::new(Split::default(), show, config())
}

fn ids(c: &Config) -> Vec<&str> {
    c.servers.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn use_picks_the_server() {
    let mut w = servers_window();
    let Some(servers::Act::Choose(id)) = w.click("Use") else {
        panic!("no choice");
    };
    assert_eq!(id, "SRV-02");
}

#[test]
fn delete_asks_first() {
    let mut w = servers_window();
    assert!(w.click("Delete SRV-02").is_none());
    assert!(w.click("Cancel").is_none());
    assert!(w.find("Cancel").is_none());

    w.click("Delete SRV-02");
    // Enter on the default focus cancels.
    assert!(w.key(Key::Enter).is_none());
    assert!(w.find("Cancel").is_none());

    w.click("Delete SRV-02");
    let Some(servers::Act::Save(next)) = w.click("Delete SRV-02") else {
        panic!("nothing saved");
    };
    assert_eq!(ids(&next), ["SRV-01"]);
}

#[test]
fn the_server_in_use_cannot_be_removed_or_switched_while_up() {
    let mut w = servers_window();
    w.snapshot.status.set_phase(Phase::Up);
    w.snapshot.status.active_server_id = "SRV-01".into();
    w.settle();
    assert!(w.click("Use").is_none());
    w.click("Delete SRV-02");
    assert!(w.find("Cancel").is_none());
}

#[test]
fn a_pasted_link_adds_a_server() {
    let mut w = servers_window();
    w.click("Import vless:// link");
    assert!(w.click("Save server").is_none());
    let link = format!(
        "vless://00000000-0000-4000-8000-000000000001@203.0.113.9:443\
         ?security=reality&pbk={}&sni=example.com&sid=ab12\
         &flow=xtls-rprx-vision&type=tcp#Third",
        "A".repeat(43)
    );
    // The link field took the keyboard when the dialog opened.
    w.click("Cancel");
    w.click("Import vless:// link");
    w.type_in(&link);
    let Some(servers::Act::Save(next)) = w.click("Save server") else {
        panic!("nothing saved");
    };
    assert_eq!(ids(&next), ["SRV-01", "SRV-02", "SRV-03"]);
    assert_eq!(next.servers[2].display_name, "Third");
}

#[test]
fn an_edit_changes_the_name_only() {
    let mut w = servers_window();
    w.click("Edit SRV-02");
    w.type_in(" spare");
    let Some(servers::Act::Save(next)) = w.click("Save changes") else {
        panic!("nothing saved");
    };
    assert_eq!(next.servers[1].address, "203.0.113.2");
    assert!(next.servers[1].display_name.contains("spare"));
}

#[test]
fn a_typed_rule_is_saved_with_enter() {
    let mut w = split_window();
    let field = Lang::En.split_domain_label();
    w.click(field);
    w.type_in("*.example.net");
    let Some(split::Act::Save(next)) = w.key(Key::Enter) else {
        panic!("nothing saved");
    };
    let rules = config_edit::rules(&next);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].value, "example.net");
    assert!(rules[0].include_subdomains);
}

fn telemetry_window() -> Window<Telemetry, telemetry::Act> {
    let show = |s: &mut Telemetry, ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = telemetry::Frame {
            c: &DARK,
            view: HomeView {
                lang: Lang::En,
                snapshot,
                state: UiState::Disconnected,
                now_ms: 0,
                zone: jiff::tz::TimeZone::UTC,
            },
            edge: Color32::GRAY,
            ms: 0,
        };
        s.show(ui, &frame)
    };
    Window::new(Telemetry::default(), show, config())
}

#[test]
fn the_core_log_offers_diagnostics() {
    let mut w = telemetry_window();
    let export = Lang::En.telemetry_export_diagnostics_btn();
    assert!(w.find(export).is_none());
    w.click(Lang::En.telemetry_tab_core());
    assert!(matches!(w.click(export), Some(telemetry::Act::Diagnostics)));
}

#[test]
fn copy_takes_the_lines_of_the_open_log() {
    let mut w = telemetry_window();
    let line = |seq, text: &str| LogLine {
        seq,
        text: text.into(),
        ..Default::default()
    };
    let mut logs = Logs::default();
    logs.access.push_back(line(1, "one"));
    logs.access.push_back(line(2, "two"));
    logs.core.push_back(line(1, "core"));
    w.snapshot.logs = logs.into();
    w.settle();
    w.click(Lang::En.telemetry_copy_btn());
    assert_eq!(w.copied, "one\ntwo");
}

/// The screen, what it was told about itself, and how often Erase was confirmed.
fn settings_window() -> Window<(Settings, Prefs), settings::Act> {
    let show = |s: &mut (Settings, Prefs), ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = settings::Frame {
            c: &DARK,
            view: HomeView {
                lang: Lang::En,
                snapshot,
                state: UiState::Disconnected,
                now_ms: 0,
                zone: jiff::tz::TimeZone::UTC,
            },
            edge: Color32::GRAY,
            prefs: &s.1,
            machine: Machine::default(),
        };
        let act = s.0.show(ui, &frame);
        if let Some(settings::Act::Prefs(next)) = &act {
            s.1 = (**next).clone();
        }
        act
    };
    let mut prefs = Prefs::default();
    prefs.detect_city = false;
    Window::new((Settings::default(), prefs), show, config())
}

#[test]
fn a_failsafe_switch_saves_the_config() {
    let mut w = settings_window();
    let name = Lang::En.settings_kill_switch_title();
    let Some(settings::Act::Save(next)) = w.click(name) else {
        panic!("nothing saved");
    };
    assert!(next.settings.unwrap().kill_switch);
}

#[test]
fn a_custom_resolver_is_saved_once_it_is_an_address() {
    let mut w = settings_window();
    assert!(w.click(Lang::En.settings_dns_custom()).is_none());
    let field = Lang::En.settings_dns_field_label();
    w.settle();
    w.click(field);
    assert!(w.frame(vec![Event::Text("192.0.2".into())]).is_none());
    let Some(settings::Act::Save(next)) = w.frame(vec![Event::Text(".53".into())]) else {
        panic!("nothing saved");
    };
    assert_eq!(next.settings.unwrap().custom_dns, "192.0.2.53");
}

#[test]
fn the_name_on_home_is_kept() {
    let mut w = settings_window();
    w.click(Lang::En.settings_greeting_name_label());
    let Some(settings::Act::Prefs(next)) = w.frame(vec![Event::Text("Sam".into())]) else {
        panic!("nothing kept");
    };
    assert_eq!(next.greeting_name, "Sam");
    assert_eq!(next.theme, ThemeChoice::System);
}

#[test]
fn about_rows_open_their_page() {
    let mut w = settings_window();
    let act = w.click(Lang::En.settings_about_privacy());
    assert!(matches!(
        act,
        Some(settings::Act::Open(settings::SubPage::Privacy))
    ));
}

fn updates_window() -> Window<Updates, updates::Act> {
    let show = |s: &mut Updates, ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = updates::Frame {
            c: &DARK,
            lang: Lang::En,
            snapshot,
            edge: Color32::GRAY,
            ms: 0,
        };
        s.show(ui, &frame)
    };
    Window::new(Updates::default(), show, config())
}

#[test]
fn a_ready_core_is_applied_when_asked() {
    let mut w = updates_window();
    w.snapshot.core_update = Some(UpdateState {
        kind: UpdateKind::Core as i32,
        stage: UpdateStage::UpdateReady as i32,
        new_version: "26.2.2".into(),
        ..Default::default()
    });
    w.settle();
    let name = Lang::En.updates_core_apply_when_disconnect_btn();
    let Some(updates::Act::Send(Cmd::ApplyUpdate(req))) = w.click(name) else {
        panic!("nothing applied");
    };
    assert_eq!(req.kind(), UpdateKind::Core);
    assert_eq!(req.when(), ApplyWhen::Disconnected);
}

#[test]
fn an_update_rule_saves_the_config() {
    let mut w = updates_window();
    let Some(updates::Act::Save(next)) = w.click(Lang::En.upd_rule_check()) else {
        panic!("nothing saved");
    };
    assert!(next.settings.unwrap().update_check_off);
}

#[test]
fn checking_waits_for_the_answer() {
    let mut w = updates_window();
    let name = Lang::En.upd_check_now();
    let sent = w.click(name);
    assert!(matches!(
        sent,
        Some(updates::Act::Send(Cmd::CheckUpdate(_)))
    ));
    w.settle();
    assert!(w.click(name).is_none());
    w.snapshot.answers += 1;
    w.settle();
    assert!(w.click(name).is_some());
}

fn diagnostics_window() -> Window<[bool; 7], trust::Act> {
    let show = |parts: &mut [bool; 7], ui: &mut egui::Ui, snapshot: &Snapshot| {
        let facts = trust::Diagnostics {
            snapshot,
            os: "test os",
            zone: &jiff::tz::TimeZone::UTC,
        };
        trust::diagnostics(ui, &DARK, Lang::En, &facts, parts)
    };
    Window::new(trust::DEFAULT_PARTS, show, config())
}

#[test]
fn the_report_is_copied_without_the_unticked_part() {
    let mut w = diagnostics_window();
    w.click(Lang::En.trust_diag_item_versions());
    w.settle();
    let act = w.click(Lang::En.trust_diag_copy_btn());
    assert!(matches!(act, Some(trust::Act::Copied)));
    assert!(w.copied.contains("test os"));
    assert!(!w.copied.contains("charon "));
}

#[test]
fn a_licence_row_shows_its_links() {
    let mut w: Window<Option<usize>, trust::Act> = Window::new(
        None,
        |open, ui, _| trust::licences(ui, &DARK, Lang::En, open),
        config(),
    );
    let name = Lang::En.trust_lic_full_text();
    assert!(w.find(name).is_none());
    w.click("Xray core");
    w.settle();
    let Some(trust::Act::Url(url)) = w.click(name) else {
        panic!("no link");
    };
    assert!(url.contains("MPL"));
}

fn setup_window() -> Window<Setup, setup::Act> {
    let show = |s: &mut Setup, ui: &mut egui::Ui, snapshot: &Snapshot| {
        let frame = setup::Frame {
            c: &DARK,
            lang: Lang::En,
            snapshot,
            edge: Color32::GRAY,
            time: crate::glass::Time::Day,
            day: true,
            ms: 0,
            still: true,
        };
        s.show(ui, &frame)
    };
    let empty = Config::default();
    Window::new(Setup::new(&empty, false), show, empty)
}

#[test]
fn the_first_run_adds_a_server_and_connects() {
    let en = Lang::En;
    let mut w = setup_window();
    w.click(en.stp_get_started());
    // The link field takes the keyboard by itself.
    let link = format!(
        "vless://00000000-0000-4000-8000-000000000001@203.0.113.9:443\
         ?security=reality&pbk={}&sni=example.com&sid=ab12\
         &flow=xtls-rprx-vision&type=tcp#First",
        "A".repeat(43)
    );
    w.type_in(&link);
    w.click(en.stp_save_server());
    w.click(en.stp_continue());
    w.click(en.stp_continue());
    let act = w.click(en.stp_connect_verify());
    assert!(matches!(act, Some(setup::Act::Apply { connect: true })));
    let saved = w.screen.apply(&w.snapshot.config);
    assert_eq!(ids(&saved), ["SRV-01"]);
    assert_eq!(saved.servers[0].display_name, "First");

    w.screen.verifying(&w.snapshot, 0.0);
    w.settle();
    assert!(w.find(en.stp_cancel()).is_some());
    w.snapshot.status.set_phase(Phase::Up);
    w.settle();
    assert!(matches!(
        w.click(en.stp_open_charon()),
        Some(setup::Act::Done)
    ));
}

#[test]
fn the_sheet_offers_every_server_but_the_one_that_failed() {
    let show = |_: &mut (), ui: &mut egui::Ui, snapshot: &Snapshot| {
        let view = HomeView {
            lang: Lang::En,
            snapshot,
            state: UiState::Blocked,
            now_ms: 0,
            zone: jiff::tz::TimeZone::UTC,
        };
        server_sheet::show(ui.ctx(), &DARK, &view)
    };
    let mut w: Window<(), Pick> = Window::new((), show, config());
    w.settle();
    assert!(w.find("SRV-01 · SRV-01").is_none() && w.find("SRV-01").is_none());
    let picked = w.click("SRV-02 · SRV-02");
    assert_eq!(picked, Some(Pick::Server("SRV-02".into())));
}
