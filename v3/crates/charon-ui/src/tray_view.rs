//! The tray as data: the icon's tone, the tooltip and the menu of the
//! TrayWindows board. Ported from v2 (`tray_view.dart`).
//!
//! The menu carries no running clock: a menu replaced under the pointer every
//! second could not be used.

use crate::home_view::HomeView;
use crate::tr::Lang;
use crate::ui_state::UiState;
use charon_core::proto::Server;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Idle,
    Transition,
    Connected,
    Critical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Connect,
    Disconnect,
    Cancel,
    RetryNow,
    SwitchNow,
    Release,
    Open,
    CopyEgress,
    Select(String),
    KillSwitch,
    AutoReconnect,
    Quit,
}

impl Command {
    /// The menu item's id.
    pub fn id(&self) -> String {
        match self {
            Self::Select(server) => format!("select:{server}"),
            other => format!("{other:?}"),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        if let Some(server) = id.strip_prefix("select:") {
            return Some(Self::Select(server.into()));
        }
        [
            Self::Connect,
            Self::Disconnect,
            Self::Cancel,
            Self::RetryNow,
            Self::SwitchNow,
            Self::Release,
            Self::Open,
            Self::CopyEgress,
            Self::KillSwitch,
            Self::AutoReconnect,
            Self::Quit,
        ]
        .into_iter()
        .find(|c| c.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Separator,
    Entry {
        label: String,
        /// Shown on the right of the line.
        note: String,
        /// `None` is a line that cannot be picked.
        command: Option<Command>,
        checked: Option<bool>,
    },
    Sub {
        label: String,
        enabled: bool,
        items: Vec<Item>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub tone: Tone,
    pub tooltip: String,
    pub menu: Vec<Item>,
}

fn entry(label: impl Into<String>, command: Option<Command>) -> Item {
    noted(label, "", command)
}

fn noted(label: impl Into<String>, note: impl Into<String>, command: Option<Command>) -> Item {
    Item::Entry {
        label: label.into(),
        note: note.into(),
        command,
        checked: None,
    }
}

fn check(label: impl Into<String>, on: bool, command: Command) -> Item {
    Item::Entry {
        label: label.into(),
        note: String::new(),
        command: Some(command),
        checked: Some(on),
    }
}

/// The server after the one in use, where a failover would go.
pub(crate) fn next_server<'a>(view: &HomeView<'a>) -> Option<&'a Server> {
    let i = view.index_of_active()?;
    view.servers().get(i + 1)
}

pub fn tone(state: UiState) -> Tone {
    use UiState::*;
    match state {
        Connected | OnBackup | CheckingNetwork => Tone::Connected,
        Verifying | WakingUp | Disconnecting | Reconnecting | Switching => Tone::Transition,
        Blocked | ReconnectingHeld => Tone::Critical,
        Disconnected | NoServer | CouldNotReach | TunnelLost => Tone::Idle,
    }
}

/// A session runs in the service, so closing the window has to ask.
pub fn session_runs(state: UiState) -> bool {
    use UiState::*;
    matches!(
        state,
        Connected
            | OnBackup
            | CheckingNetwork
            | Verifying
            | WakingUp
            | Reconnecting
            | ReconnectingHeld
            | Switching
    )
}

/// The tray while there is no service to ask.
pub fn unreachable(l: Lang) -> Model {
    Model {
        tone: Tone::Idle,
        tooltip: "Charon".into(),
        menu: vec![
            entry(l.tray_open_app(), Some(Command::Open)),
            Item::Separator,
            entry(l.tray_menu_quit_charon(), Some(Command::Quit)),
        ],
    }
}

pub fn model(view: &HomeView) -> Model {
    use UiState::*;
    let l = view.lang;
    let state = view.state;
    let st = &view.snapshot.status;
    let code = view.active().map_or("—", |s| s.id.as_str());
    let max = if st.max_attempts > 0 {
        st.max_attempts
    } else {
        5
    };
    let up = matches!(state, Connected | OnBackup | CheckingNetwork);
    let holding = matches!(state, Blocked | ReconnectingHeld);
    let retrying = matches!(state, Reconnecting | ReconnectingHeld);
    let locked = up
        || matches!(
            state,
            Verifying | Disconnecting | Reconnecting | ReconnectingHeld | Switching | WakingUp
        );
    let next = next_server(view);

    let title = match state {
        Connected | OnBackup | CheckingNetwork => l.tray_title_connected(code),
        Verifying => l.tray_title_verifying(code),
        Disconnecting => l.tray_title_disconnecting(code),
        Reconnecting => l.tray_title_reconnecting(code),
        ReconnectingHeld => l.tray_title_reconnecting_held().into(),
        Blocked => l.tray_title_held_all().into(),
        Switching => l.state_switching_title(code),
        Disconnected => l.state_disconnected_title().into(),
        NoServer => l.state_no_server_title().into(),
        CouldNotReach => l.state_could_not_reach_title(code),
        TunnelLost => l.state_tunnel_lost_title().into(),
        WakingUp => l.state_waking_up_title().into(),
    };
    let tip = match state {
        OnBackup => l.tray_tip_backup(code),
        Connected | CheckingNetwork => l.tray_title_connected(code),
        Reconnecting => l.tray_tip_reconnecting(st.attempt, max),
        ReconnectingHeld => l.tray_tip_held_retrying().into(),
        Blocked => l.tray_tip_held().into(),
        _ => title.clone(),
    };
    let head = match state {
        OnBackup => l.tray_tip_backup(code),
        ReconnectingHeld => l.tray_menu_held_retry(st.attempt, max),
        Reconnecting => l.tray_tip_reconnecting(st.attempt, max),
        Blocked => l.tray_title_held_all().into(),
        _ => title,
    };

    let primary = match state {
        Connected | OnBackup | CheckingNetwork => {
            entry(l.action_disconnect(), Some(Command::Disconnect))
        }
        Verifying | Switching | WakingUp => entry(l.action_cancel(), Some(Command::Cancel)),
        Reconnecting | ReconnectingHeld => match next {
            Some(n) => entry(l.tray_switch_now(&n.id), Some(Command::SwitchNow)),
            None => entry(l.tray_stop_reconnecting(), Some(Command::Cancel)),
        },
        Blocked => entry(l.action_retry_now(), Some(Command::RetryNow)),
        Disconnected | CouldNotReach | TunnelLost => {
            entry(l.tray_btn_connect_to(code), Some(Command::Connect))
        }
        NoServer => entry(l.tray_btn_add_server(), Some(Command::Open)),
        Disconnecting => entry(l.state_disconnecting_title(), None),
    };

    let mut servers = Vec::new();
    if state == Blocked {
        servers.push(entry(l.tray_menu_retries_start(), None));
    }
    if locked {
        servers.push(entry(l.tray_menu_disconnect_first(), None));
    }
    if !servers.is_empty() {
        servers.push(Item::Separator);
    }
    for s in view.servers() {
        let failed = view.failed_before().is_some_and(|f| f.id == s.id);
        let note = if state == Blocked {
            l.tray_menu_failed().to_owned()
        } else if state == OnBackup && failed {
            l.tray_menu_down().to_owned()
        } else {
            s.country_code.to_ascii_uppercase()
        };
        let title = if s.display_name.is_empty() {
            s.id.clone()
        } else {
            format!("{} · {}", s.id, s.display_name)
        };
        servers.push(Item::Entry {
            label: title,
            note,
            command: (!locked).then(|| Command::Select(s.id.clone())),
            checked: Some(view.active().is_some_and(|a| a.id == s.id)),
        });
    }

    let mut menu = vec![entry(head, None), primary];
    if holding {
        menu.push(noted(
            l.tray_btn_release(),
            l.tray_menu_goes_direct(),
            Some(Command::Release),
        ));
    }
    if retrying && !holding {
        menu.push(noted(
            l.tray_stop_reconnecting(),
            l.tray_menu_goes_direct(),
            Some(Command::Disconnect),
        ));
    }
    menu.push(Item::Sub {
        label: if state == Blocked {
            l.tray_menu_choose_another()
        } else {
            l.tray_menu_servers()
        }
        .into(),
        enabled: !view.servers().is_empty(),
        items: servers,
    });
    menu.push(Item::Separator);
    menu.push(entry(l.tray_open_app(), Some(Command::Open)));
    let egress = &st.egress_address;
    menu.push(if up && !egress.is_empty() {
        noted(
            l.tray_menu_copy_egress(),
            egress.clone(),
            Some(Command::CopyEgress),
        )
    } else {
        noted(l.tray_menu_copy_egress(), l.tray_menu_no_tunnel(), None)
    });
    menu.push(Item::Separator);
    let rules = view.snapshot.config.settings.clone().unwrap_or_default();
    menu.push(check(
        l.home_kill_switch(),
        rules.kill_switch,
        Command::KillSwitch,
    ));
    menu.push(check(
        l.home_auto_reconnect(),
        rules.auto_reconnect,
        Command::AutoReconnect,
    ));
    menu.push(Item::Separator);
    let asks = if session_runs(state) {
        l.tray_menu_asks_first()
    } else {
        ""
    };
    menu.push(noted(l.tray_menu_quit_charon(), asks, Some(Command::Quit)));

    Model {
        tone: tone(state),
        tooltip: format!("Charon · {tip}"),
        menu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::Snapshot;
    use charon_core::proto::Config;

    fn snapshot() -> Snapshot {
        let server = |id: &str| Server {
            id: id.into(),
            country_code: "sg".into(),
            ..Default::default()
        };
        Snapshot {
            config: Config {
                servers: vec![server("SRV-01"), server("SRV-02")],
                chosen_server_id: "SRV-01".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn model_of(snapshot: &Snapshot, state: UiState) -> Model {
        model(&HomeView {
            lang: Lang::En,
            snapshot,
            state,
            now_ms: 0,
            zone: jiff::tz::TimeZone::UTC,
        })
    }

    fn commands(items: &[Item]) -> Vec<Command> {
        items
            .iter()
            .flat_map(|i| match i {
                Item::Entry { command, .. } => command.iter().cloned().collect(),
                Item::Sub { items, .. } => commands(items),
                Item::Separator => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn servers_can_only_be_picked_at_rest() {
        let s = snapshot();
        let idle = commands(&model_of(&s, UiState::Disconnected).menu);
        assert!(idle.contains(&Command::Select("SRV-02".into())));
        assert!(idle.contains(&Command::Connect));
        let up = model_of(&s, UiState::Connected);
        let up_commands = commands(&up.menu);
        assert!(!up_commands.contains(&Command::Select("SRV-02".into())));
        assert!(up_commands.contains(&Command::Disconnect));
        assert_eq!(up.tone, Tone::Connected);
    }

    #[test]
    fn a_held_tunnel_offers_release() {
        let s = snapshot();
        let blocked = model_of(&s, UiState::Blocked);
        let list = commands(&blocked.menu);
        assert!(list.contains(&Command::Release) && list.contains(&Command::RetryNow));
        assert_eq!(blocked.tone, Tone::Critical);
    }

    #[test]
    fn ids_come_back_as_commands() {
        for c in [
            Command::Connect,
            Command::Quit,
            Command::Select("SRV-02".into()),
        ] {
            assert_eq!(Command::from_id(&c.id()), Some(c));
        }
        assert_eq!(Command::from_id("nonsense"), None);
    }
}
