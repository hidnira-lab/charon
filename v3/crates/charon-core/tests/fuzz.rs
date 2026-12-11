//! Random mutation of real inputs against the two parsers of untrusted input: the
//! IPC decoder and the link importer. Runs with every `cargo test`, longer with
//! `CHARON_FUZZ_ITERS`. It is blind (not coverage guided), the targets in
//! `v3/fuzz` do that where libFuzzer builds (Linux).

use charon_core::import::{parse_vless_link, parse_xray_json};
use charon_core::proto::Config;
use charon_core::xrayconfig::{Options, build, validate_config};

/// xorshift64: the same inputs on every run, so a failure repeats.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    /// A seed with a few bytes flipped, added, removed or copied from another.
    fn mutate(&mut self, seeds: &[Vec<u8>], interesting: &[&[u8]]) -> Vec<u8> {
        let mut data = seeds[self.below(seeds.len())].clone();
        for _ in 0..1 + self.below(8) {
            let at = self.below(data.len() + 1);
            match self.below(6) {
                0 if at < data.len() => data[at] ^= 1 << self.below(8),
                1 if at < data.len() => data[at] = self.below(256) as u8,
                2 => {
                    let piece = interesting[self.below(interesting.len())];
                    data.splice(at..at, piece.iter().copied());
                }
                3 => {
                    let end = (at + 1 + self.below(8)).min(data.len());
                    data.drain(at.min(end)..end);
                }
                4 => {
                    let other = &seeds[self.below(seeds.len())];
                    let from = self.below(other.len() + 1);
                    let to = (from + self.below(64)).min(other.len());
                    data.splice(at..at, other[from..to].iter().copied());
                }
                _ => data.truncate(at),
            }
        }
        data
    }
}

fn iterations() -> usize {
    std::env::var("CHARON_FUZZ_ITERS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000)
}

#[test]
fn the_ipc_decoder_survives_random_frames() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto/fixtures/v1");
    let seeds: Vec<Vec<u8>> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let body = std::fs::read(entry.unwrap().path()).unwrap();
            let mut framed = (body.len() as u32).to_be_bytes().to_vec();
            framed.extend(body);
            framed
        })
        .collect();
    // Huge and zero lengths, endless varints, unknown fields.
    let interesting: [&[u8]; 5] = [
        &[0xff, 0xff, 0xff, 0xff],
        &[0, 0, 0, 0],
        &[0xff; 11],
        &[0x80, 0x80, 0x80, 0x80, 0x08],
        &[0xfa, 0xff, 0x03, 0x02, 1, 2],
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut accepted = 0;
    for _ in 0..iterations() {
        let data = rng.mutate(&seeds, &interesting);
        let mut input = data.as_slice();
        while let Ok(envelope) = charon_core::ipc::read(&mut input) {
            accepted += 1;
            let mut out = Vec::new();
            charon_core::ipc::write(&mut out, &envelope).expect("an accepted frame fits");
        }
    }
    assert!(accepted > 0, "the mutations never reach the decoder");
}

#[test]
fn the_link_importer_survives_random_text() {
    let seeds: Vec<Vec<u8>> = [
        "vless://00000000-0000-0000-0000-000000000001@198.51.100.1:443?security=reality&pbk=KEY&sid=6ba8&sni=example.com#My%20Server",
        "vless://00000000-0000-0000-0000-000000000001@[2001:db8::10]:8443/?type=raw&security=reality&pbk=KEY&sni=example.com",
        "vless://00000000-0000-0000-0000-000000000001@vpn.example.com?security=reality&pbk=K%2BY&flow=#%E6%97%A5",
        "vmess://ZHVtbXk=",
        r#"{"outbounds":[{"tag":"Home","protocol":"vless","settings":{"vnext":[{"address":"198.51.100.1","port":443,"users":[{"id":"00000000-0000-0000-0000-000000000001"}]}]},"streamSettings":{"security":"reality","realitySettings":{"publicKey":"KEY","shortId":"6ba8","serverName":"example.com"}}}]}"#,
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    let interesting: [&[u8]; 17] = [
        b"%",
        b"%FF",
        b"%00",
        b"@",
        b"[",
        b"]",
        b":",
        b"?",
        b"#",
        b"&=",
        "é日".as_bytes(),
        b"99999999999999999999",
        b"{",
        b"[[[[[[[[",
        b"\"",
        b"null",
        b"\\u0000",
    ];
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut built = 0;
    for _ in 0..iterations() {
        let data = rng.mutate(&seeds, &interesting);
        let link = String::from_utf8_lossy(&data);
        let parsed = if link.trim_start().starts_with('{') {
            parse_xray_json(&link, "SRV-01")
        } else {
            parse_vless_link(&link, "SRV-01")
        };
        let Ok(server) = parsed else {
            continue;
        };
        assert!((1..=65535).contains(&server.port), "{link:?}");
        let config = Config {
            servers: vec![server],
            chosen_server_id: "SRV-01".into(),
            ..Default::default()
        };
        if validate_config(&config, false).is_empty() {
            build(&config.servers[0], &config, &Options::default())
                .unwrap_or_else(|e| panic!("a valid server did not build: {e} for {link:?}"));
            built += 1;
        }
    }
    assert!(built > 0, "the mutations never reach the config builder");
}
