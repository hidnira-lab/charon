//! `charon-sign`: the offline release tool. Makes the key pair, builds
//! `manifest.json` from the release files, signs it, checks a signature, and packs
//! a `.charonup` file for "Update from a file". The private key never leaves the
//! machine this runs on. Same commands and file formats as the Go tool of v2.

use charon_core::update::{self, Artifact, Manifest, Verifier};
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;

/// One of the commands below.
type Command = fn(&Flags) -> Result<String, String>;

const USAGE: &str = "Usage: charon-sign <command> [flags]

Commands:
  keygen    Generate an offline Ed25519 key pair for release manifest signing
  manifest  Build manifest.json from release artifact files
  sign      Create a detached Ed25519 signature (manifest.json.sig)
  verify    Verify a manifest.json and its detached signature
  bundle    Pack manifest, signature and one artifact into a .charonup file for
            \"Update from a file\" (run it after signing)";

/// `-name value`, `--name value` and `--name=value`. Only `manifest` takes `-artifact`
/// more than once.
struct Flags {
    one: HashMap<String, String>,
    artifacts: Vec<String>,
}

impl Flags {
    fn parse(args: &[String], repeating: &str) -> Result<Self, String> {
        let mut flags = Self {
            one: HashMap::new(),
            artifacts: vec![],
        };
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            let name = arg.trim_start_matches('-');
            if name.len() == arg.len() {
                return Err(format!("unexpected argument {arg:?}"));
            }
            let (name, value) = match name.split_once('=') {
                Some((n, v)) => (n, v.to_owned()),
                None => (
                    name,
                    it.next()
                        .cloned()
                        .ok_or_else(|| format!("{arg} needs a value"))?,
                ),
            };
            if name == repeating {
                flags.artifacts.push(value);
            } else {
                flags.one.insert(name.to_owned(), value);
            }
        }
        Ok(flags)
    }

    fn get<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.one.get(name).map_or(default, String::as_str)
    }

    fn known(&self, allowed: &[&str]) -> Result<(), String> {
        match self.one.keys().find(|k| !allowed.contains(&k.as_str())) {
            Some(k) => Err(format!("unknown flag -{k}")),
            None => Ok(()),
        }
    }
}

fn read(path: &str, what: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("read {what} {path}: {e}"))
}

fn write(path: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("write {path}: {e}"))
}

fn base_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn keygen(f: &Flags) -> Result<String, String> {
    f.known(&["priv", "pub"])?;
    let (private, public) = update::generate_keypair();
    write(
        f.get("priv", "charon-release.key"),
        format!("{private}\n").as_bytes(),
    )?;
    write(
        f.get("pub", "charon-release.pub"),
        format!("{public}\n").as_bytes(),
    )?;
    Ok(format!("PUBLIC_KEY={public}"))
}

fn manifest(f: &Flags) -> Result<String, String> {
    f.known(&[
        "version",
        "min-version",
        "sequence",
        "commit",
        "notes-url",
        "core-version",
        "core-file",
        "core-sha256",
        "out",
    ])?;
    let core_sha = match f.get("core-file", "") {
        "" => f.get("core-sha256", "").trim().to_owned(),
        path => update::sha256_hex(&read(path, "core-file")?),
    };
    if core_sha.is_empty() {
        return Err("manifest requires either -core-file or -core-sha256".into());
    }
    let mut artifacts = vec![];
    for spec in &f.artifacts {
        let mut parts = spec.splitn(3, ':');
        let (Some(platform), Some(kind), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "invalid -artifact {spec:?} (expected platform:kind:path)"
            ));
        };
        let data = read(path, "artifact")?;
        artifacts.push(Artifact {
            platform: platform.into(),
            kind: kind.into(),
            name: base_name(path),
            size: data.len() as i64,
            sha256: update::sha256_hex(&data),
            url: String::new(),
        });
    }
    let m = Manifest {
        version: f.get("version", "0.1.0").into(),
        min_version: f.get("min-version", "0.1.0").into(),
        sequence: f
            .get("sequence", "1")
            .parse()
            .map_err(|_| "-sequence must be a number")?,
        commit: f.get("commit", "unknown").into(),
        release_notes_url: f.get("notes-url", "").into(),
        core_version: f.get("core-version", "26.10.31").into(),
        core_sha256: core_sha,
        artifacts,
    };
    update::validate_manifest(&m).map_err(|e| format!("validate manifest: {e}"))?;
    let mut raw = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
    raw.push(b'\n');
    let out = f.get("out", "manifest.json");
    write(out, &raw)?;
    Ok(format!("manifest={out}"))
}

fn sign(f: &Flags) -> Result<String, String> {
    f.known(&["key", "in", "out"])?;
    let input = f.get("in", "manifest.json");
    let out = match f.get("out", "") {
        "" => format!("{input}.sig"),
        o => o.to_owned(),
    };
    let key = String::from_utf8(read(f.get("key", "charon-release.key"), "private key")?)
        .map_err(|_| "the private key file is not text")?;
    let sig = update::sign_manifest(&read(input, "manifest")?, &key).map_err(|_| {
        format!(
            "invalid Ed25519 private key in {}",
            f.get("key", "charon-release.key")
        )
    })?;
    write(&out, &sig)?;
    Ok(format!("signature={out}"))
}

fn verify(f: &Flags) -> Result<String, String> {
    f.known(&["pub", "in", "sig", "current-sequence", "current-version"])?;
    let input = f.get("in", "manifest.json");
    let sig_path = match f.get("sig", "") {
        "" => format!("{input}.sig"),
        s => s.to_owned(),
    };
    let keys: Vec<Vec<u8>> = match f.get("pub", "").trim() {
        "" => vec![],
        hex => vec![
            update::decode_hex(hex)
                .filter(|k| k.len() == 32)
                .ok_or("invalid -pub hex key")?,
        ],
    };
    let m = update::verify_manifest(
        &read(input, "manifest")?,
        &read(&sig_path, "signature")?,
        &Verifier {
            trusted_keys: &keys,
            current_sequence: f
                .get("current-sequence", "0")
                .parse()
                .map_err(|_| "-current-sequence must be a number")?,
            current_version: f.get("current-version", "0.1.0"),
        },
    )
    .map_err(|e| format!("verify failed: {e}"))?;
    Ok(format!(
        "verified version={} sequence={} artifacts={}",
        m.version,
        m.sequence,
        m.artifacts.len()
    ))
}

/// Packs the three files after checking that the artifact is one the manifest
/// names, with the exact size and sha256. The service checks the signature on the
/// user's machine, so this only guards against packing the wrong file at release time.
fn bundle(f: &Flags) -> Result<String, String> {
    f.known(&["manifest", "sig", "artifact", "out"])?;
    let artifact = f.get("artifact", "");
    if artifact.is_empty() {
        return Err("bundle requires -artifact".into());
    }
    let manifest_path = f.get("manifest", "manifest.json");
    let sig_path = match f.get("sig", "") {
        "" => format!("{manifest_path}.sig"),
        s => s.to_owned(),
    };
    let out = match f.get("out", "") {
        "" => format!("{artifact}.charonup"),
        o => o.to_owned(),
    };
    let manifest_bytes = read(manifest_path, "manifest")?;
    let sig = read(&sig_path, "signature")?;
    let data = read(artifact, "artifact")?;
    let m: Manifest =
        serde_json::from_slice(&manifest_bytes).map_err(|e| format!("parse manifest: {e}"))?;
    let name = base_name(artifact);
    let listed = m
        .artifacts
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| format!("{name} is not listed in the manifest"))?;
    update::verify_artifact(&data, listed)
        .map_err(|e| format!("{name} does not match the manifest: {e}"))?;
    let packed = update::pack_bundle(&manifest_bytes, &sig, &data);
    write(&out, &packed)?;
    Ok(format!("bundle={out} bytes={}", packed.len()))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let (run, repeating): (Command, &str) = match command.as_str() {
        "keygen" => (keygen, ""),
        "manifest" => (manifest, "artifact"),
        "sign" => (sign, ""),
        "verify" => (verify, ""),
        "bundle" => (bundle, ""),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match Flags::parse(rest, repeating).and_then(|f| run(&f)) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("charon-sign: {e}");
            ExitCode::FAILURE
        }
    }
}
