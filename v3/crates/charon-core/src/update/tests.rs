use super::*;
use ring::signature::{Ed25519KeyPair, KeyPair};

struct Key(Ed25519KeyPair);

impl Key {
    fn new(seed: u8) -> Self {
        Self(Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap())
    }
    fn public(&self) -> Vec<u8> {
        self.0.public_key().as_ref().to_vec()
    }
    /// What `SignManifest` wrote in Go: hex and a newline.
    fn sign(&self, data: &[u8]) -> Vec<u8> {
        format!("{}\n", encode_hex(self.0.sign(data).as_ref())).into_bytes()
    }
}

fn sample(seq: u64, core: &[u8], app: &[u8]) -> Manifest {
    Manifest {
        version: "0.2.0".into(),
        min_version: "0.1.0".into(),
        sequence: seq,
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        release_notes_url: "https://example.com/releases/v0.2.0".into(),
        core_version: "26.4.0".into(),
        core_sha256: sha256_hex(core),
        artifacts: vec![
            Artifact {
                platform: "windows-amd64".into(),
                kind: "core".into(),
                name: "xray-windows-amd64.exe".into(),
                size: core.len() as i64,
                sha256: sha256_hex(core),
                url: String::new(),
            },
            Artifact {
                platform: "windows-amd64".into(),
                kind: "app".into(),
                name: "charon-windows-amd64-setup.exe".into(),
                size: app.len() as i64,
                sha256: sha256_hex(app),
                url: String::new(),
            },
        ],
    }
}

fn json(m: &Manifest) -> Vec<u8> {
    serde_json::to_vec_pretty(m).unwrap()
}

const CORE: &[u8] = b"fake-xray-core-binary-v26.4.0";
const APP: &[u8] = b"fake-charon-windows-installer-v0.2.0";

#[test]
fn the_signature_code_matches_rfc_8032_test_vector_1() {
    // The same Ed25519 as Go's crypto/ed25519: a signature made on one side
    // verifies on the other.
    let seed =
        decode_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap();
    let pair = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    assert_eq!(
        encode_hex(pair.public_key().as_ref()),
        "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
    );
    assert_eq!(
        encode_hex(pair.sign(b"").as_ref()),
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
    );
}

#[test]
fn the_order_of_the_checks_and_both_keys() {
    let (k1, k2, wrong) = (Key::new(1), Key::new(2), Key::new(3));
    let keys = [k1.public(), k2.public()];
    let v = Verifier {
        trusted_keys: &keys,
        current_sequence: 4,
        current_version: "0.1.0",
    };
    let manifest = json(&sample(5, CORE, APP));

    let got = verify_manifest(&manifest, &k1.sign(&manifest), &v).unwrap();
    assert_eq!((got.version.as_str(), got.sequence), ("0.2.0", 5));
    // The rotation key works the same.
    verify_manifest(&manifest, &k2.sign(&manifest), &v).unwrap();
    // A key that is not trusted.
    assert_eq!(
        verify_manifest(&manifest, &wrong.sign(&manifest), &v),
        Err(Error::InvalidSignature)
    );
    // One changed byte fails on the signature, before the JSON is looked at.
    let mut tampered = manifest.clone();
    let n = tampered.len();
    tampered[n - 5] ^= 1;
    assert_eq!(
        verify_manifest(&tampered, &k1.sign(&manifest), &v),
        Err(Error::InvalidSignature)
    );
}

#[test]
fn only_a_lower_sequence_is_a_downgrade() {
    let k = Key::new(1);
    let keys = [k.public()];
    let manifest = json(&sample(5, CORE, APP));
    let sig = k.sign(&manifest);
    let at = |seq| Verifier {
        trusted_keys: &keys,
        current_sequence: seq,
        current_version: "0.1.0",
    };
    // The installed release itself: the daily check must find "up to date", not an error.
    verify_manifest(&manifest, &sig, &at(5)).unwrap();
    assert_eq!(
        verify_manifest(&manifest, &sig, &at(6)),
        Err(Error::SequenceRollback)
    );
}

#[test]
fn an_installed_version_below_min_version_is_refused() {
    let k = Key::new(1);
    let keys = [k.public()];
    let manifest = json(&sample(5, CORE, APP));
    let v = Verifier {
        trusted_keys: &keys,
        current_sequence: 0,
        current_version: "0.0.9",
    };
    assert_eq!(
        verify_manifest(&manifest, &k.sign(&manifest), &v),
        Err(Error::VersionTooOld)
    );
}

#[test]
fn a_signed_but_malformed_manifest_is_refused() {
    let k = Key::new(1);
    let keys = [k.public()];
    let v = Verifier {
        trusted_keys: &keys,
        current_sequence: 0,
        current_version: "",
    };
    let mut m = sample(5, CORE, APP);
    for broken in [
        |m: &mut Manifest| m.sequence = 0,
        |m: &mut Manifest| m.version = " ".into(),
        |m: &mut Manifest| m.core_sha256 = "abc".into(),
        |m: &mut Manifest| m.artifacts[0].size = 0,
        |m: &mut Manifest| m.artifacts[1].sha256 = "zz".repeat(32),
    ] {
        let good = m.clone();
        broken(&mut m);
        let bytes = json(&m);
        assert_eq!(
            verify_manifest(&bytes, &k.sign(&bytes), &v),
            Err(Error::MalformedManifest)
        );
        m = good;
    }
    for bytes in [&b""[..], b"not json", &vec![b' '; MAX_MANIFEST_SIZE + 1]] {
        assert!(verify_manifest(bytes, &k.sign(bytes), &v).is_err());
    }
    // Unknown fields from a newer release are ignored, not an error.
    let mut value: serde_json::Value = serde_json::to_value(sample(5, CORE, APP)).unwrap();
    value["something_new"] = true.into();
    let bytes = serde_json::to_vec(&value).unwrap();
    verify_manifest(&bytes, &k.sign(&bytes), &v).unwrap();
}

#[test]
fn the_default_keys_are_the_two_embedded_ones() {
    assert_eq!(default_public_keys().len(), 2);
}

#[test]
fn a_signature_may_be_raw_hex_or_base64() {
    let k = Key::new(1);
    let data = b"x";
    let raw = k.0.sign(data).as_ref().to_vec();
    assert_eq!(decode_signature(&raw).unwrap(), raw);
    assert_eq!(decode_signature(encode_hex(&raw).as_bytes()).unwrap(), raw);
    // base64 of the same 64 bytes, written out by hand below the helper
    let b64 = base64(&raw);
    assert_eq!(decode_signature(b64.as_bytes()).unwrap(), raw);
    assert_eq!(decode_signature(b"short"), Err(Error::InvalidSignature));
    assert_eq!(decode_signature(&[b'!'; 88]), Err(Error::InvalidSignature));
}

fn base64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn an_artifact_must_match_in_size_and_digest() {
    let m = sample(2, CORE, APP);
    let art = m.find_artifact("windows-amd64", "core").unwrap();
    verify_artifact(CORE, art).unwrap();
    assert_eq!(
        verify_artifact(&[CORE, b"!"].concat(), art),
        Err(Error::SizeMismatch)
    );
    let mut corrupt = CORE.to_vec();
    corrupt[0] ^= 0xff;
    assert_eq!(verify_artifact(&corrupt, art), Err(Error::DigestMismatch));
    let mut bad = art.clone();
    bad.sha256 = "nothex".into();
    assert_eq!(verify_artifact(CORE, &bad), Err(Error::DigestMismatch));
    assert_eq!(
        m.find_artifact("windows-amd64", "sync-server").unwrap_err(),
        Error::ArtifactNotFound
    );
}

#[test]
fn versions_compare_by_number_and_ignore_the_decoration() {
    use std::cmp::Ordering::*;
    assert_eq!(compare_semver("0.1.0", "0.1.0"), Equal);
    assert_eq!(compare_semver("v0.2.0", "0.1.9"), Greater);
    assert_eq!(compare_semver("0.10.0", "0.9.0"), Greater);
    assert_eq!(compare_semver("26.10.31", "26.4.0"), Greater);
    assert_eq!(compare_semver("1.0.0-rc1", "1.0.0"), Equal);
    assert_eq!(compare_semver("1", "1.0.0"), Equal);
}

#[test]
fn a_bundle_round_trips_and_a_bad_one_is_refused() {
    let packed = pack_bundle(b"{}", b"sig", b"artifact bytes");
    assert_eq!(
        unpack_bundle(&packed).unwrap(),
        (&b"{}"[..], &b"sig"[..], &b"artifact bytes"[..])
    );
    assert!(unpack_bundle(b"CHARONUP").is_err());
    assert!(unpack_bundle(&[&b"NOTMARK!"[..], &packed[8..]].concat()).is_err());
    // A length that points past the end.
    let mut cut = packed.clone();
    cut.truncate(12);
    assert!(unpack_bundle(&cut).is_err());
    // An empty signature.
    assert!(unpack_bundle(&pack_bundle(b"{}", b"", b"a")).is_err());
}

/// The file Go wrote (and the Dart reader reads): the layout must not move.
#[test]
fn the_golden_bundle_from_go_unpacks() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../proto/fixtures/update/core_bundle.charonup"
    );
    let raw = std::fs::read(path).unwrap();
    let (manifest, sig, artifact) = unpack_bundle(&raw).unwrap();
    assert_eq!(sig, "0".repeat(128).as_bytes());
    assert_eq!(artifact, b"charon golden core bytes");
    let m: Manifest = serde_json::from_slice(manifest).unwrap();
    assert_eq!(m.core_version, "26.10.31");
    assert_eq!(m.find_artifact("windows-amd64", "core").unwrap().size, 24);
    // And packing it again gives the same bytes.
    assert_eq!(pack_bundle(manifest, sig, artifact), raw);
}

#[test]
fn a_private_key_in_the_format_of_the_go_tool_signs_the_same_bytes() {
    // RFC 8032 test vector 1, as Go writes it: the seed and then the public key.
    let key = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60\
               d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
    let sig = sign_manifest(b"", key).unwrap();
    assert_eq!(
        String::from_utf8(sig).unwrap(),
        "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b\n"
    );
    // A key that is not 64 bytes of hex, or whose halves do not belong together.
    assert_eq!(sign_manifest(b"", "abcd"), Err(Error::InvalidSignature));
    let mismatched = format!("{}{}", &key[..64], "00".repeat(32));
    assert_eq!(
        sign_manifest(b"", &mismatched),
        Err(Error::InvalidSignature)
    );
}

#[test]
fn a_generated_key_pair_signs_what_its_public_half_verifies() {
    let (private, public) = generate_keypair();
    assert_eq!(private.len(), 128);
    assert_eq!(&private[64..], public);
    let manifest = json(&sample(3, CORE, APP));
    let sig = sign_manifest(&manifest, &private).unwrap();
    let keys = [decode_hex(&public).unwrap()];
    let v = Verifier {
        trusted_keys: &keys,
        current_sequence: 0,
        current_version: "",
    };
    verify_manifest(&manifest, &sig, &v).unwrap();
    assert_ne!(
        generate_keypair().0,
        private,
        "two keys must not be the same"
    );
}
