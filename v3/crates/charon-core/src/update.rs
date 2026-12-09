//! The signed release manifest: detached Ed25519 signature with two keys (one
//! may be the next one in line), a sequence number that only goes up, and
//! SHA-256 and size of every artifact. Ported from `v2/core/update/manifest.go`.
//!
//! Pure: bytes in, verdict out. No file, no network.

use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

/// manifest.json is never bigger than this.
pub const MAX_MANIFEST_SIZE: usize = 256 * 1024;
/// The signature file is a few hundred bytes at most.
pub const MAX_SIGNATURE_SIZE: usize = 4096;
/// First 8 bytes of a manual update bundle (manifest, signature, artifact).
pub const BUNDLE_MARKER: &[u8; 8] = b"CHARONUP";

/// The release key, and the one prepared to replace it. Public keys only.
pub const DEFAULT_PRIMARY_PUBLIC_KEY: &str =
    "5209e24488f6bd506e2397058cfb76ac8a6413bcf94d0802ce45f401a9e49fab";
pub const DEFAULT_NEXT_PUBLIC_KEY: &str =
    "041fe0a250c38b22c4c4662ee4d104a8f3d2d9b5bd995b8e528def3a3bcca4b4";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidSignature,
    MalformedManifest,
    /// The manifest is of an older release than the one installed.
    SequenceRollback,
    /// The installed version is older than the manifest allows updating from.
    VersionTooOld,
    ArtifactNotFound,
    SizeMismatch,
    DigestMismatch,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::InvalidSignature => "manifest signature verification failed",
            Error::MalformedManifest => "malformed release manifest",
            Error::SequenceRollback => "manifest sequence number is older than the current one",
            Error::VersionTooOld => "installed version is older than the manifest min_version",
            Error::ArtifactNotFound => "no matching artifact in the manifest",
            Error::SizeMismatch => "artifact size does not match the manifest",
            Error::DigestMismatch => "artifact sha256 does not match the manifest",
        })
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Artifact {
    /// "windows-amd64", "android-arm64", ...
    pub platform: String,
    /// "app", "core", "sync-server"
    pub kind: String,
    pub name: String,
    pub size: i64,
    /// Lowercase hex.
    pub sha256: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub version: String,
    pub min_version: String,
    pub sequence: u64,
    pub commit: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub release_notes_url: String,
    pub core_version: String,
    pub core_sha256: String,
    pub artifacts: Vec<Artifact>,
}

impl Manifest {
    pub fn find_artifact(&self, platform: &str, kind: &str) -> Result<&Artifact, Error> {
        self.artifacts
            .iter()
            .find(|a| {
                a.platform.eq_ignore_ascii_case(platform) && a.kind.eq_ignore_ascii_case(kind)
            })
            .ok_or(Error::ArtifactNotFound)
    }
}

pub struct Verifier<'a> {
    /// Empty means the two embedded keys.
    pub trusted_keys: &'a [Vec<u8>],
    /// Sequence of the installed release. A LOWER manifest is a downgrade; the
    /// same number is the same release (the daily check fetches it again).
    pub current_sequence: u64,
    /// Empty skips the `min_version` check.
    pub current_version: &'a str,
}

/// The two embedded public keys, decoded.
pub fn default_public_keys() -> Vec<Vec<u8>> {
    [DEFAULT_PRIMARY_PUBLIC_KEY, DEFAULT_NEXT_PUBLIC_KEY]
        .iter()
        .filter_map(|h| decode_hex(h))
        .filter(|k| k.len() == 32)
        .collect()
}

/// Checks in this order: the signature over the exact bytes, then the JSON,
/// then the sequence, then `min_version`. A bad signature never reaches the parser.
pub fn verify_manifest(manifest: &[u8], sig: &[u8], v: &Verifier) -> Result<Manifest, Error> {
    if manifest.is_empty() || manifest.len() > MAX_MANIFEST_SIZE {
        return Err(Error::MalformedManifest);
    }
    let raw_sig = decode_signature(sig)?;
    let defaults;
    let keys = if v.trusted_keys.is_empty() {
        defaults = default_public_keys();
        &defaults
    } else {
        v.trusted_keys
    };
    let ok = keys.iter().any(|k| {
        k.len() == 32
            && UnparsedPublicKey::new(&ED25519, k)
                .verify(manifest, &raw_sig)
                .is_ok()
    });
    if !ok {
        return Err(Error::InvalidSignature);
    }

    let m: Manifest = serde_json::from_slice(manifest).map_err(|_| Error::MalformedManifest)?;
    validate_manifest(&m)?;
    if m.sequence < v.current_sequence {
        return Err(Error::SequenceRollback);
    }
    if !v.current_version.is_empty()
        && !m.min_version.is_empty()
        && compare_semver(v.current_version, &m.min_version).is_lt()
    {
        return Err(Error::VersionTooOld);
    }
    Ok(m)
}

/// The fields every manifest must have; checked when it is built and when it is read.
pub fn validate_manifest(m: &Manifest) -> Result<(), Error> {
    if m.version.trim().is_empty()
        || m.sequence == 0
        || m.core_version.trim().is_empty()
        || !is_sha256_hex(&m.core_sha256)
    {
        return Err(Error::MalformedManifest);
    }
    for a in &m.artifacts {
        if a.platform.trim().is_empty()
            || a.kind.trim().is_empty()
            || a.name.trim().is_empty()
            || a.size <= 0
            || !is_sha256_hex(&a.sha256)
        {
            return Err(Error::MalformedManifest);
        }
    }
    Ok(())
}

/// A raw 64 byte signature, 128 hex characters, or base64.
pub fn decode_signature(input: &[u8]) -> Result<Vec<u8>, Error> {
    if input.len() == 64 {
        return Ok(input.to_vec());
    }
    let text = std::str::from_utf8(input)
        .map_err(|_| Error::InvalidSignature)?
        .trim();
    if text.len() == 128
        && let Some(raw) = decode_hex(text)
    {
        return Ok(raw);
    }
    match decode_base64(text) {
        Some(raw) if raw.len() == 64 => Ok(raw),
        _ => Err(Error::InvalidSignature),
    }
}

/// What the offline release tool writes for `charon-release.key`: the 64 bytes of
/// Go's `ed25519.PrivateKey` (the seed, then the public key) as hex, so a key made
/// by either side works with the other.
pub fn generate_keypair() -> (String, String) {
    let mut seed = [0u8; 32];
    SystemRandom::new()
        .fill(&mut seed)
        .expect("the system has random bytes");
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).expect("any 32 bytes are a seed");
    let public = pair.public_key().as_ref();
    (
        encode_hex(&[&seed[..], public].concat()),
        encode_hex(public),
    )
}

/// The detached signature file: the hex of the signature and a newline. `private_key`
/// is the hex of [`generate_keypair`] (or Go's private key).
pub fn sign_manifest(manifest: &[u8], private_key: &str) -> Result<Vec<u8>, Error> {
    let raw = decode_hex(private_key.trim())
        .filter(|k| k.len() == 64)
        .ok_or(Error::InvalidSignature)?;
    let pair = Ed25519KeyPair::from_seed_and_public_key(&raw[..32], &raw[32..])
        .map_err(|_| Error::InvalidSignature)?;
    Ok(format!("{}\n", encode_hex(pair.sign(manifest).as_ref())).into_bytes())
}

/// The artifact is exactly the size and the SHA-256 the manifest says.
pub fn verify_artifact(data: &[u8], art: &Artifact) -> Result<(), Error> {
    if i64::try_from(data.len()) != Ok(art.size) {
        return Err(Error::SizeMismatch);
    }
    let want = decode_hex(art.sha256.trim())
        .filter(|h| h.len() == 32)
        .ok_or(Error::DigestMismatch)?;
    // Constant time: the digest is not a secret, but there is no reason to learn
    // a prefix from the time it takes.
    let got = digest(&SHA256, data);
    let diff = got
        .as_ref()
        .iter()
        .zip(&want)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    if diff == 0 {
        Ok(())
    } else {
        Err(Error::DigestMismatch)
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    encode_hex(digest(&SHA256, data).as_ref())
}

/// -1, 0 or 1 for two dotted versions. A leading "v" and anything after `-` or `+` are ignored.
pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    parts(a).cmp(&parts(b))
}

fn parts(v: &str) -> [u64; 3] {
    let clean = v.trim().trim_start_matches('v');
    let clean = clean.split(['-', '+']).next().unwrap_or("");
    let mut out = [0u64; 3];
    for (slot, piece) in out.iter_mut().zip(clean.split('.')) {
        *slot = piece.parse().unwrap_or(0);
    }
    out
}

/// manifest, signature and artifact in one byte string for a manual update.
pub fn pack_bundle(manifest: &[u8], sig: &[u8], artifact: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 4 + manifest.len() + 4 + sig.len() + artifact.len());
    out.extend_from_slice(BUNDLE_MARKER);
    out.extend_from_slice(&(manifest.len() as u32).to_be_bytes());
    out.extend_from_slice(manifest);
    out.extend_from_slice(&(sig.len() as u32).to_be_bytes());
    out.extend_from_slice(sig);
    out.extend_from_slice(artifact);
    out
}

/// manifest, signature, artifact.
pub type Unpacked<'a> = (&'a [u8], &'a [u8], &'a [u8]);

pub fn unpack_bundle(raw: &[u8]) -> Result<Unpacked<'_>, Error> {
    if raw.len() < 16 || &raw[..8] != BUNDLE_MARKER {
        return Err(Error::MalformedManifest);
    }
    let (manifest, rest) = take_block(&raw[8..], MAX_MANIFEST_SIZE)?;
    let (sig, artifact) = take_block(rest, MAX_SIGNATURE_SIZE)?;
    Ok((manifest, sig, artifact))
}

/// A 4 byte big endian length and that many bytes.
fn take_block(buf: &[u8], max: usize) -> Result<(&[u8], &[u8]), Error> {
    let len = buf.get(..4).ok_or(Error::MalformedManifest)?;
    let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
    if len == 0 || len > max || 4 + len > buf.len() {
        return Err(Error::MalformedManifest);
    }
    Ok((&buf[4..4 + len], &buf[4 + len..]))
}

fn is_sha256_hex(s: &str) -> bool {
    decode_hex(s.trim()).is_some_and(|h| h.len() == 32)
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Standard alphabet with padding, as Go's `base64.StdEncoding`.
fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let last = i == bytes.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            n = n << 6 | u32::from(value(c)?);
        }
        n <<= 6 * pad as u32;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
