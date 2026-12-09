//! The Windows service side of Charon: what the pure core cannot do by itself.
//! Only the parts that touch Windows are `cfg(windows)`; the rest is plain Rust
//! and tested everywhere.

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
