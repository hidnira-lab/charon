//! The Windows service side of Charon: what the pure core cannot do by itself.
//! Only the parts that touch Windows are `cfg(windows)`; the rest is plain Rust
//! and tested everywhere.

#[cfg(windows)]
pub mod icmp;
pub mod pipe;
pub mod stats;
pub mod store;
#[cfg(windows)]
pub mod supervisor;
pub mod wfp;
pub mod xraylog;
