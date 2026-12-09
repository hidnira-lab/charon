//! The Windows service side of Charon: what the pure core cannot do by itself.
//! Only the parts that touch Windows are `cfg(windows)`; the rest is plain Rust
//! and tested everywhere.

pub mod pipe;
pub mod store;
