//! Watches the network while the tunnel is Up: is the TUN adapter still there,
//! and did anything else about the network change. Ported from
//! `watchNetworkLoop` and `snapshotInterfaces` in
//! `v2/platform/windows/service/service_windows.go`.
//!
//! This file holds the rule; `win` reads the adapters.

#[cfg(windows)]
pub mod win;

/// What the adapters looked like at one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The TUN adapter exists and is up.
    pub tun_present: bool,
    /// Every other adapter that is up (not loopback) with its addresses. Two
    /// equal signatures mean the network did not change.
    pub sig: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    Nothing,
    /// The adapter is gone: the machine treats it like Xray exiting.
    TunLost,
    /// Some other adapter or address changed: a short verification follows.
    NetworkChanged,
}

#[derive(Default)]
pub struct NetWatch {
    prev: String,
}

impl NetWatch {
    /// One look. Only an Up tunnel is watched; anywhere else the memory of the
    /// last signature is cleared, so the first look after a connect compares
    /// with nothing. `None` is a look that failed: it says nothing, and the
    /// memory is kept. (The Go service read a failure as an empty signature,
    /// which counted as a change.) An empty signature that WAS read is real: no
    /// other adapter is up any more.
    pub fn observe(&mut self, up: bool, snap: Option<&Snapshot>) -> Observed {
        if !up {
            self.prev.clear();
            return Observed::Nothing;
        }
        let Some(snap) = snap else {
            return Observed::Nothing;
        };
        if !snap.tun_present {
            self.prev.clear();
            return Observed::TunLost;
        }
        let changed = !self.prev.is_empty() && snap.sig != self.prev;
        self.prev.clone_from(&snap.sig);
        if changed {
            Observed::NetworkChanged
        } else {
            Observed::Nothing
        }
    }
}

#[cfg(test)]
mod tests;
