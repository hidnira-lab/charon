//! The update agent of the service: look for a release, check its signed
//! manifest, stage the artifact in a folder only administrators can write to,
//! swap the Xray core with a rollback, and hand the app installer to the window.
//! Ported from `v2/platform/windows/updater`.
//!
//! The agent trusts the network for nothing: the manifest is checked against the
//! embedded keys, the artifact against the size and SHA-256 the manifest names.
//! Everything it can fail at ends as an [`UpdateState`] the user can read.

mod http;
mod schedule;

use crate::hub::UpdateApi;
use charon_core::proto::{
    ApplyUpdate, ApplyWhen, Error, ErrorCode, Response, Settings, UpdateFileChunk, UpdateKind,
    UpdateStage, UpdateState, command::Kind as Cmd, response,
};
use charon_core::update::{self, Manifest, Verifier};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use http::HttpFetch;
pub use schedule::Runner;

pub const PLATFORM_ID: &str = "windows-amd64";
/// A manual update file over the pipe is never bigger than this.
pub const MAX_UPLOAD_SIZE: usize = 128 << 20;
/// Where the signed manifest and the artifacts of the latest release are: assets of
/// the releases of the public repository. Nothing fetched from there is trusted
/// before the signature of the manifest is checked.
pub const DEFAULT_MANIFEST_BASE_URL: &str =
    "https://github.com/hidnira-lab/charon/releases/latest/download";
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// One background download. The check timeout is far too short for an installer.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const PENDING_APP_FILE: &str = "pending-app.txt";
const SEQUENCE_FILE: &str = "sequence.txt";

/// Where updates are looked for: what an administrator put in
/// `CHARON_MANIFEST_BASE_URL`, or the default. The signature still decides what
/// is accepted, so this only says where to look.
pub fn manifest_base_url(from_env: &str) -> String {
    match from_env.trim().trim_end_matches('/') {
        "" => DEFAULT_MANIFEST_BASE_URL.to_owned(),
        url => url.to_owned(),
    }
}

/// How the agent reads a URL. Tests give it a fake; the service gives it HTTPS.
pub trait Fetch: Send + Sync {
    /// The body, at most `max` bytes. A status other than 200 is an error.
    fn get(&self, url: &str, max: u64, timeout: Duration) -> Result<Vec<u8>, String>;
}

type OnCoreVersion = Arc<dyn Fn(&str) + Send + Sync>;
type Check<T> = Arc<dyn Fn(&Path) -> T + Send + Sync>;

pub struct Config {
    pub data_dir: PathBuf,
    /// The folder the service runs `xray.exe` from, where a core update swaps the
    /// file and keeps `xray.prev.exe`. `data_dir\bin` when `None` (tests).
    pub bin_dir: Option<PathBuf>,
    pub app_version: String,
    pub core_version: String,
    pub initial_sequence: u64,
    /// Empty means the two embedded keys.
    pub trusted_keys: Vec<Vec<u8>>,
    pub base_url: String,
    pub fetch: Arc<dyn Fetch>,
    pub is_tunnel_idle: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Background downloads wait for this.
    pub is_tunnel_up: Arc<dyn Fn() -> bool + Send + Sync>,
    /// The live settings of the saved config: the update rules. Every rule is on
    /// by default.
    pub settings: Arc<dyn Fn() -> Settings + Send + Sync>,
    /// The new core must take every saved config (`xray run -test`).
    pub validate_core: Option<Check<Result<(), String>>>,
    /// After the swap, with the core now in place. When it fails the old core is
    /// put back. `None` skips it (nothing to test, or a test run).
    pub probe_core: Option<Check<Result<(), String>>>,
    /// The version of a core file, to know the one in `xray.prev.exe` at start.
    pub core_version_of: Option<Check<Option<String>>>,
    /// Told the version of the core that runs after a swap or a rollback.
    pub on_core_version: Option<OnCoreVersion>,
    pub on_state: Arc<dyn Fn(UpdateState) + Send + Sync>,
}

impl Config {
    pub fn new(data_dir: impl Into<PathBuf>, fetch: Arc<dyn Fetch>) -> Self {
        Self {
            data_dir: data_dir.into(),
            bin_dir: None,
            app_version: "0.1.0".into(),
            core_version: "26.10.31".into(),
            initial_sequence: 0,
            trusted_keys: vec![],
            base_url: String::new(),
            fetch,
            is_tunnel_idle: Arc::new(|| true),
            is_tunnel_up: Arc::new(|| false),
            settings: Arc::new(Settings::default),
            validate_core: None,
            probe_core: None,
            core_version_of: None,
            on_core_version: None,
            on_state: Arc::new(|_| {}),
        }
    }
}

/// A file that was staged: where, which version, which release number.
struct Staged {
    path: PathBuf,
    version: String,
    sequence: u64,
}

struct State {
    app_version: String,
    core_version: String,
    prev_core_version: String,
    sequence: u64,
    last_manifest: Option<(Vec<u8>, Vec<u8>, Manifest)>,
    staged_core: Option<Staged>,
    staged_app: Option<Staged>,
    core: UpdateState,
    app: UpdateState,
    uploads: HashMap<i32, Vec<u8>>,
    /// Only the schedule touches it.
    next_check: Option<Instant>,
}

pub struct Agent {
    cfg: Config,
    staging_dir: PathBuf,
    bin_dir: PathBuf,
    state: Mutex<State>,
}

fn err(code: ErrorCode, key: &str) -> Error {
    Error {
        code: code as i32,
        message_key: key.to_owned(),
        ..Default::default()
    }
}

fn base_state(kind: UpdateKind, current: &str) -> UpdateState {
    UpdateState {
        kind: kind as i32,
        stage: UpdateStage::UpdateUpToDate as i32,
        current_version: current.to_owned(),
        ..Default::default()
    }
}

fn artifact_kind(kind: UpdateKind) -> &'static str {
    if kind == UpdateKind::Core {
        "core"
    } else {
        "app"
    }
}

fn write_atomic(target: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = target.with_extension(format!(
        "tmp.{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, target).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

impl Agent {
    /// Creates the staging and bin folders and reads the saved release number.
    pub fn new(cfg: Config) -> std::io::Result<Self> {
        let staging_dir = cfg.data_dir.join("staging");
        let bin_dir = cfg
            .bin_dir
            .clone()
            .unwrap_or_else(|| cfg.data_dir.join("bin"));
        std::fs::create_dir_all(&staging_dir)?;
        std::fs::create_dir_all(&bin_dir)?;

        let saved = std::fs::read_to_string(staging_dir.join(SEQUENCE_FILE))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let state = State {
            app_version: cfg.app_version.clone(),
            core_version: cfg.core_version.clone(),
            prev_core_version: String::new(),
            sequence: cfg.initial_sequence.max(saved),
            last_manifest: None,
            staged_core: None,
            staged_app: None,
            core: base_state(UpdateKind::Core, &cfg.core_version),
            app: base_state(UpdateKind::App, &cfg.app_version),
            uploads: HashMap::new(),
            next_check: None,
        };
        let agent = Self {
            cfg,
            staging_dir,
            bin_dir,
            state: Mutex::new(state),
        };
        {
            let mut s = agent.lock();
            agent.commit_pending_app(&mut s);
            let prev = agent.bin_dir.join("xray.prev.exe");
            if let (Some(of), true) = (&agent.cfg.core_version_of, prev.exists()) {
                s.prev_core_version = of(&prev).unwrap_or_default();
            }
        }
        Ok(agent)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn state_of(s: &mut State, kind: UpdateKind) -> &mut UpdateState {
        if kind == UpdateKind::Core {
            &mut s.core
        } else {
            &mut s.app
        }
    }

    /// Sends the state to the clients and gives the copy for the answer.
    fn emit(&self, st: &UpdateState) -> UpdateState {
        (self.cfg.on_state)(st.clone());
        st.clone()
    }

    fn fail(&self, st: &mut UpdateState, stage: UpdateStage, key: &str, code: ErrorCode) -> Error {
        st.stage = stage as i32;
        st.failure_key = key.to_owned();
        self.emit(st);
        err(code, key)
    }

    fn verifier<'a>(&'a self, s: &'a State) -> Verifier<'a> {
        Verifier {
            trusted_keys: &self.cfg.trusted_keys,
            current_sequence: s.sequence,
            current_version: &s.app_version,
        }
    }

    /// The failure of a manifest check, as the key the UI explains.
    fn verify_failure(e: update::Error) -> &'static str {
        if e == update::Error::SequenceRollback {
            "error.update.rollback"
        } else {
            "error.update.signature_invalid"
        }
    }

    /// Fetches `manifest.json` and its signature, checks them, and tells the
    /// state of both the core and the app.
    pub fn check_update(&self) -> Result<UpdateState, Error> {
        let base = self.cfg.base_url.trim().trim_end_matches('/').to_owned();
        if base.is_empty() {
            let mut s = self.lock();
            s.app.stage = UpdateStage::UpdateCannotCheck as i32;
            s.app.failure_key = "error.update.no_source".into();
            return Ok(self.emit(&s.app));
        }
        let fetch = |name: &str, max: usize| {
            self.cfg
                .fetch
                .get(&format!("{base}/{name}"), max as u64, CHECK_TIMEOUT)
        };
        let manifest = fetch("manifest.json", update::MAX_MANIFEST_SIZE);
        let sig = fetch("manifest.json.sig", update::MAX_SIGNATURE_SIZE);

        let mut s = self.lock();
        let (manifest, sig) = match (manifest, sig) {
            (Ok(m), Ok(g)) => (m, g),
            (Err(_), _) => {
                let mut st = s.app.clone();
                let e = self.fail(
                    &mut st,
                    UpdateStage::UpdateCannotCheck,
                    "error.update.unreachable",
                    ErrorCode::ErrorUpdateFailed,
                );
                s.app = st;
                return Err(e);
            }
            (Ok(_), Err(_)) => {
                let mut st = s.app.clone();
                let e = self.fail(
                    &mut st,
                    UpdateStage::UpdateCannotCheck,
                    "error.update.signature_missing",
                    ErrorCode::ErrorUpdateSignatureInvalid,
                );
                s.app = st;
                return Err(e);
            }
        };
        let m = match update::verify_manifest(&manifest, &sig, &self.verifier(&s)) {
            Ok(m) => m,
            Err(e) => {
                let mut st = s.app.clone();
                let e = self.fail(
                    &mut st,
                    UpdateStage::UpdateCannotCheck,
                    Self::verify_failure(e),
                    ErrorCode::ErrorUpdateSignatureInvalid,
                );
                s.app = st;
                return Err(e);
            }
        };

        for (kind, latest) in [
            (UpdateKind::Core, m.core_version.clone()),
            (UpdateKind::App, m.version.clone()),
        ] {
            let Ok(art) = m.find_artifact(PLATFORM_ID, artifact_kind(kind)) else {
                continue;
            };
            let current = if kind == UpdateKind::Core {
                s.core_version.clone()
            } else {
                s.app_version.clone()
            };
            let newer = update::compare_semver(&latest, &current).is_gt();
            let st = Self::state_of(&mut s, kind);
            st.current_version = current;
            st.new_version = latest;
            st.size_bytes = art.size as u64;
            st.failure_key.clear();
            st.stage = if newer {
                UpdateStage::UpdateAvailable
            } else {
                UpdateStage::UpdateUpToDate
            } as i32;
            self.emit(st);
        }
        s.last_manifest = Some((manifest, sig, m));
        Ok(s.app.clone())
    }

    /// One chunk of a manual update file. The last chunk checks it and stages
    /// the artifact. The file is a bundle (manifest, signature, artifact) or only
    /// the artifact, which the manifest of the last check then covers.
    pub fn file_chunk(&self, chunk: &UpdateFileChunk) -> Result<UpdateState, Error> {
        let kind = chunk.kind();
        if kind != UpdateKind::Core && kind != UpdateKind::App {
            return Err(err(
                ErrorCode::ErrorInvalidArgument,
                "error.update.invalid_kind",
            ));
        }
        let mut s = self.lock();
        let key = kind as i32;
        if chunk.offset == 0 {
            s.uploads.insert(key, Vec::new());
        } else {
            match s.uploads.get(&key) {
                None => {
                    return Err(err(
                        ErrorCode::ErrorInvalidArgument,
                        "error.update.unexpected_offset",
                    ));
                }
                Some(buf) if buf.len() as u64 != chunk.offset => {
                    s.uploads.remove(&key);
                    return Err(err(
                        ErrorCode::ErrorInvalidArgument,
                        "error.update.offset_mismatch",
                    ));
                }
                Some(_) => {}
            }
        }
        let buf = s.uploads.get_mut(&key).expect("inserted above");
        if buf.len() + chunk.data.len() > MAX_UPLOAD_SIZE {
            s.uploads.remove(&key);
            return Err(err(
                ErrorCode::ErrorInvalidArgument,
                "error.update.file_too_large",
            ));
        }
        buf.extend_from_slice(&chunk.data);

        if !chunk.last {
            let size = buf.len() as u64;
            let st = Self::state_of(&mut s, kind);
            st.stage = UpdateStage::UpdateDownloading as i32;
            st.size_bytes = size;
            return Ok(self.emit(st));
        }
        let raw = s.uploads.remove(&key).expect("present");

        let mut st = Self::state_of(&mut s, kind).clone();
        let (manifest, sig, artifact) = if raw.starts_with(update::BUNDLE_MARKER) {
            match update::unpack_bundle(&raw) {
                Ok((m, g, a)) => (m.to_vec(), g.to_vec(), a.to_vec()),
                Err(_) => {
                    let e = self.fail(
                        &mut st,
                        UpdateStage::UpdateCannotCheck,
                        "error.update.malformed_bundle",
                        ErrorCode::ErrorUpdateSignatureInvalid,
                    );
                    *Self::state_of(&mut s, kind) = st;
                    return Err(e);
                }
            }
        } else if let Some((m, g, _)) = &s.last_manifest {
            (m.clone(), g.clone(), raw)
        } else {
            let e = self.fail(
                &mut st,
                UpdateStage::UpdateCannotCheck,
                "error.update.signature_missing",
                ErrorCode::ErrorUpdateSignatureInvalid,
            );
            *Self::state_of(&mut s, kind) = st;
            return Err(e);
        };

        match update::verify_manifest(&manifest, &sig, &self.verifier(&s)) {
            Ok(m) => self.stage(&mut s, kind, &m, &artifact),
            Err(e) => {
                let e = self.fail(
                    &mut st,
                    UpdateStage::UpdateCannotCheck,
                    Self::verify_failure(e),
                    ErrorCode::ErrorUpdateSignatureInvalid,
                );
                *Self::state_of(&mut s, kind) = st;
                Err(e)
            }
        }
    }

    /// Checks the artifact the verified manifest names against its size and
    /// digest, and writes it to the protected folder. A manual file and a
    /// background download both end here.
    fn stage(
        &self,
        s: &mut State,
        kind: UpdateKind,
        m: &Manifest,
        bytes: &[u8],
    ) -> Result<UpdateState, Error> {
        let mut st = Self::state_of(s, kind).clone();
        let art = match m.find_artifact(PLATFORM_ID, artifact_kind(kind)) {
            Ok(a) => a,
            Err(_) => {
                let e = self.fail(
                    &mut st,
                    UpdateStage::UpdateCannotCheck,
                    "error.update.artifact_not_found",
                    ErrorCode::ErrorUpdateFailed,
                );
                *Self::state_of(s, kind) = st;
                return Err(e);
            }
        };
        if update::verify_artifact(bytes, art).is_err() {
            let e = self.fail(
                &mut st,
                UpdateStage::UpdateCannotCheck,
                "error.update.digest_mismatch",
                ErrorCode::ErrorUpdateFailed,
            );
            *Self::state_of(s, kind) = st;
            return Err(e);
        }
        // Only the file name: the manifest is signed, but a path from outside never
        // decides where a file is written.
        let name = Path::new(&art.name).file_name().map(|n| n.to_owned());
        let Some(name) = name else {
            return Err(err(
                ErrorCode::ErrorInternal,
                "error.update.stage_write_failed",
            ));
        };
        let path = self.staging_dir.join(name);
        if write_atomic(&path, bytes).is_err() {
            return Err(err(
                ErrorCode::ErrorInternal,
                "error.update.stage_write_failed",
            ));
        }

        st.stage = UpdateStage::UpdateReady as i32;
        st.size_bytes = art.size as u64;
        st.progress_percent = 100;
        st.failure_key.clear();
        if kind == UpdateKind::Core {
            st.current_version = s.core_version.clone();
            st.new_version = m.core_version.clone();
            s.staged_core = Some(Staged {
                path,
                version: m.core_version.clone(),
                sequence: m.sequence,
            });
        } else {
            st.current_version = s.app_version.clone();
            st.new_version = m.version.clone();
            st.staged_installer = path.to_string_lossy().into_owned();
            s.staged_app = Some(Staged {
                path,
                version: m.version.clone(),
                sequence: m.sequence,
            });
        }
        *Self::state_of(s, kind) = st.clone();
        Ok(self.emit(&st))
    }

    /// Applies a staged update now, or queues it until the tunnel is idle.
    pub fn apply_update(&self, req: &ApplyUpdate) -> Result<UpdateState, Error> {
        let kind = req.kind();
        let mut s = self.lock();
        let idle = (self.cfg.is_tunnel_idle)();
        match kind {
            UpdateKind::Core => {
                if s.staged_core.is_none() {
                    return Err(err(
                        ErrorCode::ErrorNotAllowedInState,
                        "error.update.not_staged",
                    ));
                }
                // Windows locks an xray.exe that runs, so with the tunnel up the swap
                // waits for idle whatever the user asked for ("now" included).
                if !idle {
                    s.core.stage = UpdateStage::UpdateQueued as i32;
                    return Ok(self.emit(&s.core));
                }
                Ok(self.apply_core(&mut s))
            }
            UpdateKind::App => {
                if s.staged_app.is_none() {
                    return Err(err(
                        ErrorCode::ErrorNotAllowedInState,
                        "error.update.not_staged",
                    ));
                }
                if req.when() == ApplyWhen::Disconnected && !idle {
                    s.app.stage = UpdateStage::UpdateQueued as i32;
                    return Ok(self.emit(&s.app));
                }
                Ok(self.start_app(&mut s))
            }
            _ => Err(err(
                ErrorCode::ErrorInvalidArgument,
                "error.update.invalid_kind",
            )),
        }
    }

    /// Applies what was queued when the tunnel became idle.
    pub fn on_tunnel_idle(&self) {
        let mut s = self.lock();
        if s.core.stage == UpdateStage::UpdateQueued as i32 && s.staged_core.is_some() {
            self.apply_core(&mut s);
        }
        if s.app.stage == UpdateStage::UpdateQueued as i32 && s.staged_app.is_some() {
            self.start_app(&mut s);
        }
    }

    /// The installer is for the window to start (it asks for the permission). The
    /// release number is not used up yet: the installer can still fail.
    fn start_app(&self, s: &mut State) -> UpdateState {
        let staged = s.staged_app.as_ref().expect("checked by the caller");
        let note = format!("{} {}\n", staged.version, staged.sequence);
        let path = staged.path.to_string_lossy().into_owned();
        let _ = write_atomic(&self.staging_dir.join(PENDING_APP_FILE), note.as_bytes());
        s.app.stage = UpdateStage::UpdateApplying as i32;
        s.app.staged_installer = path;
        self.emit(&s.app)
    }

    /// Swaps the core. The old one is kept as `xray.prev.exe` (unless the user
    /// turned that off), and put back at once when the new one fails the handshake.
    fn apply_core(&self, s: &mut State) -> UpdateState {
        s.core.stage = UpdateStage::UpdateApplying as i32;
        self.emit(&s.core);
        let staged = s.staged_core.as_ref().expect("checked by the caller");
        let (staged_path, staged_version, staged_seq) =
            (staged.path.clone(), staged.version.clone(), staged.sequence);

        let cannot = |s: &mut State, key: &str| {
            s.core.stage = UpdateStage::UpdateCannotCheck as i32;
            s.core.failure_key = key.to_owned();
            self.emit(&s.core)
        };
        if let Some(validate) = &self.cfg.validate_core
            && validate(&staged_path).is_err()
        {
            return cannot(s, "error.update.config_test_failed");
        }
        let Ok(new_bytes) = std::fs::read(&staged_path) else {
            return cannot(s, "error.update.read_staged_failed");
        };

        let active = self.bin_dir.join("xray.exe");
        let prev = self.bin_dir.join("xray.prev.exe");
        let keep_prev = !(self.cfg.settings)().previous_core_off;
        let existing = std::fs::read(&active).ok();
        if let (Some(old), true) = (&existing, keep_prev) {
            let _ = write_atomic(&prev, old);
        }
        if write_atomic(&active, &new_bytes).is_err() {
            return cannot(s, "error.update.swap_failed");
        }

        // The handshake is checked with the core that is now in place. A core that
        // fails it is taken out again at once, and the release number is not used
        // up, so the same release can be tried again.
        if let Some(probe) = &self.cfg.probe_core
            && probe(&active).is_err()
        {
            s.core.current_version = s.core_version.clone();
            let put_back = match &existing {
                Some(old) => write_atomic(&active, old).is_ok(),
                None => true,
            };
            if put_back {
                s.core.stage = UpdateStage::UpdateRolledBack as i32;
                s.core.failure_key = "error.update.handshake_failed".into();
            } else {
                s.core.stage = UpdateStage::UpdateCannotCheck as i32;
                s.core.failure_key = "error.update.swap_failed".into();
            }
            return self.emit(&s.core);
        }

        if keep_prev {
            s.prev_core_version = s.core_version.clone();
        }
        s.core_version = staged_version;
        self.save_sequence(s, staged_seq);
        s.core.stage = UpdateStage::UpdateUpdated as i32;
        s.core.current_version = s.core_version.clone();
        s.core.failure_key.clear();
        let out = self.emit(&s.core);
        if let Some(told) = &self.cfg.on_core_version {
            told(&s.core_version);
        }
        out
    }

    /// Puts `xray.prev.exe` back as `xray.exe`.
    pub fn rollback_core(&self) -> Result<UpdateState, Error> {
        let mut s = self.lock();
        let Ok(prev_bytes) = std::fs::read(self.bin_dir.join("xray.prev.exe")) else {
            return Err(err(
                ErrorCode::ErrorNotAllowedInState,
                "error.update.no_previous_core",
            ));
        };
        if write_atomic(&self.bin_dir.join("xray.exe"), &prev_bytes).is_err() {
            return Err(err(
                ErrorCode::ErrorUpdateFailed,
                "error.update.rollback_failed",
            ));
        }
        if !s.prev_core_version.is_empty() {
            s.core_version = s.prev_core_version.clone();
        }
        s.core.stage = UpdateStage::UpdateRolledBack as i32;
        s.core.current_version = s.core_version.clone();
        s.core.failure_key.clear();
        let out = self.emit(&s.core);
        if let Some(told) = &self.cfg.on_core_version {
            told(&s.core_version);
        }
        Ok(out)
    }

    /// The pending app release becomes the current release number once the
    /// version that runs has reached it. An installer that never ran leaves the
    /// record, and the same release can be tried again.
    fn commit_pending_app(&self, s: &mut State) {
        let path = self.staging_dir.join(PENDING_APP_FILE);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        let fields: Vec<&str> = raw.split_whitespace().collect();
        let seq = match fields.as_slice() {
            [_, seq] => seq.parse::<u64>().ok(),
            _ => None,
        };
        let Some(seq) = seq else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        if update::compare_semver(&s.app_version, fields[0]).is_ge() {
            self.save_sequence(s, seq);
            let _ = std::fs::remove_file(&path);
        }
    }

    fn save_sequence(&self, s: &mut State, seq: u64) {
        if seq > s.sequence {
            s.sequence = seq;
            let _ = write_atomic(
                &self.staging_dir.join(SEQUENCE_FILE),
                format!("{seq}\n").as_bytes(),
            );
        }
    }
}

impl UpdateApi for Agent {
    fn handle(&self, cmd: &Cmd) -> Option<Response> {
        let done = match cmd {
            Cmd::CheckUpdate(_) => self.check_update(),
            Cmd::ApplyUpdate(req) => self.apply_update(req),
            Cmd::RollbackCore(_) => self.rollback_core(),
            Cmd::UpdateFileChunk(chunk) => self.file_chunk(chunk),
            _ => return None,
        };
        Some(Response {
            kind: Some(match done {
                Ok(state) => response::Kind::UpdateState(state),
                Err(e) => response::Kind::Error(e),
            }),
        })
    }

    fn on_tunnel_idle(&self) {
        Agent::on_tunnel_idle(self);
    }
}

#[cfg(test)]
mod tests;
