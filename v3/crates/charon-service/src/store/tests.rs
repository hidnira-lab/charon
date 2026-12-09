use super::*;
use charon_core::proto::{QuotaLevel, Server};

/// Not encryption, only something that visibly changes the bytes.
struct Flip;
impl Cipher for Flip {
    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        Ok(plain.iter().map(|b| !b).collect())
    }
    fn decrypt(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        self.encrypt(sealed)
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("charon-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn sample_config() -> Config {
    Config {
        version: 7,
        servers: vec![Server {
            id: "SRV-01".into(),
            address: "192.0.2.10".into(),
            port: 443,
            ..Default::default()
        }],
        settings: Some(Settings {
            kill_switch: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn sample_quota() -> HashMap<String, Quota> {
    HashMap::from([(
        "SRV-01".to_string(),
        Quota {
            server_id: "SRV-01".into(),
            bytes_out: 11,
            bytes_in: 22,
            counted_bytes: 33,
            level: QuotaLevel::QuotaAmber as i32,
            period_start_ms: 1_700_000_000_000,
            resets_at_ms: 1_702_592_000_000,
        },
    )])
}

#[test]
fn a_first_run_starts_with_kill_switch_and_auto_reconnect_on() {
    let d = dir("first");
    let mut s = Store::with_cipher(&d, Box::new(Flip));
    let s0 = s.load_config().unwrap().unwrap().settings.unwrap();
    assert!(s0.kill_switch && s0.auto_reconnect && s0.allow_local_network);
    assert_eq!(s.load_saved().unwrap(), Saved::default());
    assert!(s.load_quotas().unwrap().is_empty());
}

#[test]
fn everything_survives_a_new_store_on_the_same_directory() {
    let d = dir("round");
    let mut s = Store::with_cipher(&d, Box::new(Flip));
    s.save_config(&sample_config()).unwrap();
    s.save_saved(&Saved {
        connected: true,
        active_server_id: "SRV-01".into(),
    })
    .unwrap();
    s.save_quotas(&sample_quota()).unwrap();

    let mut s = Store::with_cipher(&d, Box::new(Flip));
    assert_eq!(s.load_config().unwrap().unwrap(), sample_config());
    let saved = s.load_saved().unwrap();
    assert!(saved.connected);
    assert_eq!(saved.active_server_id, "SRV-01");
    assert_eq!(s.load_quotas().unwrap(), sample_quota());
}

#[test]
fn the_config_on_disk_is_sealed_and_no_temp_file_is_left() {
    let d = dir("sealed");
    let mut s = Store::with_cipher(&d, Box::new(Flip));
    s.save_config(&sample_config()).unwrap();
    let raw = std::fs::read(d.join("config.dpapi")).unwrap();
    assert!(
        !raw.windows(10).any(|w| w == b"192.0.2.10"),
        "address in clear"
    );
    assert!(!raw.starts_with(MAGIC), "header in clear");
    let names: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["config.dpapi"]);
}

#[test]
fn a_bad_header_or_a_newer_format_is_an_error_not_a_default() {
    let d = dir("header");
    std::fs::create_dir_all(&d).unwrap();
    let mut s = Store::with_cipher(&d, Box::new(Flip));

    let seal = |plain: &[u8]| Flip.encrypt(plain).unwrap();
    std::fs::write(d.join("config.dpapi"), seal(b"NOPE\0\0\0\x01")).unwrap();
    assert!(s.load_config().unwrap_err().contains("header"));

    let mut newer = MAGIC.to_vec();
    newer.extend(2u32.to_be_bytes());
    std::fs::write(d.join("config.dpapi"), seal(&newer)).unwrap();
    assert!(s.load_config().unwrap_err().contains("version 2"));

    std::fs::write(d.join("config.dpapi"), seal(b"CH")).unwrap();
    assert!(s.load_config().is_err(), "too short for a header");

    std::fs::write(d.join("saved.json"), b"{ not json").unwrap();
    assert!(s.load_saved().is_err());
}

#[test]
fn wipe_removes_all_three_files_and_a_second_wipe_is_fine() {
    let d = dir("wipe");
    let mut s = Store::with_cipher(&d, Box::new(Flip));
    s.save_config(&sample_config()).unwrap();
    s.save_saved(&Saved::default()).unwrap();
    s.save_quotas(&sample_quota()).unwrap();
    s.wipe().unwrap();
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    s.wipe().unwrap();
}

#[cfg(windows)]
#[test]
fn real_dpapi_round_trips_and_hides_the_text() {
    let c = dpapi::MachineScope;
    let sealed = c.encrypt(b"vless uuid 0000").unwrap();
    assert!(!sealed.windows(4).any(|w| w == b"uuid"));
    assert_eq!(c.decrypt(&sealed).unwrap(), b"vless uuid 0000");
    assert!(c.decrypt(b"").is_err());
    assert!(c.decrypt(b"not dpapi data at all").is_err());
}

/// The directory a v2 Go store wrote with `TestWriteForRust` (see the plan).
/// Run with `--ignored` and `CHARON_GO_STORE_DIR` set.
#[cfg(windows)]
#[test]
#[ignore]
fn reads_what_the_go_store_wrote() {
    let d = std::env::var("CHARON_GO_STORE_DIR").unwrap();
    let mut s = Store::new(d);
    assert_eq!(s.load_config().unwrap().unwrap(), sample_config());
    let saved = s.load_saved().unwrap();
    assert!(saved.connected && saved.active_server_id == "SRV-01");
    assert_eq!(s.load_quotas().unwrap(), sample_quota());
}

/// The other way: Rust writes, the Go store reads (`TestReadFromRust`).
#[cfg(windows)]
#[test]
#[ignore]
fn writes_what_the_go_store_reads() {
    let d = std::env::var("CHARON_RS_STORE_DIR").unwrap();
    let mut s = Store::new(d);
    s.save_config(&sample_config()).unwrap();
    s.save_saved(&Saved {
        connected: true,
        active_server_id: "SRV-01".into(),
    })
    .unwrap();
    s.save_quotas(&sample_quota()).unwrap();
}
