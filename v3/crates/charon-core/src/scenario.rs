//! Loads the shared scenario files in `v3/scenarios` and runs them against the
//! state machine. The same files will drive the fake core and the UI tests, see
//! `scenarios/README.md` for the format. Unknown fields are errors, so a typo in
//! a scenario file is not a silently ignored line.

use crate::machine::{Effect, Event, Kind, Saved, State, Timer, step};
use crate::proto::{Config, FailureReason, Settings, Status};
use serde::Deserialize;
use serde_json::{Map, Value};

/// The states the app can show, in wire spelling: the thirteen of the Home board
/// and `disconnecting` from the tray flyout. `no_server` is decided by the app
/// alone (an empty server list), so no step can lead to it.
pub const UI_NAMES: [&str; 14] = [
    "no_server",
    "disconnected",
    "could_not_reach",
    "tunnel_lost",
    "verifying",
    "waking_up",
    "checking_network",
    "connected",
    "on_backup",
    "reconnecting",
    "reconnecting_held",
    "switching",
    "blocked",
    "disconnecting",
];

/// One loaded file.
pub struct Scenario {
    pub name: String,
    pub description: String,
    pub config: Config,
    pub saved: Saved,
    pub steps: Vec<Step>,
}

/// One input with the effects and state the machine must produce.
pub struct Step {
    pub at_ms: i64,
    pub input: Event,
    pub effects: Vec<Effect>,
    /// A partial Status: only the listed fields are checked.
    pub expect: Map<String, Value>,
    /// The state the app must show after this step. Optional in the format.
    pub ui: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileJson {
    name: String,
    description: String,
    config: Config,
    #[serde(default)]
    saved: SavedJson,
    steps: Vec<StepJson>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct SavedJson {
    last_session_connected: bool,
    active_server_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepJson {
    #[serde(default)]
    at_ms: i64,
    input: InputJson,
    #[serde(default)]
    effects: Vec<Effect>,
    #[serde(default)]
    expect: Map<String, Value>,
    #[serde(default)]
    ui: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputJson {
    #[serde(rename = "type")]
    kind: Kind,
    #[serde(default)]
    server_id: String,
    reason: Option<FailureReason>,
    #[serde(default)]
    egress_address: String,
    #[serde(default)]
    latency_ms: u32,
    name: Option<Timer>,
    #[serde(default)]
    counted_bytes: u64,
    kill_switch: Option<bool>,
    auto_reconnect: Option<bool>,
    allow_local_network: Option<bool>,
}

impl From<InputJson> for Event {
    fn from(i: InputJson) -> Self {
        let has_settings = i.kill_switch.is_some()
            || i.auto_reconnect.is_some()
            || i.allow_local_network.is_some();
        Event {
            server_id: i.server_id,
            reason: i.reason.unwrap_or(FailureReason::FailureUnspecified),
            egress_address: i.egress_address,
            latency_ms: i.latency_ms,
            timer: i.name,
            counted_bytes: i.counted_bytes,
            settings: has_settings.then(|| Settings {
                kill_switch: i.kill_switch.unwrap_or(false),
                auto_reconnect: i.auto_reconnect.unwrap_or(false),
                allow_local_network: i.allow_local_network.unwrap_or(false),
                ..Default::default()
            }),
            ..Event::new(i.kind)
        }
    }
}

/// Reads and validates one scenario.
pub fn parse(json: &str) -> Result<Scenario, String> {
    let f: FileJson = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut steps = Vec::new();
    for (i, s) in f.steps.into_iter().enumerate() {
        check_ui(&s.ui, &s.expect).map_err(|e| format!("step {i}: {e}"))?;
        steps.push(Step {
            at_ms: s.at_ms,
            input: s.input.into(),
            effects: s.effects,
            expect: s.expect,
            ui: s.ui,
        });
    }
    Ok(Scenario {
        name: f.name,
        description: f.description,
        config: f.config,
        saved: Saved {
            connected: f.saved.last_session_connected,
            active_server_id: f.saved.active_server_id,
        },
        steps,
    })
}

/// Keeps a `ui` annotation honest: a step that names a UI state must also pin
/// down the Status field that, together with the phase, decides that state.
fn check_ui(ui: &str, expect: &Map<String, Value>) -> Result<(), String> {
    if ui.is_empty() {
        return Ok(());
    }
    if !UI_NAMES.contains(&ui) {
        return Err(format!("unknown ui state {ui:?}"));
    }
    if ui == "no_server" {
        return Err(format!(
            "ui {ui:?} is decided by the app alone, no step can lead to it"
        ));
    }
    let Some(phase) = expect.get("phase").map(text) else {
        return Err(format!("ui {ui:?} needs expect.phase"));
    };
    let key = match phase.as_str() {
        "PHASE_UP" => "on_backup",    // connected or on backup
        "PHASE_RETRYING" => "gate",   // reconnecting, or reconnecting held
        "PHASE_IDLE" => "last_end",   // disconnected, could not reach, or tunnel lost
        "PHASE_VERIFYING" => "probe", // verifying, waking up, or checking network
        _ => return Ok(()),
    };
    if expect.contains_key(key) {
        Ok(())
    } else {
        Err(format!(
            "ui {ui:?} in {phase} needs expect.{key}, it tells the UI states of this phase apart"
        ))
    }
}

/// Plays the scenario against the machine and returns the first mismatch, in
/// plain words with the step number and the input.
pub fn run(sc: &Scenario) -> Result<(), String> {
    let mut state = State::new(&sc.config, sc.saved.clone());
    let mut previous = 0;
    for (i, s) in sc.steps.iter().enumerate() {
        if s.at_ms < previous {
            return Err(format!(
                "step {i}: time goes backwards ({} after {previous})",
                s.at_ms
            ));
        }
        previous = s.at_ms;
        let (next, effects) = step(&state, &s.input, s.at_ms);
        state = next;

        let at = format!("step {i} (t={}, {:?})", s.at_ms, s.input.kind);
        if effects != s.effects {
            return Err(format!(
                "{at}: effects differ\n  want: {:?}\n  got:  {effects:?}",
                s.effects
            ));
        }
        compare_status(&s.expect, &state.status(s.at_ms)).map_err(|e| format!("{at}: {e}"))?;
    }
    Ok(())
}

/// Checks only the fields the scenario lists. Values are compared as text, which
/// hides the difference between protobuf JSON (int64 as a string) and plain JSON.
fn compare_status(expect: &Map<String, Value>, status: &Status) -> Result<(), String> {
    let have = serde_json::to_value(status).map_err(|e| e.to_string())?;
    let mut diffs = Vec::new();
    for (key, want) in expect {
        let Some(got) = have.get(key) else {
            return Err(format!(
                "expect names a field that Status does not have: {key:?}"
            ));
        };
        if text(want) != text(got) {
            diffs.push(format!("{key}: want {}, got {}", text(want), text(got)));
        }
    }
    if diffs.is_empty() {
        Ok(())
    } else {
        Err(format!("status differs\n  {}", diffs.join("\n  ")))
    }
}

fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(String, Scenario)> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        files
            .into_iter()
            .map(|path| {
                let file = path.file_name().unwrap().to_string_lossy().into_owned();
                let json = std::fs::read_to_string(&path).unwrap();
                let sc = parse(&json).unwrap_or_else(|e| panic!("{file}: {e}"));
                (file, sc)
            })
            .collect()
    }

    /// Every file in `v3/scenarios` must load and pass. These are the tests the
    /// owner reviews: each failure names the file and the step.
    #[test]
    fn all_scenarios() {
        let scenarios = all();
        assert_eq!(scenarios.len(), 31, "scenario files found");
        let mut failed = Vec::new();
        for (file, sc) in &scenarios {
            match run(sc) {
                Ok(()) => println!("ok    {file} ({} steps)", sc.steps.len()),
                Err(e) => failed.push(format!("{file}: {}\n{e}", sc.name)),
            }
        }
        assert!(
            failed.is_empty(),
            "{} of {} failed\n\n{}",
            failed.len(),
            scenarios.len(),
            failed.join("\n\n")
        );
    }

    /// The app is tested against the "ui" of every step, so none may be missing,
    /// and every state a step can lead to is covered somewhere.
    #[test]
    fn every_step_says_what_the_app_shows() {
        let mut seen = std::collections::BTreeSet::new();
        for (file, sc) in all() {
            for (i, s) in sc.steps.iter().enumerate() {
                assert!(!s.ui.is_empty(), "{file} step {i} has no ui");
                seen.insert(s.ui.clone());
            }
        }
        for name in UI_NAMES.iter().filter(|n| **n != "no_server") {
            assert!(seen.contains(*name), "no scenario step shows {name:?}");
        }
    }

    #[test]
    fn loader_rejects_annotations_that_could_lie() {
        let file = |step: &str| {
            format!(
                r#"{{"name":"t","description":"t","config":{{"servers":[{{"id":"SRV-01"}}],"chosen_server_id":"SRV-01"}},"saved":{{}},"steps":[{step}]}}"#
            )
        };
        let with = |ui: &str, expect: &str| {
            file(&format!(
                r#"{{"at_ms":0,"input":{{"type":"Connect"}},"effects":[],"ui":"{ui}","expect":{{{expect}}}}}"#
            ))
        };
        for (ui, expect, want) in [
            ("happy", r#""phase":"PHASE_STARTING""#, "unknown ui state"),
            ("no_server", r#""phase":"PHASE_STARTING""#, "app alone"),
            ("verifying", r#""gate":"GATE_ARMED""#, "needs expect.phase"),
            (
                "connected",
                r#""phase":"PHASE_UP""#,
                "needs expect.on_backup",
            ),
            (
                "reconnecting",
                r#""phase":"PHASE_RETRYING""#,
                "needs expect.gate",
            ),
            (
                "disconnected",
                r#""phase":"PHASE_IDLE""#,
                "needs expect.last_end",
            ),
            (
                "verifying",
                r#""phase":"PHASE_VERIFYING""#,
                "needs expect.probe",
            ),
        ] {
            let err = parse(&with(ui, expect)).err().unwrap_or_default();
            assert!(err.contains(want), "{ui}: got {err:?}, want {want:?}");
        }
        // A step without ui stays valid, and a typo anywhere is an error.
        assert!(parse(&file(r#"{"input":{"type":"Connect"}}"#)).is_ok());
        for typo in [
            r#"{"input":{"type":"Conect"}}"#,
            r#"{"input":{"type":"Connect","serverid":"x"}}"#,
            r#"{"input":{"type":"Connect"},"efects":[]}"#,
            r#"{"input":{"type":"Connect"},"effects":[{"type":"StartXray","server":"x"}]}"#,
        ] {
            assert!(parse(&file(typo)).is_err(), "accepted {typo}");
        }
    }
}
