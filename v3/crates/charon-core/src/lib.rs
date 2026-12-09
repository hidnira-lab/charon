//! charon core: the pure, platform free part of Charon.

pub mod diag;
pub mod driver;
pub mod import;
pub mod ipc;
pub mod logbuf;
pub mod machine;
pub mod quota;
pub mod scenario;
pub mod update;
pub mod verify;
pub mod xrayconfig;

#[allow(clippy::all)] // generated code
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/charon.v1.rs"));
    include!(concat!(env!("OUT_DIR"), "/charon.v1.serde.rs"));
}

#[cfg(test)]
mod tests {
    use super::proto::Envelope;
    use prost::Message;

    /// Every golden fixture written by the Go core decodes, and encodes back to
    /// the same bytes. A failure here means the Rust and Go wire formats differ.
    #[test]
    fn golden_fixtures_round_trip() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto/fixtures/v1");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            let env = Envelope::decode(bytes.as_slice()).unwrap();
            assert_eq!(env.encode_to_vec(), bytes, "{}", path.display());
            n += 1;
        }
        assert_eq!(n, 11);
    }
}
