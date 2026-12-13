//! What the server dialogs know about typed text, apart from how they are
//! drawn. Ported from v2 (`server_form.dart`, `geoip.dart`).

use crate::flags;
use charon_core::import::{
    ImportError, is_duplicate_server, next_server_id, parse_vless_link, parse_xray_json,
};
use charon_core::proto::Server;
use std::io::Read;
use std::net::Ipv4Addr;
use std::sync::OnceLock;

pub enum Import {
    /// Nothing typed yet.
    Empty,
    Refused(ImportError),
    Read {
        server: Box<Server>,
        /// The saved server with the same address, port and public key.
        duplicate_of: Option<Box<Server>>,
    },
}

/// Reads a vless link or, with `json`, a pasted Xray config. The server gets the
/// next free code and a country guessed from its address.
pub fn read(text: &str, json: bool, existing: &[Server]) -> Import {
    if text.trim().is_empty() {
        return Import::Empty;
    }
    let id = next_server_id(existing);
    let parsed = if json {
        parse_xray_json(text, &id)
    } else {
        parse_vless_link(text, &id)
    };
    let mut server = match parsed {
        Ok(s) => s,
        Err(e) => return Import::Refused(e),
    };
    server.country_code = guess_country(&server.address).unwrap_or_default();
    let duplicate_of = existing
        .iter()
        .find(|e| is_duplicate_server(std::slice::from_ref(e), &server))
        .map(|e| Box::new(e.clone()));
    Import::Read {
        server: Box::new(server),
        duplicate_of,
    }
}

/// How many of the fields the preview checks are filled, of how many.
pub fn fields_ok(s: &Server) -> (usize, usize) {
    let reality = s.reality.clone().unwrap_or_default();
    let checks = [
        &s.address,
        &s.uuid,
        &reality.server_name,
        &s.flow,
        &reality.public_key,
    ];
    (
        checks.iter().filter(|c| !c.is_empty()).count(),
        checks.len(),
    )
}

/// The plan cap in GB, when the text is a positive whole number.
pub fn quota_cap(text: &str) -> Option<u32> {
    text.trim()
        .parse()
        .ok()
        .filter(|n| (1..=1_000_000).contains(n))
}

/// The billing day, when the text is within 1 to 31.
pub fn billing_day(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|n| (1..=31).contains(n))
}

/// The first characters of a secret, never the whole value.
pub fn secret_prefix(value: &str) -> &str {
    match value.char_indices().nth(4) {
        Some((end, _)) => &value[..end],
        None => "",
    }
}

/// The IPv4 half of DB-IP's country table, as v2 packed it: `CGEO`, a version,
/// the count, the country codes, then for each range the step from the last
/// start as a varint and the index of its country.
struct Table {
    starts: Vec<u32>,
    index: Vec<u8>,
    codes: Vec<[u8; 2]>,
}

fn parse_table(packed: &[u8]) -> Option<Table> {
    let mut b = Vec::new();
    flate2::read::GzDecoder::new(packed)
        .take(16 << 20)
        .read_to_end(&mut b)
        .ok()?;
    if b.get(..5)? != b"CGEO\x01" {
        return None;
    }
    let count = u32::from_be_bytes(b.get(5..9)?.try_into().ok()?) as usize;
    let n = usize::from(*b.get(9)?);
    let codes: Vec<[u8; 2]> = b.get(10..10 + 2 * n)?.as_chunks::<2>().0.to_vec();
    let mut rest = b[10 + 2 * n..].iter().copied();
    let (mut starts, mut index, mut prev) = (Vec::new(), Vec::new(), 0u32);
    for _ in 0..count {
        let (mut step, mut shift) = (0u32, 0);
        loop {
            let x = rest.next()?;
            step |= u32::from(x & 0x7F).checked_shl(shift)?;
            if x < 0x80 {
                break;
            }
            shift += 7;
        }
        prev = prev.checked_add(step)?;
        let i = rest.next()?;
        if usize::from(i) >= n {
            return None;
        }
        starts.push(prev);
        index.push(i);
    }
    Some(Table {
        starts,
        index,
        codes,
    })
}

/// A guess offline, and only for a country the app has a flag for. A hostname
/// would need a DNS call the user did not start, so it stays unknown.
pub fn guess_country(address: &str) -> Option<String> {
    static TABLE: OnceLock<Option<Table>> = OnceLock::new();
    let ip = u32::from(address.trim().parse::<Ipv4Addr>().ok()?);
    let table = TABLE
        .get_or_init(|| parse_table(include_bytes!("../assets/geo/ipv4_country.bin.gz")))
        .as_ref()?;
    let range = table.starts.partition_point(|s| *s <= ip).checked_sub(1)?;
    let code = table.codes[usize::from(table.index[range])];
    let code = std::str::from_utf8(&code).ok()?;
    flags::has(code).then(|| code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_secrets() {
        assert_eq!(quota_cap(" 2000 "), Some(2000));
        assert_eq!(quota_cap("0"), None);
        assert_eq!(quota_cap("1000001"), None);
        assert_eq!(billing_day("31"), Some(31));
        assert_eq!(billing_day("32"), None);
        assert_eq!(secret_prefix("abcdef"), "abcd");
        assert_eq!(secret_prefix("abcd"), "");
    }

    #[test]
    fn the_bundled_table_knows_a_public_resolver() {
        assert_eq!(guess_country("8.8.8.8").as_deref(), Some("US"));
        assert_eq!(guess_country("192.168.1.1"), None);
        assert_eq!(guess_country("example.com"), None);
    }

    #[test]
    fn a_saved_server_is_seen_again() {
        let link = "vless://00000000-0000-0000-0000-000000000001@203.0.113.1:443\
                    ?security=reality&pbk=abc&sni=example.com&sid=ab";
        let Import::Read { server, .. } = read(link, false, &[]) else {
            panic!("not read");
        };
        assert_eq!(server.id, "SRV-01");
        let Import::Read { duplicate_of, .. } = read(link, false, &[*server]) else {
            panic!("not read");
        };
        assert_eq!(duplicate_of.unwrap().id, "SRV-01");
        assert!(matches!(read("  ", false, &[]), Import::Empty));
        assert!(matches!(read("ss://x", false, &[]), Import::Refused(_)));
    }
}
