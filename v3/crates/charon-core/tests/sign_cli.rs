//! The release tool, run as a program the way the release script runs it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn tool(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_charon-sign"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let out = tool(dir, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn fails(dir: &Path, args: &[&str]) -> String {
    let out = tool(dir, args);
    assert!(!out.status.success(), "{args:?} should fail");
    String::from_utf8(out.stderr).unwrap()
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "charon-sign-cli-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Key, two release files and a manifest naming both.
fn release(d: &Path) -> String {
    let public = ok(d, &["keygen"]);
    std::fs::write(d.join("Charon-Setup-0.2.0.exe"), b"installer bytes").unwrap();
    std::fs::write(d.join("xray-windows-amd64.exe"), b"core bytes").unwrap();
    ok(
        d,
        &[
            "manifest",
            "-version",
            "0.2.0",
            "-sequence",
            "4",
            "-core-version",
            "26.11.0",
            "-core-file",
            "xray-windows-amd64.exe",
            "-artifact",
            "windows-amd64:app:Charon-Setup-0.2.0.exe",
            "-artifact",
            "windows-amd64:core:xray-windows-amd64.exe",
        ],
    );
    public
        .trim()
        .strip_prefix("PUBLIC_KEY=")
        .unwrap()
        .to_owned()
}

#[test]
fn keygen_manifest_sign_verify_and_bundle_work_together() {
    let d = Dir::new();
    let public = release(&d.0);
    ok(&d.0, &["sign"]);
    let said = ok(&d.0, &["verify", "-pub", &public, "-current-sequence", "3"]);
    assert_eq!(said.trim(), "verified version=0.2.0 sequence=4 artifacts=2");

    // The private key is 64 bytes of hex, as the Go tool writes it.
    assert_eq!(
        std::fs::read_to_string(d.0.join("charon-release.key"))
            .unwrap()
            .trim()
            .len(),
        128
    );

    let said = ok(&d.0, &["bundle", "-artifact", "xray-windows-amd64.exe"]);
    assert!(
        said.starts_with("bundle=xray-windows-amd64.exe.charonup bytes="),
        "{said}"
    );
    let packed = std::fs::read(d.0.join("xray-windows-amd64.exe.charonup")).unwrap();
    assert_eq!(&packed[..8], b"CHARONUP");
}

#[test]
fn a_signature_by_another_key_or_for_a_changed_manifest_does_not_verify() {
    let d = Dir::new();
    let public = release(&d.0);
    ok(&d.0, &["sign"]);

    let other = Dir::new();
    let other_public = ok(&other.0, &["keygen"]);
    let other_public = other_public.trim().strip_prefix("PUBLIC_KEY=").unwrap();
    assert!(fails(&d.0, &["verify", "-pub", other_public]).contains("verify failed"));

    let manifest = std::fs::read_to_string(d.0.join("manifest.json")).unwrap();
    std::fs::write(
        d.0.join("manifest.json"),
        manifest.replace("0.2.0", "9.9.9"),
    )
    .unwrap();
    assert!(fails(&d.0, &["verify", "-pub", &public]).contains("signature verification failed"));
}

#[test]
fn a_replay_of_an_older_release_is_refused_by_the_sequence() {
    let d = Dir::new();
    let public = release(&d.0);
    ok(&d.0, &["sign"]);
    let said = fails(&d.0, &["verify", "-pub", &public, "-current-sequence", "5"]);
    assert!(said.contains("older"), "{said}");
}

#[test]
fn the_bundle_refuses_a_file_the_manifest_does_not_name_or_that_changed() {
    let d = Dir::new();
    release(&d.0);
    ok(&d.0, &["sign"]);
    std::fs::write(d.0.join("other.exe"), b"x").unwrap();
    assert!(fails(&d.0, &["bundle", "-artifact", "other.exe"]).contains("not listed"));
    std::fs::write(d.0.join("xray-windows-amd64.exe"), b"core bytez").unwrap();
    assert!(
        fails(&d.0, &["bundle", "-artifact", "xray-windows-amd64.exe"]).contains("does not match")
    );
    assert!(fails(&d.0, &["bundle"]).contains("requires -artifact"));
}

#[test]
fn mistakes_are_errors_and_no_file_is_left_half_written() {
    let d = Dir::new();
    assert!(fails(&d.0, &["manifest"]).contains("-core-file or -core-sha256"));
    assert!(fails(&d.0, &["manifest", "-core-sha256", "abc"]).contains("validate manifest"));
    assert!(!d.0.join("manifest.json").exists());
    assert!(fails(&d.0, &["manifest", "-nope", "x"]).contains("unknown flag"));
    assert!(
        fails(
            &d.0,
            &[
                "manifest",
                "-core-sha256",
                &"a".repeat(64),
                "-artifact",
                "bad"
            ]
        )
        .contains("platform:kind:path")
    );
    assert!(fails(&d.0, &["sign"]).contains("read private key"));
    assert!(tool(&d.0, &[]).status.code() == Some(2));
    assert!(tool(&d.0, &["frobnicate"]).status.code() == Some(2));
}
