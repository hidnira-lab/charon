use super::*;
use charon_core::proto::UpdateKind as K;
use charon_core::update::{Artifact, Manifest, encode_hex, pack_bundle, sha256_hex};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const OLD_CORE: &[u8] = b"xray-core-26.3.27";
const NEW_CORE: &[u8] = b"xray-core-26.4.0-newer";
const INSTALLER: &[u8] = b"installer bytes";

struct Key(Ed25519KeyPair);

impl Key {
    fn new(seed: u8) -> Self {
        Self(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap())
    }
    fn public(&self) -> Vec<u8> {
        self.0.public_key().as_ref().to_vec()
    }
}

fn manifest(seq: u64, version: &str, core_version: &str, core: &[u8], app: &[u8]) -> Manifest {
    let art = |kind: &str, name: &str, data: &[u8]| Artifact {
        platform: PLATFORM_ID.into(),
        kind: kind.into(),
        name: name.into(),
        size: data.len() as i64,
        sha256: sha256_hex(data),
        url: String::new(),
    };
    Manifest {
        version: version.into(),
        min_version: "0.1.0".into(),
        sequence: seq,
        commit: "0000000".into(),
        core_version: core_version.into(),
        core_sha256: sha256_hex(core),
        artifacts: vec![
            art("core", "xray-windows-amd64.exe", core),
            art("app", "Charon-Setup.exe", app),
        ],
        ..Default::default()
    }
}

/// manifest bytes and the signature file Go writes (hex and a newline).
fn signed(key: &Key, m: &Manifest) -> (Vec<u8>, Vec<u8>) {
    let bytes = serde_json::to_vec_pretty(m).unwrap();
    let sig = format!("{}\n", encode_hex(key.0.sign(&bytes).as_ref())).into_bytes();
    (bytes, sig)
}

/// A release server in memory. A URL it does not know is a network error.
#[derive(Default)]
struct Site {
    files: Mutex<HashMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
}

impl Site {
    fn put(&self, name: &str, data: &[u8]) {
        self.files
            .lock()
            .unwrap()
            .insert(format!("https://example.com/r/{name}"), data.to_vec());
    }
    fn publish(&self, key: &Key, m: &Manifest, core: &[u8], app: &[u8]) {
        let (bytes, sig) = signed(key, m);
        self.put("manifest.json", &bytes);
        self.put("manifest.json.sig", &sig);
        self.put("xray-windows-amd64.exe", core);
        self.put("Charon-Setup.exe", app);
    }
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Fetch for Site {
    fn get(&self, url: &str, max: u64, _: Duration) -> Result<Vec<u8>, String> {
        self.asked.lock().unwrap().push(url.to_owned());
        let body = self
            .files
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .ok_or("no route to host")?;
        Ok(body[..body.len().min(max as usize)].to_vec())
    }
}

struct Rig {
    agent: Agent,
    site: Arc<Site>,
    key: Key,
    prog: PathBuf,
    data: PathBuf,
    idle: Arc<AtomicBool>,
    up: Arc<AtomicBool>,
    probe_ok: Arc<AtomicBool>,
    states: Arc<Mutex<Vec<UpdateState>>>,
    told: Arc<Mutex<Vec<String>>>,
    settings: Arc<Mutex<Settings>>,
    probed: Arc<AtomicU32>,
    _dirs: (tempdir::Dir, tempdir::Dir),
}

/// A temp folder that is removed at the end.
mod tempdir {
    use std::path::{Path, PathBuf};
    pub struct Dir(PathBuf);
    impl Dir {
        pub fn new(what: &str) -> Self {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!(
                "charon-v3-upd-{what}-{}-{}",
                std::process::id(),
                N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

impl Rig {
    fn new() -> Self {
        Self::with(|_| {})
    }

    fn with(tune: impl FnOnce(&mut Config)) -> Self {
        let (data_dir, prog_dir) = (tempdir::Dir::new("data"), tempdir::Dir::new("prog"));
        Self::over(
            data_dir,
            prog_dir,
            Arc::new(Site::default()),
            1,
            "0.1.0",
            tune,
        )
    }

    /// A new agent on the folders of an old one: a service restart.
    fn restart(old: Rig, app_version: &str) -> Rig {
        let Rig {
            site,
            _dirs: (d, p),
            ..
        } = old;
        Self::over(d, p, site, 1, app_version, |_| {})
    }

    fn over(
        data_dir: tempdir::Dir,
        prog_dir: tempdir::Dir,
        site: Arc<Site>,
        initial_sequence: u64,
        app_version: &str,
        tune: impl FnOnce(&mut Config),
    ) -> Self {
        let key = Key::new(7);
        let (data, prog) = (data_dir.path().to_path_buf(), prog_dir.path().to_path_buf());
        if !prog.join("xray.exe").exists() {
            std::fs::write(prog.join("xray.exe"), OLD_CORE).unwrap();
        }
        let (idle, up, probe_ok) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
        );
        let states: Arc<Mutex<Vec<UpdateState>>> = Arc::default();
        let told: Arc<Mutex<Vec<String>>> = Arc::default();
        let settings: Arc<Mutex<Settings>> = Arc::default();
        let probed = Arc::new(AtomicU32::new(0));

        let mut cfg = Config::new(&data, site.clone());
        cfg.bin_dir = Some(prog.clone());
        cfg.app_version = app_version.into();
        cfg.core_version = "26.3.27".into();
        cfg.initial_sequence = initial_sequence;
        cfg.trusted_keys = vec![key.public()];
        cfg.base_url = "https://example.com/r".into();
        cfg.is_tunnel_idle = {
            let i = idle.clone();
            Arc::new(move || i.load(Ordering::SeqCst))
        };
        cfg.is_tunnel_up = {
            let u = up.clone();
            Arc::new(move || u.load(Ordering::SeqCst))
        };
        cfg.settings = {
            let s = settings.clone();
            Arc::new(move || s.lock().unwrap().clone())
        };
        cfg.probe_core = {
            let (ok, n) = (probe_ok.clone(), probed.clone());
            Some(Arc::new(move |_| {
                n.fetch_add(1, Ordering::SeqCst);
                if ok.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err("no handshake".into())
                }
            }))
        };
        cfg.on_state = {
            let s = states.clone();
            Arc::new(move |st| s.lock().unwrap().push(st))
        };
        cfg.on_core_version = {
            let t = told.clone();
            Some(Arc::new(move |v| t.lock().unwrap().push(v.to_owned())))
        };
        tune(&mut cfg);
        Self {
            agent: Agent::new(cfg).unwrap(),
            site,
            key,
            prog,
            data,
            idle,
            up,
            probe_ok,
            states,
            told,
            settings,
            probed,
            _dirs: (data_dir, prog_dir),
        }
    }

    fn publish(&self, seq: u64) {
        let m = manifest(seq, "0.2.0", "26.4.0", NEW_CORE, INSTALLER);
        self.site.publish(&self.key, &m, NEW_CORE, INSTALLER);
    }

    fn bundle(&self, seq: u64, core: &[u8]) -> Vec<u8> {
        let m = manifest(seq, "0.2.0", "26.4.0", core, INSTALLER);
        let (bytes, sig) = signed(&self.key, &m);
        pack_bundle(&bytes, &sig, core)
    }

    fn stage_core(&self) {
        let up = self
            .agent
            .file_chunk(&chunk(K::Core, 0, self.bundle(2, NEW_CORE), true))
            .unwrap();
        assert_eq!(up.stage(), UpdateStage::UpdateReady);
    }

    fn apply(&self, kind: UpdateKind, when: ApplyWhen) -> Result<UpdateState, Error> {
        self.agent.apply_update(&ApplyUpdate {
            kind: kind as i32,
            when: when as i32,
        })
    }

    fn file(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.prog.join(name)).ok()
    }

    fn last_state(&self) -> UpdateState {
        self.states
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a state was sent")
    }
}

fn chunk(kind: UpdateKind, offset: u64, data: Vec<u8>, last: bool) -> UpdateFileChunk {
    UpdateFileChunk {
        kind: kind as i32,
        offset,
        data,
        last,
    }
}

fn key_of(e: &Error) -> &str {
    &e.message_key
}

// Checking.

#[test]
fn a_newer_release_is_available_for_both_and_the_same_one_is_up_to_date() {
    let r = Rig::new();
    r.publish(2);
    let app = r.agent.check_update().unwrap();
    assert_eq!(
        (app.stage(), app.new_version.as_str(), app.size_bytes),
        (
            UpdateStage::UpdateAvailable,
            "0.2.0",
            INSTALLER.len() as u64
        )
    );
    let core = r
        .states
        .lock()
        .unwrap()
        .iter()
        .find(|s| s.kind() == K::Core)
        .cloned()
        .unwrap();
    assert_eq!(
        (core.stage(), core.new_version.as_str()),
        (UpdateStage::UpdateAvailable, "26.4.0")
    );

    let same = Rig::new();
    let m = manifest(2, "0.1.0", "26.3.27", OLD_CORE, INSTALLER);
    same.site.publish(&same.key, &m, OLD_CORE, INSTALLER);
    assert_eq!(
        same.agent.check_update().unwrap().stage(),
        UpdateStage::UpdateUpToDate
    );
}

#[test]
fn a_check_that_cannot_be_trusted_says_why() {
    let r = Rig::new();
    // Nothing published: the server cannot be reached.
    assert_eq!(
        key_of(&r.agent.check_update().unwrap_err()),
        "error.update.unreachable"
    );
    assert_eq!(r.last_state().stage(), UpdateStage::UpdateCannotCheck);

    // Signed by a key nobody trusts.
    let m = manifest(2, "0.2.0", "26.4.0", NEW_CORE, INSTALLER);
    r.site.publish(&Key::new(9), &m, NEW_CORE, INSTALLER);
    assert_eq!(
        key_of(&r.agent.check_update().unwrap_err()),
        "error.update.signature_invalid"
    );

    // The signature file is missing.
    r.site.publish(&r.key, &m, NEW_CORE, INSTALLER);
    r.site
        .files
        .lock()
        .unwrap()
        .remove("https://example.com/r/manifest.json.sig");
    let e = r.agent.check_update().unwrap_err();
    assert_eq!(
        (key_of(&e), e.code()),
        (
            "error.update.signature_missing",
            ErrorCode::ErrorUpdateSignatureInvalid
        )
    );
}

#[test]
fn an_older_release_than_the_installed_one_is_a_rollback() {
    let r = Rig::with(|c| c.initial_sequence = 5);
    r.publish(4);
    assert_eq!(
        key_of(&r.agent.check_update().unwrap_err()),
        "error.update.rollback"
    );
}

#[test]
fn no_update_source_is_told_not_tried() {
    let r = Rig::with(|c| c.base_url = String::new());
    let st = r.agent.check_update().unwrap();
    assert_eq!(
        (st.stage(), st.failure_key.as_str()),
        (UpdateStage::UpdateCannotCheck, "error.update.no_source")
    );
    assert!(r.site.asked().is_empty());
}

#[test]
fn the_source_of_updates_is_the_default_or_what_the_administrator_set() {
    assert_eq!(manifest_base_url(""), DEFAULT_MANIFEST_BASE_URL);
    assert_eq!(
        manifest_base_url(" https://example.com/x/ "),
        "https://example.com/x"
    );
}

// A manual file.

#[test]
fn a_bundle_in_chunks_is_checked_and_staged() {
    let r = Rig::new();
    let bundle = r.bundle(2, NEW_CORE);
    let (a, b) = bundle.split_at(bundle.len() / 2);
    let mid = r
        .agent
        .file_chunk(&chunk(K::Core, 0, a.to_vec(), false))
        .unwrap();
    assert_eq!(mid.stage(), UpdateStage::UpdateDownloading);
    let done = r
        .agent
        .file_chunk(&chunk(K::Core, a.len() as u64, b.to_vec(), true))
        .unwrap();
    assert_eq!(
        (
            done.stage(),
            done.new_version.as_str(),
            done.progress_percent
        ),
        (UpdateStage::UpdateReady, "26.4.0", 100)
    );
    assert_eq!(
        std::fs::read(r.data.join("staging/xray-windows-amd64.exe")).unwrap(),
        NEW_CORE
    );
}

#[test]
fn a_bad_manual_file_is_refused_and_nothing_is_staged() {
    let r = Rig::new();
    // An artifact that is not what the signed manifest names.
    let mut tampered = r.bundle(2, NEW_CORE);
    let n = tampered.len();
    tampered[n - 1] ^= 1;
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 0, tampered, true))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.digest_mismatch");
    // A manifest signed by another key.
    let (m, g) = signed(
        &Key::new(9),
        &manifest(2, "0.2.0", "26.4.0", NEW_CORE, INSTALLER),
    );
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 0, pack_bundle(&m, &g, NEW_CORE), true))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.signature_invalid");
    // Not a bundle, and no check before it to cover it.
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 0, NEW_CORE.to_vec(), true))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.signature_missing");
    // A bundle that is cut short.
    let mut cut = r.bundle(2, NEW_CORE);
    cut.truncate(12);
    let e = r
        .agent
        .file_chunk(&chunk(
            K::Core,
            0,
            [&b"CHARONUP"[..], &cut[8..]].concat(),
            true,
        ))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.malformed_bundle");
    assert!(
        std::fs::read_dir(r.data.join("staging"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn chunks_must_follow_each_other_and_stay_small() {
    let r = Rig::new();
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 5, vec![1], false))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.unexpected_offset");
    r.agent
        .file_chunk(&chunk(K::Core, 0, vec![1, 2, 3], false))
        .unwrap();
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 9, vec![1], false))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.offset_mismatch");
    // The upload was dropped with that error: the next chunk has no upload to join.
    let e = r
        .agent
        .file_chunk(&chunk(K::Core, 3, vec![1], false))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.unexpected_offset");
    let e = r
        .agent
        .file_chunk(&chunk(K::Unspecified, 0, vec![1], false))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.invalid_kind");
    r.agent
        .file_chunk(&chunk(K::App, 0, vec![0; MAX_UPLOAD_SIZE], false))
        .unwrap();
    let e = r
        .agent
        .file_chunk(&chunk(K::App, MAX_UPLOAD_SIZE as u64, vec![0], false))
        .unwrap_err();
    assert_eq!(key_of(&e), "error.update.file_too_large");
}

#[test]
fn a_staged_name_cannot_leave_the_staging_folder() {
    let r = Rig::new();
    let mut m = manifest(2, "0.2.0", "26.4.0", NEW_CORE, INSTALLER);
    m.artifacts[0].name = "..\\..\\evil.exe".into();
    let (bytes, sig) = signed(&r.key, &m);
    r.agent
        .file_chunk(&chunk(
            K::Core,
            0,
            pack_bundle(&bytes, &sig, NEW_CORE),
            true,
        ))
        .unwrap();
    assert!(r.data.join("staging/evil.exe").exists());
    assert!(!r.data.join("evil.exe").exists());
}

// The core swap.

#[test]
fn a_core_is_swapped_the_old_one_is_kept_and_the_release_is_used_up() {
    let r = Rig::new();
    r.stage_core();
    let st = r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    assert_eq!(
        (st.stage(), st.current_version.as_str()),
        (UpdateStage::UpdateUpdated, "26.4.0")
    );
    assert_eq!(r.file("xray.exe").unwrap(), NEW_CORE);
    assert_eq!(r.file("xray.prev.exe").unwrap(), OLD_CORE);
    assert_eq!(*r.told.lock().unwrap(), ["26.4.0"]);
    assert_eq!(
        std::fs::read_to_string(r.data.join("staging/sequence.txt"))
            .unwrap()
            .trim(),
        "2"
    );
    assert_eq!(r.probed.load(Ordering::SeqCst), 1);
}

#[test]
fn with_the_tunnel_up_the_swap_waits_for_idle_even_when_asked_for_now() {
    let r = Rig::new();
    r.stage_core();
    r.idle.store(false, Ordering::SeqCst);
    let st = r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    assert_eq!(st.stage(), UpdateStage::UpdateQueued);
    assert_eq!(r.file("xray.exe").unwrap(), OLD_CORE);

    r.idle.store(true, Ordering::SeqCst);
    r.agent.on_tunnel_idle();
    assert_eq!(r.file("xray.exe").unwrap(), NEW_CORE);
    assert_eq!(r.last_state().stage(), UpdateStage::UpdateUpdated);
}

#[test]
fn a_core_that_fails_the_handshake_is_taken_out_and_the_release_is_not_used_up() {
    let r = Rig::new();
    r.stage_core();
    r.probe_ok.store(false, Ordering::SeqCst);
    let st = r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    assert_eq!(
        (st.stage(), st.failure_key.as_str()),
        (
            UpdateStage::UpdateRolledBack,
            "error.update.handshake_failed"
        )
    );
    assert_eq!(st.current_version, "26.3.27");
    assert_eq!(r.file("xray.exe").unwrap(), OLD_CORE);
    assert!(r.told.lock().unwrap().is_empty());
    assert!(
        !r.data.join("staging/sequence.txt").exists(),
        "the same release must be tried again"
    );
    // And it can be: the next try with a working handshake goes through.
    r.probe_ok.store(true, Ordering::SeqCst);
    assert_eq!(
        r.apply(K::Core, ApplyWhen::ApplyNow).unwrap().stage(),
        UpdateStage::UpdateUpdated
    );
}

#[test]
fn a_core_that_does_not_take_the_saved_configs_is_never_put_in_place() {
    let r = Rig::with(|c| c.validate_core = Some(Arc::new(|_| Err("rejected".into()))));
    r.stage_core();
    let st = r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    assert_eq!(
        (st.stage(), st.failure_key.as_str()),
        (
            UpdateStage::UpdateCannotCheck,
            "error.update.config_test_failed"
        )
    );
    assert_eq!(r.file("xray.exe").unwrap(), OLD_CORE);
    assert_eq!(r.probed.load(Ordering::SeqCst), 0);
}

#[test]
fn without_the_previous_core_rule_the_old_core_is_not_kept() {
    let r = Rig::new();
    r.settings.lock().unwrap().previous_core_off = true;
    r.stage_core();
    r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    assert!(r.file("xray.prev.exe").is_none());
    assert_eq!(
        r.agent.rollback_core().unwrap_err().code(),
        ErrorCode::ErrorNotAllowedInState
    );
}

#[test]
fn rollback_puts_the_previous_core_back_and_remembers_its_version_after_a_restart() {
    let r = Rig::new();
    r.stage_core();
    r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    let st = r.agent.rollback_core().unwrap();
    assert_eq!(
        (st.stage(), st.current_version.as_str()),
        (UpdateStage::UpdateRolledBack, "26.3.27")
    );
    assert_eq!(r.file("xray.exe").unwrap(), OLD_CORE);
    assert_eq!(*r.told.lock().unwrap(), ["26.4.0", "26.3.27"]);
}

#[test]
fn after_a_restart_the_version_of_the_previous_core_comes_from_the_file() {
    let r = Rig::with(|c| c.core_version_of = Some(Arc::new(|_| Some("25.1.1".into()))));
    std::fs::write(r.prog.join("xray.prev.exe"), OLD_CORE).unwrap();
    let mut cfg = Config::new(&r.data, r.site.clone());
    cfg.bin_dir = Some(r.prog.clone());
    cfg.core_version_of = Some(Arc::new(|_| Some("25.1.1".into())));
    let reopened = Agent::new(cfg).unwrap();
    assert_eq!(reopened.rollback_core().unwrap().current_version, "25.1.1");
}

// The release number.

#[test]
fn the_release_number_survives_a_restart_so_an_old_manifest_stays_refused() {
    let r = Rig::new();
    r.stage_core();
    r.apply(K::Core, ApplyWhen::ApplyNow).unwrap();
    let r = Rig::restart(r, "0.1.0");
    r.publish(1);
    assert_eq!(
        key_of(&r.agent.check_update().unwrap_err()),
        "error.update.rollback"
    );
    r.publish(2);
    assert!(
        r.agent.check_update().is_ok(),
        "the installed release itself is not a downgrade"
    );
}

// The app installer.

fn stage_app(r: &Rig) {
    r.publish(2);
    r.agent.check_update().unwrap();
    r.agent.download(K::App).unwrap();
}

#[test]
fn an_app_update_hands_the_installer_over_and_keeps_the_number_until_it_ran() {
    let r = Rig::new();
    stage_app(&r);
    let st = r.apply(K::App, ApplyWhen::ApplyNow).unwrap();
    assert_eq!(st.stage(), UpdateStage::UpdateApplying);
    assert!(
        st.staged_installer.ends_with("Charon-Setup.exe"),
        "{}",
        st.staged_installer
    );
    assert!(!r.data.join("staging/sequence.txt").exists());
    assert_eq!(
        std::fs::read_to_string(r.data.join("staging/pending-app.txt"))
            .unwrap()
            .trim(),
        "0.2.0 2"
    );

    // The installer never ran: the same version starts again, the record stays.
    let same = Rig::restart(r, "0.1.0");
    assert!(same.data.join("staging/pending-app.txt").exists());
    assert!(!same.data.join("staging/sequence.txt").exists());
    // The new version runs: the release is used up and the record is gone.
    let newer = Rig::restart(same, "0.2.0");
    assert!(!newer.data.join("staging/pending-app.txt").exists());
    assert_eq!(
        std::fs::read_to_string(newer.data.join("staging/sequence.txt"))
            .unwrap()
            .trim(),
        "2"
    );
}

#[test]
fn an_app_update_for_when_disconnected_is_queued_and_starts_when_idle() {
    let r = Rig::new();
    stage_app(&r);
    r.idle.store(false, Ordering::SeqCst);
    assert_eq!(
        r.apply(K::App, ApplyWhen::Disconnected).unwrap().stage(),
        UpdateStage::UpdateQueued
    );
    assert!(!r.data.join("staging/pending-app.txt").exists());
    r.idle.store(true, Ordering::SeqCst);
    r.agent.on_tunnel_idle();
    assert_eq!(r.last_state().stage(), UpdateStage::UpdateApplying);
}

#[test]
fn nothing_staged_means_nothing_to_apply() {
    let r = Rig::new();
    for kind in [K::Core, K::App] {
        let e = r.apply(kind, ApplyWhen::ApplyNow).unwrap_err();
        assert_eq!(key_of(&e), "error.update.not_staged");
    }
    assert_eq!(
        key_of(&r.apply(K::Unspecified, ApplyWhen::ApplyNow).unwrap_err()),
        "error.update.invalid_kind"
    );
}

#[test]
fn a_damaged_pending_record_is_dropped() {
    let d = tempdir::Dir::new("pend");
    let record = d.path().join("staging/pending-app.txt");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, "garbage").unwrap();
    let r = Rig::over(
        d,
        tempdir::Dir::new("pendp"),
        Arc::new(Site::default()),
        1,
        "0.1.0",
        |_| {},
    );
    assert!(!record.exists());
    assert!(!r.data.join("staging/sequence.txt").exists());
}

// The schedule.

#[test]
fn a_download_needs_an_available_update() {
    let r = Rig::new();
    assert_eq!(
        key_of(&r.agent.download(K::Core).unwrap_err()),
        "error.update.nothing_to_download"
    );
}

#[test]
fn a_download_that_does_not_match_the_manifest_is_refused() {
    let r = Rig::new();
    r.publish(2);
    r.site
        .put("xray-windows-amd64.exe", b"something else entirely!");
    r.agent.check_update().unwrap();
    assert_eq!(
        key_of(&r.agent.download(K::Core).unwrap_err()),
        "error.update.digest_mismatch"
    );
    // And one that cannot be fetched.
    r.site
        .files
        .lock()
        .unwrap()
        .remove("https://example.com/r/xray-windows-amd64.exe");
    r.agent.check_update().unwrap();
    assert_eq!(
        key_of(&r.agent.download(K::Core).unwrap_err()),
        "error.update.download_failed"
    );
    // A file longer than the manifest says is cut one byte over, so it fails the size check.
    r.site
        .put("xray-windows-amd64.exe", &[NEW_CORE, b"!!!"].concat());
    r.agent.check_update().unwrap();
    assert_eq!(
        key_of(&r.agent.download(K::Core).unwrap_err()),
        "error.update.digest_mismatch"
    );
}

#[test]
fn the_tick_checks_once_a_day_and_downloads_only_while_up() {
    let r = Rig::new();
    r.publish(2);
    let t0 = Instant::now();
    r.agent.tick(t0);
    let manifests = |r: &Rig| {
        r.site
            .asked()
            .iter()
            .filter(|u| u.ends_with("manifest.json"))
            .count()
    };
    assert_eq!(manifests(&r), 1);
    // Tunnel not up: found, not downloaded.
    assert!(!r.site.asked().iter().any(|u| u.ends_with(".exe")));
    r.agent.tick(t0 + Duration::from_secs(3600));
    assert_eq!(manifests(&r), 1, "one check a day");

    r.up.store(true, Ordering::SeqCst);
    r.agent.tick(t0 + Duration::from_secs(3601));
    assert!(r.data.join("staging/xray-windows-amd64.exe").exists());
    assert!(r.data.join("staging/Charon-Setup.exe").exists());

    r.agent.tick(t0 + Duration::from_secs(24 * 3600 + 1));
    assert_eq!(manifests(&r), 2);
}

#[test]
fn a_failed_check_is_tried_again_after_fifteen_minutes() {
    let r = Rig::new();
    let t0 = Instant::now();
    r.agent.tick(t0);
    let n = r.site.asked().len();
    r.agent.tick(t0 + Duration::from_secs(14 * 60));
    assert_eq!(r.site.asked().len(), n);
    r.agent.tick(t0 + Duration::from_secs(15 * 60));
    assert!(r.site.asked().len() > n);
}

#[test]
fn the_user_rules_switch_the_checks_and_the_downloads_off() {
    let r = Rig::new();
    r.publish(2);
    r.settings.lock().unwrap().update_check_off = true;
    r.agent.tick(Instant::now());
    assert!(r.site.asked().is_empty());

    r.settings.lock().unwrap().update_check_off = false;
    r.settings.lock().unwrap().background_download_off = true;
    r.up.store(true, Ordering::SeqCst);
    r.agent.tick(Instant::now());
    assert!(!r.data.join("staging/xray-windows-amd64.exe").exists());
}

#[test]
fn turning_the_previous_core_rule_off_removes_the_old_core() {
    let r = Rig::new();
    std::fs::write(r.prog.join("xray.prev.exe"), OLD_CORE).unwrap();
    r.settings.lock().unwrap().previous_core_off = true;
    r.agent.tick(Instant::now());
    assert!(r.file("xray.prev.exe").is_none());
}

#[test]
fn the_runner_checks_at_start_and_stops_when_asked() {
    let r = Rig::new();
    r.publish(2);
    let agent = Arc::new(r.agent);
    let runner = Runner::start(agent.clone());
    let end = Instant::now() + Duration::from_secs(5);
    while r.site.asked().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!r.site.asked().is_empty(), "no check at start");
    runner.stop();
}
