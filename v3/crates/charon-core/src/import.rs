//! Reads a `vless://` link or a pasted Xray config for VLESS plus Reality into a
//! [`Server`]. Ported from `v2/app/lib/core`. The result still has to pass
//! `xrayconfig::validate_config` like any other server.

use crate::proto::{Protocol, Reality, Server};
use crate::xrayconfig::{DEFAULT_FINGERPRINT, DEFAULT_FLOW, DEFAULT_TRANSPORT};
use serde_json::Value;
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
    /// A pasted config that does not have the shape of an Xray config.
    Config(&'static str),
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
            Self::MissingUuid => "missing UUID",
            Self::MissingAddress => "missing server address",
            Self::InvalidPort => "invalid port number",
            Self::NotReality => "only reality security is supported",
            Self::MissingKey => {
                "expected …&pbk=<key>&sid=<id> · copy the link again from your panel"
            }
            Self::Config(what) => what,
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

/// Reads the VLESS plus Reality outbound of an Xray config pasted as JSON: a
/// whole config or one outbound object. Ported from
/// `v2/app/lib/core/xray_json_parser.dart`. Only typed fields are lifted out,
/// the JSON itself is never kept or given to Xray.
pub fn parse_xray_json(text: &str, id: &str) -> Result<Server, ImportError> {
    use ImportError::*;
    let text = text.trim();
    if text.is_empty() {
        return Err(Empty);
    }
    let root: Value = serde_json::from_str(text).map_err(|_| Config("not valid JSON"))?;
    if !root.is_object() {
        return Err(Config("expected a JSON object"));
    }
    let outbounds = match root["outbounds"].as_array() {
        Some(list) => list.iter().filter(|o| o.is_object()).collect(),
        None => vec![&root],
    };
    let protocol = |o: &Value| o["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
    // The first outbound that is not plumbing.
    let out = *outbounds
        .iter()
        .find(|o| {
            !["freedom", "blackhole", "dns", "direct", "block"].contains(&protocol(o).as_str())
        })
        .or(outbounds.first())
        .ok_or(Config("no outbound found in the config"))?;
    if protocol(out) != "vless" {
        return Err(UnsupportedScheme(protocol(out)));
    }

    let node = &out["settings"]["vnext"][0];
    if !node.is_object() {
        return Err(Config("missing settings.vnext in the outbound"));
    }
    let address = field(node, "address")?;
    if address.is_empty() {
        return Err(MissingAddress);
    }
    let port = match &node["port"] {
        Value::Null => Some(443),
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    };
    let port = port
        .filter(|p| (1..=65535).contains(p))
        .ok_or(InvalidPort)? as u32;
    let user = &node["users"][0];
    let uuid = field(user, "id")?;
    if uuid.is_empty() {
        return Err(MissingUuid);
    }

    let stream = &out["streamSettings"];
    if !field(stream, "security")?.eq_ignore_ascii_case("reality") {
        return Err(NotReality);
    }
    let reality = &stream["realitySettings"];
    let public_key = field(reality, "publicKey")?;
    if public_key.is_empty() {
        return Err(MissingKey);
    }

    let or = |value: &str, default: &str| if value.is_empty() { default } else { value }.to_owned();
    let name = match field(out, "tag")? {
        "" | "proxy" => address,
        tag => tag,
    };
    Ok(Server {
        id: id.to_owned(),
        display_name: name.to_owned(),
        protocol: Protocol::VlessReality as i32,
        address: address.to_owned(),
        port,
        uuid: uuid.to_owned(),
        flow: or(field(user, "flow")?, DEFAULT_FLOW),
        reality: Some(Reality {
            public_key: public_key.to_owned(),
            short_id: field(reality, "shortId")?.to_owned(),
            server_name: or(field(reality, "serverName")?, address),
            fingerprint: or(field(reality, "fingerprint")?, DEFAULT_FINGERPRINT),
        }),
        transport: or(field(stream, "network")?, DEFAULT_TRANSPORT),
        ..Default::default()
    })
}

/// A text field of a JSON object, "" when absent. Another type is refused rather
/// than dropped, so a server is never saved with a value silently missing.
fn field<'a>(object: &'a Value, key: &str) -> Result<&'a str, ImportError> {
    match &object[key] {
        Value::Null => Ok(""),
        Value::String(s) => Ok(s.trim()),
        _ => Err(ImportError::Config("a field in the config is not text")),
    }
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

    fn config(protocol: &str, key: &str, security: &str) -> String {
        format!(
            r#"{{ "outbounds": [
              {{ "tag": "proxy", "protocol": "{protocol}",
                "settings": {{ "vnext": [ {{ "address": "198.51.100.7", "port": 443,
                  "users": [ {{ "id": "{UUID}", "flow": "xtls-rprx-vision", "encryption": "none" }} ] }} ] }},
                "streamSettings": {{ "network": "tcp", "security": "{security}",
                  "realitySettings": {{ "serverName": "example.com", "publicKey": "{key}", "shortId": "6ba8" }} }} }},
              {{ "tag": "direct", "protocol": "freedom" }} ] }}"#
        )
    }

    fn json(text: &str) -> Result<Server, ImportError> {
        parse_xray_json(text, "SRV-03")
    }

    #[test]
    fn a_pasted_xray_config() {
        let s = json(&config("vless", "FIXTURE_KEY", "reality")).unwrap();
        assert_eq!(s.id, "SRV-03");
        assert_eq!((s.address.as_str(), s.port), ("198.51.100.7", 443));
        assert_eq!((s.uuid.as_str(), s.transport.as_str()), (UUID, "tcp"));
        // "proxy" is a placeholder tag, so the name falls back to the address.
        assert_eq!(s.display_name, "198.51.100.7");
        let r = s.reality.unwrap();
        assert_eq!(r.public_key, "FIXTURE_KEY");
        assert_eq!(r.short_id, "6ba8");
        assert_eq!(r.server_name, "example.com");
        assert_eq!(r.fingerprint, "chrome");
    }

    #[test]
    fn a_bare_outbound_gets_the_defaults() {
        let s = json(
            r#"{ "protocol": "VLESS", "tag": "Home",
              "settings": { "vnext": [ { "address": "vpn.example.com", "port": "8443", "users": [ { "id": "abc" } ] } ] },
              "streamSettings": { "security": "reality", "realitySettings": { "publicKey": "k" } } }"#,
        )
        .unwrap();
        assert_eq!((s.display_name.as_str(), s.port), ("Home", 8443));
        assert_eq!(s.flow, DEFAULT_FLOW);
        assert_eq!(s.transport, DEFAULT_TRANSPORT);
        let r = s.reality.unwrap();
        assert_eq!(r.fingerprint, DEFAULT_FINGERPRINT);
        assert_eq!(r.server_name, "vpn.example.com");
    }

    #[test]
    fn a_config_that_cannot_be_used_says_why() {
        use ImportError::*;
        let good = config("vless", "K", "reality");
        for (bad, want) in [
            ("  ".to_owned(), Empty),
            ("{ nope".to_owned(), Config("not valid JSON")),
            ("[1, 2]".to_owned(), Config("expected a JSON object")),
            (
                r#"{"outbounds": []}"#.to_owned(),
                Config("no outbound found in the config"),
            ),
            (
                config("vmess", "K", "reality"),
                UnsupportedScheme("vmess".into()),
            ),
            (config("vless", "", "reality"), MissingKey),
            (config("vless", "K", "tls"), NotReality),
            (
                r#"{"protocol": "vless"}"#.to_owned(),
                Config("missing settings.vnext in the outbound"),
            ),
            (good.replace("198.51.100.7", " "), MissingAddress),
            (good.replace(UUID, ""), MissingUuid),
            (good.replace("443", "0"), InvalidPort),
            (good.replace("443", "70000"), InvalidPort),
            (good.replace("443", r#""https""#), InvalidPort),
            (
                good.replace(r#""6ba8""#, "6"),
                Config("a field in the config is not text"),
            ),
        ] {
            assert_eq!(json(&bad), Err(want), "{bad}");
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
