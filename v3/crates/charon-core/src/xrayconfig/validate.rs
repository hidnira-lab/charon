//! The product and security rules for a Config. Errors come back per field, in
//! the same order and with the same keys as the Go core, the UI shows them.

use crate::proto::{Config, FieldError, Protocol, Rule, RuleKind};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const MAX_SERVERS: usize = 32;
pub const MAX_RULES: usize = 1000;
pub const MAX_STRING_LEN: usize = 256;

fn error(path: impl Into<String>, message_key: &str) -> FieldError {
    FieldError {
        path: path.into(),
        message_key: message_key.into(),
    }
}

/// Checks a Config against all rules. An empty list means it is valid.
pub fn validate_config(cfg: &Config, allow_app_rules: bool) -> Vec<FieldError> {
    let mut errs = Vec::new();

    let dns = cfg.settings.as_ref().map_or("", |s| s.custom_dns.trim());
    if !dns.is_empty() && resolver_addr(dns).is_none() {
        errs.push(error("settings.custom_dns", "error.settings.dns_invalid"));
    }

    if cfg.servers.len() > MAX_SERVERS {
        errs.push(error("servers", "error.servers.too_many"));
    }

    let mut seen_ids = HashSet::new();
    let mut seen_endpoints = HashSet::new();
    for (i, sv) in cfg.servers.iter().enumerate() {
        let at = |field: &str| format!("servers[{i}]{field}");
        let id = sv.id.trim();
        if id.is_empty() || id.len() > MAX_STRING_LEN {
            errs.push(error(at(".id"), "error.server.id_invalid"));
        } else if !seen_ids.insert(id) {
            errs.push(error(at(".id"), "error.server.id_duplicate"));
        }
        if sv.display_name.len() > MAX_STRING_LEN {
            errs.push(error(at(".display_name"), "error.server.name_too_long"));
        }
        if sv.protocol() != Protocol::VlessReality {
            errs.push(error(at(".protocol"), "error.server.protocol_unsupported"));
        }
        let addr = sv.address.trim();
        if !valid_host_or_ip(addr) {
            errs.push(error(at(".address"), "error.server.address_invalid"));
        }
        if sv.port == 0 || sv.port > 65535 {
            errs.push(error(at(".port"), "error.server.port_invalid"));
        }
        if !is_uuid(&sv.uuid) {
            errs.push(error(at(".uuid"), "error.server.uuid_invalid"));
        }
        match &sv.reality {
            None => errs.push(error(at(".reality"), "error.server.reality_missing")),
            Some(reality) => {
                let key = reality.public_key.trim();
                if key.is_empty()
                    || key.len() > MAX_STRING_LEN
                    || key.contains([' ', '\t', '\r', '\n'])
                {
                    errs.push(error(
                        at(".reality.public_key"),
                        "error.server.public_key_invalid",
                    ));
                }
                if !valid_domain(reality.server_name.trim()) {
                    errs.push(error(
                        at(".reality.server_name"),
                        "error.server.server_name_invalid",
                    ));
                }
                if reality.short_id.len() > 16
                    || !reality.short_id.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    errs.push(error(
                        at(".reality.short_id"),
                        "error.server.short_id_invalid",
                    ));
                }
                if reality.fingerprint.len() > MAX_STRING_LEN {
                    errs.push(error(
                        at(".reality.fingerprint"),
                        "error.server.fingerprint_invalid",
                    ));
                }
                if !addr.is_empty()
                    && !key.is_empty()
                    && !seen_endpoints.insert(format!("{}|{key}", addr.to_lowercase()))
                {
                    errs.push(error(at(""), "error.server.duplicate_endpoint"));
                }
            }
        }
        if sv.quota.as_ref().is_some_and(|q| q.billing_day > 31) {
            errs.push(error(
                at(".quota.billing_day"),
                "error.server.billing_day_invalid",
            ));
        }
    }

    if !cfg.servers.is_empty() {
        let chosen = cfg.chosen_server_id.as_str();
        if chosen.is_empty() || !seen_ids.contains(chosen) {
            errs.push(error("chosen_server_id", "error.chosen_server.unknown"));
        }
    }

    if let Some(split) = &cfg.split {
        validate_rules(
            "split.all_except_listed",
            &split.all_except_listed,
            allow_app_rules,
            &mut errs,
        );
        validate_rules(
            "split.only_listed",
            &split.only_listed,
            allow_app_rules,
            &mut errs,
        );
    }
    errs
}

fn validate_rules(path: &str, rules: &[Rule], allow_app_rules: bool, errs: &mut Vec<FieldError>) {
    if rules.len() > MAX_RULES {
        errs.push(error(path, "error.rules.too_many"));
        return;
    }
    let mut domains: Vec<(String, bool)> = Vec::new();
    let mut prefixes: Vec<Prefix> = Vec::new();
    let mut apps = HashSet::new();

    for (i, r) in rules.iter().enumerate() {
        let at = |field: &str| format!("{path}[{i}]{field}");
        let value = r.value.trim();
        if value.is_empty() || value.len() > MAX_STRING_LEN || r.label.len() > MAX_STRING_LEN {
            errs.push(error(at(".value"), "error.rule.value_invalid"));
            continue;
        }
        match r.kind() {
            RuleKind::RuleDomain => {
                let d = value.to_lowercase();
                if !valid_domain(&d) {
                    errs.push(error(at(".value"), "error.rule.domain_invalid"));
                    continue;
                }
                let sub = r.include_subdomains;
                if domains.iter().any(|(prev, prev_sub)| {
                    *prev == d
                        || (*prev_sub && is_subdomain(&d, prev))
                        || (sub && is_subdomain(prev, &d))
                }) {
                    errs.push(error(at(".value"), "error.rule.overlapping"));
                }
                domains.push((d, sub));
            }
            RuleKind::RuleCidr => {
                let Some(prefix) = Prefix::parse(value) else {
                    errs.push(error(at(".value"), "error.rule.cidr_invalid"));
                    continue;
                };
                if prefixes.iter().any(|p| p.overlaps(&prefix)) {
                    errs.push(error(at(".value"), "error.rule.overlapping"));
                }
                prefixes.push(prefix);
            }
            RuleKind::RuleApp => {
                if !allow_app_rules {
                    errs.push(error(
                        at(".kind"),
                        "error.rule.app_not_supported_on_platform",
                    ));
                } else if !apps.insert(value.to_lowercase()) {
                    errs.push(error(at(".value"), "error.rule.overlapping"));
                }
            }
            RuleKind::RuleUnspecified => {
                errs.push(error(at(".kind"), "error.rule.kind_unspecified"));
            }
        }
    }
}

fn is_subdomain(name: &str, of: &str) -> bool {
    name.strip_suffix(of)
        .is_some_and(|head| head.ends_with('.'))
}

/// An address with its prefix length, host bits cleared.
#[derive(Clone, Copy, Debug)]
pub(super) struct Prefix {
    addr: IpAddr,
    bits: u8,
}

impl Prefix {
    /// "a.b.c.d/n", "x::/n", or a bare address meaning that one host. A zone
    /// ("%eth0") is refused, it means nothing in a routing rule.
    pub(super) fn parse(s: &str) -> Option<Self> {
        let (addr, bits) = match s.rsplit_once('/') {
            Some((addr, bits)) => (addr, Some(bits)),
            None => (s, None),
        };
        let addr: IpAddr = addr.parse().ok()?;
        let max: u8 = if addr.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => max,
            Some(b) => {
                let digits = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
                if !digits || (b.len() > 1 && b.starts_with('0')) {
                    return None;
                }
                b.parse().ok().filter(|n| *n <= max)?
            }
        };
        Some(Self {
            addr: mask(addr, bits),
            bits,
        })
    }

    fn overlaps(&self, other: &Self) -> bool {
        let bits = self.bits.min(other.bits);
        // Different families never compare equal.
        mask(self.addr, bits) == mask(other.addr, bits)
    }
}

impl std::fmt::Display for Prefix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.addr, self.bits)
    }
}

fn mask(addr: IpAddr, bits: u8) -> IpAddr {
    match addr {
        IpAddr::V4(a) => {
            let m = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
            Ipv4Addr::from(u32::from(a) & m).into()
        }
        IpAddr::V6(a) => {
            let m = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
            Ipv6Addr::from(u128::from(a) & m).into()
        }
    }
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn valid_host_or_ip(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_STRING_LEN {
        return false;
    }
    s.parse::<IpAddr>().is_ok() || valid_domain(s)
}

fn valid_domain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_STRING_LEN
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.contains('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// Reads a DNS resolver that the user typed: one IPv4 or IPv6 address, with no
/// port, no name and no zone. Addresses that cannot be a resolver the tunnel can
/// reach (unspecified, loopback, multicast, link local, broadcast) are refused,
/// because the product rule is DNS through the tunnel.
pub fn resolver_addr(s: &str) -> Option<IpAddr> {
    let addr = s.trim().parse::<IpAddr>().ok()?.to_canonical();
    let link_local = match addr {
        IpAddr::V4(a) => a.is_link_local() || a.is_broadcast(),
        IpAddr::V6(a) => a.is_unicast_link_local(),
    };
    (!(addr.is_unspecified() || addr.is_loopback() || addr.is_multicast() || link_local))
        .then_some(addr)
}
