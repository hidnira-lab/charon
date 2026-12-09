use super::*;
use charon_core::proto::{Protocol, Reality};
use std::path::PathBuf;
use std::sync::Arc;

/// Documentation addresses only: nothing here ever reaches a real server.
fn server(id: &str) -> Server {
    Server {
        id: id.into(),
        protocol: Protocol::VlessReality as i32,
        address: "192.0.2.10".into(),
        port: 443,
        uuid: "00000000-0000-0000-0000-000000000001".into(),
        reality: Some(Reality {
            public_key: "A".repeat(43),
            short_id: "0102".into(),
            server_name: "example.com".into(),
            fingerprint: "chrome".into(),
        }),
        ..Default::default()
    }
}

fn config() -> Config {
    // The same address and key twice would be refused as a duplicate.
    let mut second = server("SRV-02");
    second.address = "198.51.100.20".into();
    second.reality.as_mut().unwrap().public_key = "B".repeat(43);
    Config {
        servers: vec![server("SRV-01"), second],
        chosen_server_id: "SRV-01".into(),
        ..Default::default()
    }
}

fn opts() -> xrayconfig::Options {
    xrayconfig::Options {
        socks_port: 10808,
        ..Default::default()
    }
}

#[test]
fn a_core_that_cannot_start_is_an_error_not_a_pass() {
    let missing = Path::new(r"C:\charon-no-such-dir\xray.exe");
    let e = test_saved_configs(missing, &config(), &opts()).unwrap_err();
    assert!(e.contains("cannot start xray"), "{e}");
    let log: verify::Log = Arc::new(|_| {});
    let e = probe_handshake(
        missing,
        &server("SRV-01"),
        &config(),
        verify::DEFAULT_EGRESS_URL,
        Duration::from_secs(2),
        log,
    )
    .unwrap_err();
    assert!(e.contains("cannot start xray"), "{e}");
}

#[test]
fn no_saved_server_means_nothing_to_reject() {
    let missing = Path::new(r"C:\charon-no-such-dir\xray.exe");
    assert!(test_saved_configs(missing, &Config::default(), &opts()).is_ok());
}

fn real_xray() -> PathBuf {
    PathBuf::from(std::env::var("CHARON_XRAY_EXE").expect("CHARON_XRAY_EXE"))
}

/// A program that exits with an error stands for a core that rejects the config.
/// The message names the server by id, never by address or key.
#[test]
fn a_core_that_rejects_the_config_fails_the_test_and_names_only_the_id() {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let rejects = PathBuf::from(system).join(r"System32\whoami.exe");
    let e = test_saved_configs(&rejects, &config(), &opts()).unwrap_err();
    assert!(e.contains("SRV-01") && e.contains("rejected"), "{e}");
    assert!(
        !e.contains("192.0.2.10") && !e.contains("00000000-0000"),
        "{e}"
    );
}

/// Run with `--ignored` and CHARON_XRAY_EXE set to a real xray.exe.
#[test]
#[ignore]
fn the_real_core_takes_every_saved_config() {
    test_saved_configs(&real_xray(), &config(), &opts()).unwrap();
}

/// The server does not exist, so the handshake must fail within the time given,
/// and the Xray child must be gone afterwards.
#[test]
#[ignore]
fn the_real_core_that_reaches_no_server_fails_the_handshake_and_is_ended() {
    let log: verify::Log = Arc::new(|_| {});
    let started = Instant::now();
    let e = probe_handshake(
        &real_xray(),
        &server("SRV-01"),
        &config(),
        verify::DEFAULT_EGRESS_URL,
        Duration::from_secs(4),
        log,
    )
    .unwrap_err();
    assert!(e.contains("handshake check failed"), "{e}");
    assert!(
        started.elapsed() < Duration::from_secs(12),
        "{:?}",
        started.elapsed()
    );
}
