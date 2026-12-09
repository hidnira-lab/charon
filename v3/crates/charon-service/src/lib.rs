//! The Windows service side of Charon: what the pure core cannot do by itself.
//! Only the parts that touch Windows are `cfg(windows)`; the rest is plain Rust
//! and tested everywhere.

/// The release version. `scripts/package-release.ps1` sets `CHARON_VERSION` when it
/// builds, so an installed 0.2.0 says 0.2.0 in Hello and compares itself with the
/// manifest correctly; a developer build says the version of the workspace.
pub const VERSION: &str = match option_env!("CHARON_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub mod clock;
#[cfg(windows)]
pub mod corecheck;
pub mod hub;
#[cfg(windows)]
pub mod icmp;
pub mod pipe;
#[cfg(windows)]
pub mod runtime;
#[cfg(windows)]
pub mod scm;
pub mod stats;
pub mod store;
#[cfg(windows)]
pub mod supervisor;
pub mod updater;
pub mod watch;
pub mod wfp;
pub mod xraylog;
