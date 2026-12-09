//! A stand in for xray.exe, made only for the update end to end test. What it does is
//! written after its last byte by the test, as text, so one build makes both fakes:
//!
//!   CHARON-FAKE version=26.10.40 testfails=no
//!
//! `version` says that version. `run -test` accepts the config, or rejects it when
//! testfails=yes. `run` without -test starts and never opens a SOCKS port.
//! Windows ignores bytes after the end of an exe, so the file still runs.

use std::io::{Read, Seek, SeekFrom};

fn marker() -> String {
    let Ok(mut f) = std::env::current_exe().and_then(std::fs::File::open) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut tail = Vec::new();
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(200)));
    let _ = f.read_to_end(&mut tail);
    let text = String::from_utf8_lossy(&tail).into_owned();
    text.rfind("CHARON-FAKE ")
        .map(|i| text[i..].trim().to_owned())
        .unwrap_or_default()
}

fn field(marker: &str, key: &str) -> Option<String> {
    marker
        .split_whitespace()
        .find_map(|w| w.strip_prefix(&format!("{key}=")).map(str::to_owned))
}

fn main() {
    let marker = marker();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("version") {
        let v = field(&marker, "version").unwrap_or_else(|| "0.0.0".into());
        println!("Xray {v} (fake core for the update test)");
        return;
    }
    if args.iter().any(|a| a == "-test") {
        if field(&marker, "testfails").as_deref() == Some("yes") {
            eprintln!("Failed to start: the fake core rejects every config");
            std::process::exit(23);
        }
        println!("Configuration OK.");
        return;
    }
    std::thread::sleep(std::time::Duration::from_secs(600));
}
