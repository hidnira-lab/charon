//! When the agent looks for updates and downloads them: a check when the service
//! starts and then once a day, a download of what the check found while the
//! tunnel is Up, and the removal of the previous core when that rule is off.

use super::{Agent, DOWNLOAD_TIMEOUT, MAX_UPLOAD_SIZE, PLATFORM_ID, artifact_kind, err};
use charon_core::proto::{Error, ErrorCode, UpdateKind, UpdateStage};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const CHECK_RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
const TICK_EVERY: Duration = Duration::from_secs(60);

impl Agent {
    /// Fetches the artifact the last verified manifest names for `kind` and stages
    /// it. The manifest was checked at check time and the digest is checked on
    /// arrival, so the network is never trusted for content. A failed download
    /// stays at "cannot check" until the next check.
    pub fn download(&self, kind: UpdateKind) -> Result<(), Error> {
        let (manifest, url) = {
            let mut s = self.lock();
            let available =
                Self::state_of(&mut s, kind).stage == UpdateStage::UpdateAvailable as i32;
            let Some((_, _, m)) = s.last_manifest.clone().filter(|_| available) else {
                return Err(err(
                    ErrorCode::ErrorNotAllowedInState,
                    "error.update.nothing_to_download",
                ));
            };
            let art = m
                .find_artifact(PLATFORM_ID, artifact_kind(kind))
                .ok()
                .filter(|a| a.size > 0 && a.size as usize <= MAX_UPLOAD_SIZE)
                .cloned();
            let Some(art) = art else {
                self.fail_download(&mut s, kind, "error.update.artifact_not_found");
                return Err(err(
                    ErrorCode::ErrorUpdateFailed,
                    "error.update.artifact_not_found",
                ));
            };
            let url = if art.url.is_empty() {
                format!(
                    "{}/{}",
                    self.cfg.base_url.trim().trim_end_matches('/'),
                    art.name
                )
            } else {
                art.url
            };
            let st = Self::state_of(&mut s, kind);
            st.stage = UpdateStage::UpdateDownloading as i32;
            st.progress_percent = 0;
            st.failure_key.clear();
            self.emit(st);
            (m, url)
        };

        let size = manifest
            .find_artifact(PLATFORM_ID, artifact_kind(kind))
            .map_or(0, |a| a.size as u64);
        // One byte over the exact size, so a longer file fails the size check
        // instead of being cut to length.
        let got = self.cfg.fetch.get(&url, size + 1, DOWNLOAD_TIMEOUT);

        let mut s = self.lock();
        match got {
            Err(_) => {
                self.fail_download(&mut s, kind, "error.update.download_failed");
                Err(err(
                    ErrorCode::ErrorUpdateFailed,
                    "error.update.download_failed",
                ))
            }
            Ok(bytes) => self.stage(&mut s, kind, &manifest, &bytes).map(|_| ()),
        }
    }

    fn fail_download(&self, s: &mut super::State, kind: UpdateKind, key: &str) {
        let st = Self::state_of(s, kind);
        st.stage = UpdateStage::UpdateCannotCheck as i32;
        st.failure_key = key.to_owned();
        self.emit(st);
    }

    /// One pass of the rules. `now` is passed in so a test needs no clock.
    pub fn tick(&self, now: Instant) {
        let settings = (self.cfg.settings)();
        if settings.previous_core_off {
            let _ = std::fs::remove_file(self.bin_dir.join("xray.prev.exe"));
        }

        let due = {
            let s = self.lock();
            let has_source = !self.cfg.base_url.trim().is_empty();
            !settings.update_check_off && has_source && s.next_check.is_none_or(|t| now >= t)
        };
        if due {
            let next = if self.check_update().is_err() {
                CHECK_RETRY_AFTER
            } else {
                CHECK_EVERY
            };
            self.lock().next_check = Some(now + next);
        }

        if settings.background_download_off || !(self.cfg.is_tunnel_up)() {
            return;
        }
        for kind in [UpdateKind::Core, UpdateKind::App] {
            let available =
                Self::state_of(&mut self.lock(), kind).stage == UpdateStage::UpdateAvailable as i32;
            if available {
                let _ = self.download(kind);
            }
        }
    }
}

/// Runs [`Agent::tick`] every minute on its own thread until stopped.
pub struct Runner {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Runner {
    pub fn start(agent: Arc<Agent>) -> Self {
        let stop: Arc<(Mutex<bool>, Condvar)> = Arc::default();
        let flag = stop.clone();
        let thread = thread::Builder::new()
            .name("charon-update".into())
            .spawn(move || {
                loop {
                    agent.tick(Instant::now());
                    let (lock, cv) = &*flag;
                    let stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    let (stopped, _) = cv
                        .wait_timeout_while(stopped, TICK_EVERY, |s| !*s)
                        .unwrap_or_else(|e| e.into_inner());
                    if *stopped {
                        return;
                    }
                }
            })
            .ok();
        Self { stop, thread }
    }

    pub fn stop(mut self) {
        *self.stop.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.stop.1.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
