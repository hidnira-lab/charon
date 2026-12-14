//! What the Updates screen says, decided from the update states alone (board:
//! UpdatesDesktop). [`crate::updates`] draws it.

use crate::client::Snapshot;
use crate::tr::Lang;
use charon_core::proto::{
    Phase, UpdateFileChunk, UpdateKind, UpdateStage, UpdateState, command::Kind as Cmd,
};
use charon_core::update::{self, Manifest};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Ok,
    Warn,
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Done,
    Act,
    Fail,
    Pend,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    ApplyNow,
    ApplyLater,
    Rollback,
    Check,
    CopyLog,
    EditServers,
    Install,
    Download,
    Cancel,
    Releases,
    Choose,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub act: Do,
    pub primary: bool,
}

impl Button {
    /// The service has no command to start or stop a download: it does both
    /// by its own rules.
    pub fn on(&self) -> bool {
        !matches!(self.act, Do::Download | Do::Cancel)
    }
}

#[derive(Debug)]
pub struct Card {
    pub tag: &'static str,
    pub chip: String,
    pub tone: Tone,
    pub current: String,
    pub next: Option<String>,
    pub meta: Option<String>,
    pub steps: Vec<(&'static str, String, Mark)>,
    /// Percent and "x of y MB".
    pub progress: Option<(u32, String)>,
    /// The signature note and the release key.
    pub signed: bool,
    pub buttons: Vec<Button>,
    pub foot: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Case {
    NotChecked,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Queued,
    Applying,
    Updated,
    RolledBack,
    Unreachable,
    SigInvalid,
    Failed,
    ConfigFailed,
    Downgrade,
}

fn case_of(s: &UpdateState) -> Case {
    match s.stage() {
        UpdateStage::Unspecified => Case::NotChecked,
        UpdateStage::UpdateUpToDate => Case::UpToDate,
        UpdateStage::UpdateAvailable => Case::Available,
        UpdateStage::UpdateDownloading => Case::Downloading,
        UpdateStage::UpdateReady => Case::Ready,
        UpdateStage::UpdateQueued => Case::Queued,
        UpdateStage::UpdateApplying => Case::Applying,
        UpdateStage::UpdateUpdated => Case::Updated,
        UpdateStage::UpdateRolledBack => Case::RolledBack,
        UpdateStage::UpdateCannotCheck => failure_case(&s.failure_key),
    }
}

fn failure_case(key: &str) -> Case {
    let has = |words: &[&str]| words.iter().any(|w| key.contains(w));
    if has(&["config_test_failed"]) {
        Case::ConfigFailed
    } else if has(&["signature", "digest", "malformed"]) {
        Case::SigInvalid
    } else if has(&["rollback"]) {
        Case::Downgrade
    } else if key.is_empty() || has(&["unreachable", "no_source"]) {
        Case::Unreachable
    } else {
        Case::Failed
    }
}

pub fn online(s: &Snapshot) -> bool {
    matches!(s.status.phase(), Phase::Up | Phase::Verifying)
}

fn server(s: &Snapshot) -> &str {
    if s.status.active_server_id.is_empty() {
        &s.status.chosen_server_id
    } else {
        &s.status.active_server_id
    }
}

/// "v1.2", or a dash when unknown.
pub fn ver(v: &str) -> String {
    match v {
        "" => "—".into(),
        v if v.starts_with('v') => v.into(),
        v => format!("v{v}"),
    }
}

pub fn state(s: &Snapshot, kind: UpdateKind) -> UpdateState {
    let found = if kind == UpdateKind::Core {
        &s.core_update
    } else {
        &s.app_update
    };
    found.clone().unwrap_or_default()
}

fn chip(l: Lang, case: Case) -> (&'static str, Tone) {
    match case {
        Case::NotChecked => (l.upd_chip_not_checked(), Tone::Idle),
        Case::UpToDate => (l.upd_chip_up_to_date(), Tone::Ok),
        Case::Available => (l.upd_chip_update(), Tone::Ok),
        Case::Downloading => (l.upd_chip_downloading(), Tone::Warn),
        Case::Ready => (l.upd_chip_ready(), Tone::Ok),
        Case::Queued => (l.upd_chip_queued(), Tone::Ok),
        Case::Applying => (l.upd_chip_applying(), Tone::Warn),
        Case::Updated => (l.upd_chip_updated(), Tone::Ok),
        Case::RolledBack => (l.upd_chip_rolled_back(), Tone::Warn),
        Case::Unreachable => (l.upd_chip_cant_check(), Tone::Warn),
        Case::SigInvalid => (l.upd_chip_sig_invalid(), Tone::Warn),
        Case::Failed => (l.upd_chip_failed(), Tone::Warn),
        Case::ConfigFailed => (l.upd_chip_config_failed(), Tone::Warn),
        Case::Downgrade => (l.upd_chip_downgrade(), Tone::Warn),
    }
}

fn progress(l: Lang, s: &UpdateState) -> (u32, String) {
    let percent = s.progress_percent.min(100);
    let total = s.size_bytes as f64 / 1e6;
    let done = format!("{:.1}", total * f64::from(percent) / 100.0);
    let words = if total > 0.0 {
        l.upd_progress_of(done, format!("{total:.1}"))
    } else {
        String::new()
    };
    (percent, words)
}

fn button(label: &str, act: Do) -> Button {
    Button {
        label: label.to_owned(),
        act,
        primary: false,
    }
}

fn primary(label: &str, act: Do) -> Button {
    Button {
        primary: true,
        ..button(label, act)
    }
}

fn steps(l: Lang, s: &Snapshot, case: Case) -> Vec<(&'static str, String, Mark)> {
    use Mark::{Act, Done, Fail, Pend};
    let marks = match case {
        Case::Available => [Pend, Pend, Pend, Pend],
        Case::Downloading => [Act, Pend, Pend, Pend],
        Case::Ready | Case::Queued => [Done, Done, Done, Pend],
        Case::Applying => [Done, Done, Done, Act],
        Case::Updated => [Done, Done, Done, Done],
        Case::RolledBack => [Done, Done, Done, Fail],
        Case::SigInvalid => [Done, Fail, Pend, Pend],
        Case::Failed => [Fail, Pend, Pend, Pend],
        Case::ConfigFailed => [Done, Done, Fail, Pend],
        _ => return Vec::new(),
    };
    let ids: Vec<&str> = s.config.servers.iter().map(|s| s.id.as_str()).collect();
    let ids = if ids.is_empty() {
        "—".to_owned()
    } else {
        ids.join(", ")
    };
    let failed = |i: usize, fail: &str, fine: String| {
        if marks[i] == Fail {
            fail.to_owned()
        } else {
            fine
        }
    };
    let swap = match marks[3] {
        Done => l.upd_sub_swap_done(),
        _ => l.upd_sub_swap(),
    };
    vec![
        (
            l.updates_core_step_download(),
            failed(0, l.upd_fail_download(), l.upd_sub_download().into()),
            marks[0],
        ),
        (
            l.updates_core_step_signature(),
            failed(1, l.upd_fail_signature(), l.upd_sub_signature().into()),
            marks[1],
        ),
        (
            l.updates_core_step_config(),
            failed(2, l.upd_fail_config(), l.upd_sub_config(ids)),
            marks[2],
        ),
        (
            l.updates_core_step_swap(),
            failed(3, l.upd_fail_swap(), swap.into()),
            marks[3],
        ),
    ]
}

/// The Xray core's card.
pub fn core(l: Lang, s: &Snapshot) -> Card {
    let st = state(s, UpdateKind::Core);
    let case = case_of(&st);
    let current = if st.current_version.is_empty() {
        ver(&s.xray_version)
    } else {
        ver(&st.current_version)
    };
    let new = ver(&st.new_version);
    let size = st.size_bytes as f64 / 1e6;
    let mut meta = None;
    let mut foot = None;
    let notes = || button(l.upd_btn_release_notes(), Do::Releases);
    let again = || primary(l.upd_btn_try_again(), Do::Check);
    let log = || button(l.upd_btn_copy_log(), Do::CopyLog);
    let buttons = match case {
        Case::NotChecked | Case::UpToDate => vec![notes()],
        Case::Available => {
            meta = Some(if size > 0.0 {
                l.upd_meta_available(format!("{size:.1}"))
            } else {
                l.upd_meta_available_no_size().into()
            });
            foot = Some(l.upd_foot_available().into());
            vec![primary(l.upd_btn_download(), Do::Download), notes()]
        }
        Case::Downloading => {
            meta = Some(if online(s) && !server(s).is_empty() {
                l.upd_meta_via_server(server(s))
            } else {
                l.upd_meta_direct_slow().into()
            });
            foot = Some(l.upd_foot_downloading().into());
            vec![button(l.upd_btn_cancel(), Do::Cancel)]
        }
        Case::Ready => {
            meta = Some(l.upd_meta_ready().into());
            foot = Some(if online(s) {
                l.upd_foot_ready_online().into()
            } else {
                l.upd_foot_ready_offline().into()
            });
            vec![
                primary(l.updates_core_apply_now_btn(), Do::ApplyNow),
                button(l.updates_core_apply_when_disconnect_btn(), Do::ApplyLater),
            ]
        }
        Case::Queued => {
            meta = Some(l.upd_meta_queued().into());
            foot = Some(l.upd_foot_queued().into());
            vec![primary(l.upd_btn_apply_now_instead(), Do::ApplyNow)]
        }
        Case::Applying => {
            meta = Some(l.upd_meta_applying(&new));
            foot = Some(l.upd_foot_applying(&current));
            Vec::new()
        }
        Case::Updated => {
            meta = Some(l.upd_meta_updated().into());
            foot = Some(l.upd_foot_updated().into());
            vec![button(l.updates_core_rollback_btn(), Do::Rollback)]
        }
        Case::RolledBack => {
            meta = Some(l.upd_meta_rolled_back(&new));
            foot = Some(l.upd_foot_rolled_back(&current));
            vec![primary(l.upd_btn_try_again(), Do::ApplyNow), log()]
        }
        Case::Unreachable => {
            meta = Some(l.upd_meta_unreachable().into());
            foot = Some(l.upd_foot_unreachable().into());
            vec![again()]
        }
        Case::SigInvalid => {
            meta = Some(l.upd_meta_sig_invalid().into());
            foot = Some(l.upd_foot_sig_invalid(&current));
            vec![again(), log()]
        }
        Case::Failed => {
            meta = Some(l.upd_meta_failed().into());
            foot = Some(l.upd_foot_failed(&current));
            vec![again()]
        }
        Case::ConfigFailed => {
            meta = Some(l.upd_meta_config_failed(&new));
            foot = Some(l.upd_foot_config_failed().into());
            vec![primary(l.upd_btn_edit_servers(), Do::EditServers), notes()]
        }
        Case::Downgrade => {
            meta = Some(l.upd_meta_downgrade(&new, &current));
            foot = Some(l.upd_foot_downgrade().into());
            vec![log()]
        }
    };
    let has_next = matches!(
        case,
        Case::Available
            | Case::Downloading
            | Case::Ready
            | Case::Queued
            | Case::Applying
            | Case::RolledBack
            | Case::SigInvalid
            | Case::Failed
            | Case::ConfigFailed
    );
    let (chip, tone) = chip(l, case);
    Card {
        tag: l.upd_tag_core(),
        chip: chip.into(),
        tone,
        next: (has_next && !st.new_version.is_empty()).then(|| new.clone()),
        current,
        meta,
        steps: steps(l, s, case),
        progress: (case == Case::Downloading).then(|| progress(l, &st)),
        signed: true,
        buttons,
        foot,
    }
}

/// Charon's own card.
pub fn app(l: Lang, s: &Snapshot) -> Card {
    let st = state(s, UpdateKind::App);
    let case = case_of(&st);
    let current = if st.current_version.is_empty() {
        ver(&s.service_version)
    } else {
        ver(&st.current_version)
    };
    let new = ver(&st.new_version);
    let size = st.size_bytes as f64 / 1e6;
    let mut meta = None;
    let mut foot = None;
    let releases = || button(l.upd_btn_all_releases(), Do::Releases);
    let again = || primary(l.upd_btn_try_again(), Do::Check);
    let buttons = match case {
        Case::NotChecked | Case::UpToDate => {
            foot = Some(l.upd_foot_app_up_to_date());
            vec![releases()]
        }
        Case::Available => {
            meta = (size > 0.0).then(|| l.upd_meta_app_installer(format!("{size:.1}")));
            foot = Some(l.upd_foot_app_available());
            vec![primary(l.upd_btn_download(), Do::Download), releases()]
        }
        Case::Downloading => {
            meta = Some(if online(s) && !server(s).is_empty() {
                l.upd_meta_app_via_server(server(s))
            } else {
                l.upd_meta_app_direct_slow().into()
            });
            foot = Some(l.upd_foot_downloading());
            vec![button(l.upd_btn_cancel(), Do::Cancel)]
        }
        Case::Ready => {
            meta = Some(l.upd_meta_app_ready().into());
            foot = Some(l.upd_foot_app_ready());
            vec![primary(l.upd_btn_install_update(), Do::Install)]
        }
        Case::SigInvalid => {
            meta = Some(l.upd_meta_app_sig_invalid().into());
            foot = Some(l.upd_foot_app_sig_invalid());
            vec![again()]
        }
        Case::Unreachable => {
            meta = Some(l.upd_meta_unreachable().into());
            foot = Some(l.upd_foot_unreachable());
            vec![again()]
        }
        // The installer is running; nothing to press.
        Case::Applying => Vec::new(),
        _ => vec![again()],
    };
    let has_next = matches!(
        case,
        Case::Available | Case::Downloading | Case::Ready | Case::SigInvalid | Case::Applying
    );
    let (chip, tone) = chip(l, case);
    Card {
        tag: l.upd_tag_app(),
        chip: chip.into(),
        tone,
        next: (has_next && !st.new_version.is_empty()).then(|| new.clone()),
        current,
        meta,
        steps: Vec::new(),
        progress: (case == Case::Downloading).then(|| progress(l, &st)),
        signed: false,
        buttons,
        foot: foot.map(str::to_owned),
    }
}

/// A file the user chose and where it stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sent {
    /// Nothing chosen yet.
    None,
    /// Not a bundle, too big or unreadable: it never left the window.
    Unusable,
    To(UpdateKind, u64),
}

#[derive(Debug)]
pub struct FileCard {
    pub text: String,
    pub chip: Option<&'static str>,
    pub tone: Tone,
    pub progress: Option<u32>,
    pub button: Option<Button>,
}

fn refused(l: Lang, key: &str) -> FileCard {
    let (text, chip) = match failure_case(key) {
        Case::Downgrade => (l.upd_file_older(), l.upd_chip_older()),
        Case::Failed => (l.upd_file_wrong_platform(), l.upd_chip_wrong_platform()),
        _ => (l.upd_file_bad_signature(), l.upd_chip_not_valid()),
    };
    FileCard {
        text: text.into(),
        chip: Some(chip),
        tone: Tone::Warn,
        progress: None,
        button: Some(button(l.upd_btn_choose_another(), Do::Choose)),
    }
}

/// The "update from a file" card.
pub fn file(l: Lang, s: &Snapshot, sent: Sent) -> FileCard {
    let idle = FileCard {
        text: l.upd_file_idle().into(),
        chip: None,
        tone: Tone::Idle,
        progress: None,
        button: Some(button(l.updates_file_choose_btn(), Do::Choose)),
    };
    let (kind, size) = match sent {
        Sent::None => return idle,
        Sent::Unusable => return refused(l, "error.update.signature_invalid"),
        Sent::To(kind, size) => (kind, size),
    };
    if let Some(e) = &s.error
        && e.message_key.starts_with("error.update.")
    {
        return refused(l, &e.message_key);
    }
    let st = state(s, kind);
    match st.stage() {
        UpdateStage::UpdateCannotCheck => refused(l, &st.failure_key),
        UpdateStage::Unspecified | UpdateStage::UpdateDownloading => FileCard {
            text: l.upd_file_sending().into(),
            chip: Some(l.upd_chip_checking()),
            tone: Tone::Warn,
            progress: Some((st.size_bytes * 100 / size.max(1)).min(100) as u32),
            button: None,
        },
        _ => {
            let act = if kind == UpdateKind::App {
                Do::Install
            } else {
                Do::ApplyNow
            };
            let offer = st.stage() == UpdateStage::UpdateReady;
            FileCard {
                text: l.upd_file_verified(ver(&st.new_version)),
                chip: Some(l.upd_chip_verified()),
                tone: Tone::Ok,
                progress: None,
                button: offer.then(|| primary(l.upd_btn_install(), act)),
            }
        }
    }
}

/// Whether a `.charonup` bundle carries the core or the app, read from its own
/// manifest. This only picks the kind to send: the service checks everything.
pub fn bundle_kind(raw: &[u8]) -> Option<UpdateKind> {
    let (manifest, _, artifact) = update::unpack_bundle(raw).ok()?;
    let manifest: Manifest = serde_json::from_slice(manifest).ok()?;
    let size = i64::try_from(artifact.len()).ok()?;
    let same = || manifest.artifacts.iter().filter(|a| a.size == size);
    // A file for another platform still goes to the service, which says so.
    let found = same()
        .find(|a| a.platform == "windows-amd64")
        .or_else(|| same().next())?;
    match found.kind.as_str() {
        "core" => Some(UpdateKind::Core),
        "app" => Some(UpdateKind::App),
        _ => None,
    }
}

/// The size of one piece of an upload.
const CHUNK: usize = 256 << 10;

/// A chosen file as the commands that upload it.
pub fn chunks(kind: UpdateKind, data: &[u8]) -> impl Iterator<Item = Cmd> {
    data.chunks(CHUNK).enumerate().map(move |(i, piece)| {
        Cmd::UpdateFileChunk(UpdateFileChunk {
            kind: kind as i32,
            offset: (i * CHUNK) as u64,
            data: piece.to_vec(),
            last: (i + 1) * CHUNK >= data.len(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use charon_core::proto::Error;

    fn with_core(stage: UpdateStage, key: &str) -> Snapshot {
        Snapshot {
            core_update: Some(UpdateState {
                kind: UpdateKind::Core as i32,
                stage: stage as i32,
                current_version: "26.1.1".into(),
                new_version: "26.2.2".into(),
                failure_key: key.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_refused_config_points_at_the_servers() {
        let s = with_core(
            UpdateStage::UpdateCannotCheck,
            "error.update.config_test_failed",
        );
        let card = core(Lang::En, &s);
        assert_eq!(card.buttons[0].act, Do::EditServers);
        assert_eq!(card.steps[2].2, Mark::Fail);
        assert_eq!(card.next.as_deref(), Some("v26.2.2"));
    }

    #[test]
    fn a_ready_core_is_applied_now_or_later() {
        let card = core(Lang::En, &with_core(UpdateStage::UpdateReady, ""));
        let acts: Vec<Do> = card.buttons.iter().map(|b| b.act).collect();
        assert_eq!(acts, [Do::ApplyNow, Do::ApplyLater]);
    }

    #[test]
    fn a_file_is_followed_until_the_service_has_judged_it() {
        let l = Lang::En;
        let sent = Sent::To(UpdateKind::Core, 200);
        let mut s = Snapshot::default();
        assert_eq!(file(l, &s, sent).progress, Some(0));
        s = with_core(UpdateStage::UpdateReady, "");
        assert_eq!(file(l, &s, sent).button.unwrap().act, Do::ApplyNow);
        s.error = Some(Error {
            message_key: "error.update.rollback".into(),
            ..Default::default()
        });
        assert_eq!(file(l, &s, sent).text, l.upd_file_older());
    }
}
