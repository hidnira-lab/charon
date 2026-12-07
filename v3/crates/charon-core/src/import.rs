//! Reads a `vless://` link for VLESS plus Reality into a [`Server`]. Ported from
//! `v2/app/lib/core/vless_parser.dart`. The result still has to pass
//! `xrayconfig::validate_config` like any other server.

use crate::proto::{Protocol, Reality, Server};
use crate::xrayconfig::{DEFAULT_FINGERPRINT, DEFAULT_FLOW, DEFAULT_TRANSPORT};
use std::collections::HashMap;

/// Why a link was refused. The UI words each one in the app language, the text
/// here is plain English for logs and tests and never holds a part of a key.
#[derive(Debug, PartialEq)]
pub enum ImportError {
    Empty,
    Malformed,
    /// A link of a protocol Charon knows by name and does not speak.
    OtherProtocol,
    UnsupportedScheme(String),
    MissingUuid,
    MissingAddress,
    InvalidPort,
    NotReality,
    MissingKey,
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "link cannot be empty",
            Self::Malformed => "malformed link",
            Self::OtherProtocol => {
                "Charon only speaks VLESS with Reality. This link is another kind."
            }
            Self::UnsupportedScheme(scheme) => return write!(f, "unsupported protocol: {scheme}"),
            Self::MissingUuid => "missing UUID in link",
            Self::MissingAddress => "missing server address in link",
            Self::InvalidPort => "invalid port number",
            Self::NotReality => "only reality security is supported",
            Self::MissingKey => {
                "expected …&pbk=<key>&sid=<id> · copy the link again from your panel"
            }
        })
    }
}

pub fn parse_vless_link(link: &str, id: &str) -> Result<Server, ImportError> {
    use ImportError::*;
    let link = link.trim();
    if link.is_empty() {
        return Err(Empty);
    }
    let (scheme, rest) = link.split_once(':').ok_or(Malformed)?;
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return Err(Malformed);
    }
    match scheme.to_ascii_lowercase().as_str() {
        "vless" => {}
        "vmess" | "trojan" | "ss" | "shadowsocks" | "hysteria2" | "hy2" => {
            return Err(OtherProtocol);
        }
        other => return Err(UnsupportedScheme(other.to_owned())),
    }

    // vless://uuid@host:port/path?query#name
    let rest = rest.strip_prefix("//").ok_or(MissingUuid)?;
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let authority = rest.split_once('/').map_or(rest, |(a, _)| a);
    let (uuid, host_port) = authority.rsplit_once('@').ok_or(MissingUuid)?;
    if uuid.is_empty() {
        return Err(MissingUuid);
    }
    if uuid.contains('@') {
        return Err(Malformed);
    }
    let (host, port) = match host_port.strip_prefix('[') {
        // [IPv6]:port
        Some(v6) => {
            let (host, after) = v6.split_once(']').ok_or(Malformed)?;
            let port = match after {
                "" => "",
                after => after.strip_prefix(':').ok_or(Malformed)?,
            };
            (host, port)
        }
        None => {
            let (host, port) = host_port.rsplit_once(':').unwrap_or((host_port, ""));
            if host.contains(':') {
                return Err(Malformed);
            }
            (host, port)
        }
    };
    if host.is_empty() {
        return Err(MissingAddress);
    }
    if host.contains(['[', ']']) {
        return Err(Malformed);
    }
    let host = host.to_lowercase();
    if !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Malformed);
    }
    let port: u32 = match port {
        "" => 443,
        digits => digits.parse().map_err(|_| InvalidPort)?,
    };
    if !(1..=65535).contains(&port) {
        return Err(InvalidPort);
    }

    let mut params = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded = |s: &str| percent_decode(&s.replace('+', " ")).ok_or(Malformed);
        params.insert(decoded(key)?, decoded(value)?);
    }
    let param = |key: &str, default: &str| {
        params
            .get(key)
            .map_or_else(|| default.to_owned(), Clone::clone)
    };

    if param("security", "").to_lowercase() != "reality" {
        return Err(NotReality);
    }
    let public_key = param("pbk", "");
    if public_key.is_empty() {
        return Err(MissingKey);
    }

    let name = percent_decode(fragment).unwrap_or_else(|| fragment.to_owned());
    let name = match name.trim() {
        "" => host.clone(),
        name => name.to_owned(),
    };

    Ok(Server {
        id: id.to_owned(),
        display_name: name,
        protocol: Protocol::VlessReality as i32,
        port,
        uuid: uuid.to_owned(),
        flow: param("flow", DEFAULT_FLOW),
        reality: Some(Reality {
            public_key,
            short_id: param("sid", ""),
            server_name: param("sni", &host),
            fingerprint: param("fp", DEFAULT_FINGERPRINT),
        }),
        transport: param("type", DEFAULT_TRANSPORT),
        address: host,
        ..Default::default()
    })
}

/// None for a broken escape or bytes that are not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut hex = || char::from(bytes.next()?).to_digit(16);
        out.push((hex()? * 16 + hex()?) as u8);
    }
    String::from_utf8(out).ok()
}

/// Another server with the same address, port and public key.
pub fn is_duplicate_server(existing: &[Server], candidate: &Server) -> bool {
    let key = |s: &Server| {
        (
            s.address.trim().to_lowercase(),
            s.port,
            s.reality
                .as_ref()
                .map_or(String::new(), |r| r.public_key.trim().to_owned()),
        )
    };
    let wanted = key(candidate);
    existing
        .iter()
        .any(|s| s.id != candidate.id && key(s) == wanted)
}

/// The next stable server id: `SRV-01`, `SRV-02` and so on.
pub fn next_server_id(existing: &[Server]) -> String {
    let highest = existing
        .iter()
        .filter_map(|s| s.id.strip_prefix("SRV-"))
        .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|n| n.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("SRV-{:02}", highest.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "00000000-0000-0000-0000-000000000001";

    fn link(tail: &str) -> String {
        format!("vless://{UUID}@{tail}")
    }

    fn parse(link: &str) -> Result<Server, ImportError> {
        parse_vless_link(link, "SRV-01")
    }

    #[test]
    fn a_full_reality_link() {
        let s = parse(&link(
            "198.51.100.1:443?security=reality&encryption=none&pbk=FIXTURE_KEY=&headerType=none\
             &fp=firefox&type=tcp&flow=xtls-rprx-vision&sni=example.com&sid=6ba8#SG%20Main%20VPS",
        ))
        .unwrap();
        assert_eq!(s.id, "SRV-01");
        assert_eq!(s.display_name, "SG Main VPS");
        assert_eq!((s.address.as_str(), s.port), ("198.51.100.1", 443));
        assert_eq!(s.uuid, UUID);
        assert_eq!(s.flow, "xtls-rprx-vision");
        assert_eq!(s.transport, "tcp");
        let r = s.reality.unwrap();
        assert_eq!(r.public_key, "FIXTURE_KEY=");
        assert_eq!(r.short_id, "6ba8");
        assert_eq!(r.server_name, "example.com");
        assert_eq!(r.fingerprint, "firefox");
    }

    #[test]
    fn what_a_short_link_leaves_out_gets_a_default() {
        let s = parse(&link("VPN.Example.com?security=REALITY&pbk=K")).unwrap();
        assert_eq!((s.address.as_str(), s.port), ("vpn.example.com", 443));
        assert_eq!(s.display_name, "vpn.example.com");
        assert_eq!(s.flow, DEFAULT_FLOW);
        let r = s.reality.unwrap();
        assert_eq!(r.server_name, "vpn.example.com");
        assert_eq!(r.fingerprint, "chrome");

        let v6 = parse(&link("[2001:db8::10]:8443?security=reality&pbk=K")).unwrap();
        assert_eq!((v6.address.as_str(), v6.port), ("2001:db8::10", 8443));
    }

    #[test]
    fn other_protocols_are_named_plainly() {
        for other in [
            "vmess://dummy-base64",
            "trojan://pass@198.51.100.2:443",
            "SS://base64@198.51.100.3:443",
            "hysteria2://pass@198.51.100.4:443",
        ] {
            assert_eq!(parse(other), Err(ImportError::OtherProtocol), "{other}");
        }
        assert_eq!(
            parse("https://example.com"),
            Err(ImportError::UnsupportedScheme("https".into()))
        );
    }

    #[test]
    fn broken_links_say_what_is_wrong() {
        use ImportError::*;
        for (bad, want) in [
            ("   ".to_owned(), Empty),
            ("just some text".to_owned(), Malformed),
            ("vless://198.51.100.1:443".to_owned(), MissingUuid),
            (link(":443?security=reality&pbk=K"), MissingAddress),
            (link("example.com:0?security=reality&pbk=K"), InvalidPort),
            (
                link("example.com:70000?security=reality&pbk=K"),
                InvalidPort,
            ),
            (link("example.com:abc?security=reality&pbk=K"), Malformed),
            (link("2001:db8::1:443?security=reality&pbk=K"), Malformed),
            (link("a]b?security=reality&pbk=K"), Malformed),
            (
                "vless://a@b@example.com?security=reality&pbk=K".to_owned(),
                Malformed,
            ),
            (link("example.com?security=tls&pbk=K"), NotReality),
            (link("example.com?pbk=K"), NotReality),
            (link("example.com?security=reality"), MissingKey),
            (link("example.com?security=reality&pbk=%zz"), Malformed),
        ] {
            assert_eq!(parse(&bad), Err(want), "{bad}");
        }
    }

    #[test]
    fn duplicates_are_the_same_address_port_and_key() {
        let server = |id: &str, address: &str| Server {
            id: id.into(),
            address: address.into(),
            port: 443,
            reality: Some(Reality {
                public_key: "key-abc".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let one = [server("SRV-01", "198.51.100.1")];
        assert!(is_duplicate_server(&one, &server("SRV-02", "198.51.100.1")));
        assert!(!is_duplicate_server(
            &one,
            &server("SRV-03", "198.51.100.2")
        ));
        assert!(!is_duplicate_server(&one, &one[0]), "not of itself");
    }

    #[test]
    fn server_ids_count_up() {
        let ids = |list: &[&str]| {
            let servers: Vec<Server> = list
                .iter()
                .map(|id| Server {
                    id: (*id).into(),
                    ..Default::default()
                })
                .collect();
            next_server_id(&servers)
        };
        assert_eq!(ids(&[]), "SRV-01");
        assert_eq!(ids(&["SRV-01", "SRV-02"]), "SRV-03");
        assert_eq!(ids(&["SRV-05", "other", "SRV-x9"]), "SRV-06");
        assert_eq!(ids(&["SRV-99"]), "SRV-100");
    }
}
