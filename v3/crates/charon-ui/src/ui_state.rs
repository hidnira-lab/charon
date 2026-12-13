//! What the window shows, derived from the Status the service sends. One pure
//! function; the scenario files say what every step must project to.

use charon_core::proto::{Gate, Phase, Probe, SessionEnd, Status};

/// The thirteen states of the Home board plus `Disconnecting` from the tray.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiState {
    /// Decided by the app alone: the server list is empty.
    NoServer,
    Disconnected,
    CouldNotReach,
    TunnelLost,
    Verifying,
    WakingUp,
    CheckingNetwork,
    Connected,
    OnBackup,
    Reconnecting,
    ReconnectingHeld,
    Switching,
    Blocked,
    Disconnecting,
}

/// The four colour families of a connection state (board 01 Color).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    Connected,
    Transition,
    Critical,
    Idle,
}

impl UiState {
    pub fn project(status: &Status, has_servers: bool) -> Self {
        if !has_servers {
            return Self::NoServer;
        }
        match status.phase() {
            Phase::Idle => match status.last_end() {
                SessionEnd::CouldNotReach => Self::CouldNotReach,
                SessionEnd::TunnelLost => Self::TunnelLost,
                _ => Self::Disconnected,
            },
            Phase::Starting => Self::Verifying,
            Phase::Verifying => match status.probe() {
                Probe::Wake => Self::WakingUp,
                Probe::NetworkChange => Self::CheckingNetwork,
                _ => Self::Verifying,
            },
            Phase::Up if status.on_backup => Self::OnBackup,
            Phase::Up => Self::Connected,
            Phase::Retrying if status.gate() == Gate::Held => Self::ReconnectingHeld,
            Phase::Retrying => Self::Reconnecting,
            Phase::Switching => Self::Switching,
            Phase::Stopping => Self::Disconnecting,
            Phase::Blocked => Self::Blocked,
            Phase::Unspecified => Self::Disconnected,
        }
    }

    pub fn family(self) -> Family {
        match self {
            Self::Connected | Self::OnBackup | Self::CheckingNetwork => Family::Connected,
            Self::Verifying | Self::WakingUp | Self::Reconnecting | Self::Switching => {
                Family::Transition
            }
            Self::Blocked | Self::ReconnectingHeld => Family::Critical,
            _ => Family::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use charon_core::machine::{State, step};
    use charon_core::scenario;

    fn name(s: UiState) -> String {
        let mut out = String::new();
        for c in format!("{s:?}").chars() {
            if c.is_uppercase() && !out.is_empty() {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    }

    #[test]
    fn every_scenario_step_shows_what_the_file_says() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios");
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let sc = scenario::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let mut state = State::new(&sc.config, sc.saved.clone());
            for (i, s) in sc.steps.iter().enumerate() {
                state = step(&state, &s.input, s.at_ms).0;
                let shown = UiState::project(&state.status(s.at_ms), !sc.config.servers.is_empty());
                assert_eq!(name(shown), s.ui, "{} step {i}", path.display());
                checked += 1;
            }
        }
        assert!(checked > 100, "only {checked} steps");
    }
}
