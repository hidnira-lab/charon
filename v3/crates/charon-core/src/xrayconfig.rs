//! Validates Charon configurations and builds the Xray JSON strictly from typed
//! protobuf fields. It never accepts or forwards raw JSON, file paths or
//! executables. Ported from `v2/core/xrayconfig`, the golden files in
//! `testdata` pin the exact bytes.

mod validate;

pub use validate::{MAX_RULES, MAX_SERVERS, MAX_STRING_LEN, resolver_addr, validate_config};

use crate::proto::{Config, Protocol, Rule, RuleKind, Server, SplitMode};
use serde_json::{Map, Value, json};
use std::net::IpAddr;
use validate::Prefix;

pub const DEFAULT_DNS_RESOLVER: &str = "1.1.1.1";
pub const DEFAULT_FINGERPRINT: &str = "chrome";
pub const DEFAULT_FLOW: &str = "xtls-rprx-vision";
pub const DEFAULT_TRANSPORT: &str = "tcp";
pub const DEFAULT_TUN_NAME: &str = "charon0";
pub const DEFAULT_TUN_MTU: u32 = 1500;
pub const DEFAULT_TUN_GATEWAY_V4: &str = "198.18.0.1/16";
pub const DEFAULT_TUN_GATEWAY_V6: &str = "fdfe:dcba:9876::1/64";

const PRIVATE_CIDRS: [&str; 4] = [
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
];

/// Local runtime bindings that are not part of the user Config. Port 0 and an
/// empty string mean "not set".
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub dns_server: String,
    pub tun_name: String,
    /// Loopback SOCKS5 port for tunnel verification.
    pub socks_port: u16,
    /// Leave the TUN inbound out (needs `socks_port`): a core that is only tried,
    /// nothing of the machine changes.
    pub no_tun: bool,
    /// Loopback API port for the StatsService byte counters.
    pub stats_port: u16,
    /// True on Android, where VpnService handles per application rules.
    pub allow_app_rules: bool,
    /// TUN settings without the desktop only keys: the VpnService owns routes,
    /// DNS and the fd.
    pub android: bool,
}

/// Builds the Xray outbound for one server protocol, so that nothing outside the
/// builder assumes VLESS when another protocol is added (SCOPE1).
trait OutboundBuilder {
    fn outbound(&self, server: &Server) -> Result<Value, String>;
}

fn outbound_builder(protocol: Protocol) -> Option<&'static dyn OutboundBuilder> {
    match protocol {
        Protocol::VlessReality => Some(&VlessReality),
        Protocol::Unspecified => None,
    }
}

struct VlessReality;

impl OutboundBuilder for VlessReality {
    fn outbound(&self, sv: &Server) -> Result<Value, String> {
        let Some(reality) = &sv.reality else {
            return Err(format!("server {:?} is missing reality settings", sv.id));
        };
        let or = |value: &str, default: &str| match value.trim() {
            "" => default.to_owned(),
            set => set.to_owned(),
        };
        Ok(json!({
            "tag": "proxy",
            "protocol": "vless",
            "settings": { "vnext": [{
                "address": sv.address.trim(),
                "port": sv.port,
                "users": [{
                    "id": sv.uuid.trim(),
                    "encryption": "none",
                    "flow": or(&sv.flow, DEFAULT_FLOW),
                }],
            }]},
            "streamSettings": {
                "network": or(&sv.transport, DEFAULT_TRANSPORT),
                "security": "reality",
                "realitySettings": {
                    "show": false,
                    "fingerprint": or(&reality.fingerprint, DEFAULT_FINGERPRINT),
                    "serverName": reality.server_name.trim(),
                    "publicKey": reality.public_key.trim(),
                    "shortId": reality.short_id.trim(),
                },
            },
        }))
    }
}

/// A routing rule: what it matches, and where that goes.
fn route(key: &str, value: impl Into<Value>, outbound: &str) -> Value {
    let mut rule = Map::new();
    rule.insert("type".into(), "field".into());
    rule.insert(key.into(), value.into());
    rule.insert("outboundTag".into(), outbound.into());
    rule.into()
}

/// The formatted Xray JSON for the given active server and Config. The error
/// text never contains a key or an id of a user.
pub fn build(server: &Server, cfg: &Config, opts: &Options) -> Result<String, String> {
    if opts.no_tun && opts.socks_port == 0 {
        return Err("NoTUN needs a SOCKS port, or Xray has no inbound".into());
    }
    if let Some(first) = validate_config(cfg, opts.allow_app_rules).first() {
        return Err(format!(
            "invalid config at {}: {}",
            first.path, first.message_key
        ));
    }
    let builder = outbound_builder(server.protocol())
        .ok_or_else(|| format!("no outbound builder for protocol {}", server.protocol))?;
    let proxy = builder.outbound(server)?;

    let settings = cfg.settings.clone().unwrap_or_default();
    // The resolver the user chose wins, when it is a usable address.
    let dns = match resolver_addr(&settings.custom_dns) {
        Some(chosen) => chosen.to_string(),
        None => match opts.dns_server.trim() {
            "" => DEFAULT_DNS_RESOLVER.to_owned(),
            set => set.to_owned(),
        },
    };
    let ipv6_server = is_ipv6(&server.address);

    let mut inbounds = Vec::new();
    if !opts.no_tun {
        inbounds.push(tun_inbound(opts, &dns, ipv6_server));
    }
    if opts.socks_port > 0 {
        inbounds.push(json!({
            "tag": "socks-in",
            "listen": "127.0.0.1",
            "port": opts.socks_port,
            "protocol": "socks",
            "settings": { "udp": true },
        }));
    }

    let mut rules = Vec::new();
    if opts.stats_port > 0 {
        inbounds.push(json!({
            "tag": "api-in",
            "listen": "127.0.0.1",
            "port": opts.stats_port,
            "protocol": "dokodemo-door",
            "settings": { "address": "127.0.0.1" },
        }));
        rules.push(json!({ "type": "field", "inboundTag": ["api-in"], "outboundTag": "api" }));
    }
    // The verification probe has to cross the server in every split mode. Without
    // this rule Only listed sends it direct, and the probe tests the home network.
    if opts.socks_port > 0 {
        rules.push(route("inboundTag", vec!["socks-in"], "proxy"));
    }
    // Loopback always goes direct.
    rules.push(route("ip", vec!["127.0.0.0/8", "::1/128"], "direct"));
    // Block IPv6 while connected when the server is IPv4, so IPv6 cannot leak.
    if !ipv6_server {
        rules.push(route("ip", vec!["::/0"], "block"));
    }
    // The local network follows allow_local_network.
    let local = if settings.allow_local_network {
        "direct"
    } else {
        "block"
    };
    rules.push(route("ip", PRIVATE_CIDRS.to_vec(), local));

    // Split tunnel rules. Anything but Only listed means All except listed.
    let split = cfg.split.clone().unwrap_or_default();
    let only_listed = split.mode() == SplitMode::SplitOnlyListed;
    let (listed, matched, rest) = if only_listed {
        // On Android the VpnService only lets the listed apps and routes into the
        // TUN, so what reaches Xray from it is all meant for the tunnel. App rules
        // have no domain or IP form that could match here.
        let rest = if opts.android { "proxy" } else { "direct" };
        (&split.only_listed, "proxy", rest)
    } else {
        (&split.all_except_listed, "direct", "proxy")
    };
    let (domains, ips) = partition(listed);
    if !domains.is_empty() {
        rules.push(route("domain", domains, matched));
    }
    if !ips.is_empty() {
        rules.push(route("ip", ips, matched));
    }
    rules.push(route("network", "tcp,udp", rest));

    let mut root = json!({
        "log": { "loglevel": "warning" },
        "dns": { "servers": [dns], "tag": "dns-internal" },
        "inbounds": inbounds,
        "outbounds": [
            proxy,
            { "tag": "direct", "protocol": "freedom" },
            { "tag": "block", "protocol": "blackhole" },
        ],
        "routing": { "domainStrategy": "IPIfNonMatch", "rules": rules },
        "stats": {},
        "policy": { "system": { "statsOutboundUplink": true, "statsOutboundDownlink": true } },
    });
    if opts.stats_port > 0 {
        root["api"] = json!({ "tag": "api", "services": ["StatsService"] });
    }
    // Keys come out sorted (serde_json without "preserve_order"), like Go.
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

fn tun_inbound(opts: &Options, dns: &str, ipv6_server: bool) -> Value {
    let name = match opts.tun_name.trim() {
        "" => DEFAULT_TUN_NAME,
        set => set,
    };
    let mut settings = json!({ "name": name, "mtu": DEFAULT_TUN_MTU, "dns": [dns] });
    // On Android none of the rest is sent. Xray reads the fd from the environment
    // and does not touch routes there. "autoOutboundsInterface" would make it bind
    // its own sockets to a named interface it cannot discover on Android, those
    // sockets go through VpnService.protect instead.
    if !opts.android {
        // Route everything into the TUN. IPv6 goes in only when the server or the
        // DNS resolver is IPv6. Otherwise it stays out of the table on purpose:
        // "misconfigtun" below then makes Xray's own filters refuse every IPv6
        // connect at once, with no leak, and apps fall back to IPv4. Routed into
        // the TUN and dropped by the blackhole rule instead, the TUN accepts the
        // IPv6 connection first and Xray cuts it after, an app sees a reset and
        // does not fall back (a real test: every name with an AAAA record failed).
        // This holds whatever the kill switch is.
        let mut routes = vec!["0.0.0.0/0"];
        if ipv6_server || dns.parse::<IpAddr>().is_ok_and(|a| a.is_ipv6()) {
            routes.push("::/0");
        }
        // Addresses of the adapter itself. Without them Windows gives it a link
        // local IPv4 address only "after a few seconds" (the Xray docs), and until
        // then everything routed into the TUN is unreachable while the phase
        // already says Up (a real test: 4 to 31 seconds). The range is the
        // benchmark block (RFC 2544), the IPv6 one is a unique local prefix.
        settings["gateway"] = json!([DEFAULT_TUN_GATEWAY_V4, DEFAULT_TUN_GATEWAY_V6]);
        settings["autoSystemRoutingTable"] = json!(routes);
        // Loop protection: Xray binds its own connections to the interface of
        // the default route. Never left to the user.
        settings["autoOutboundsInterface"] = json!("auto");
        // Windows only. Xray's own WFP filters (gone when Xray exits, also on a
        // crash, while the persistent set of the Gate holds the line then) let the
        // traffic of other programs leave only through the TUN. "dns" keeps port
        // 53, 853 and the Windows DNS client off every other interface, which
        // closes the leak to a resolver on the local network that the Gate permits
        // with "allow local network". "misconfigtun" blocks an IP version that has
        // no route into the TUN. If the filters cannot be added Xray does not
        // start, so this fails closed.
        settings["autoSystemWfpBlockLeak"] = json!(["dns", "misconfigtun"]);
    }
    json!({
        "tag": "tun-in",
        "protocol": "tun",
        "settings": settings,
        "sniffing": {
            "enabled": true,
            "destOverride": ["http", "tls", "quic"],
            "routeOnly": true,
        },
    })
}

/// The listed rules as Xray domain and IP matchers. App rules have neither.
fn partition(rules: &[Rule]) -> (Vec<String>, Vec<String>) {
    let (mut domains, mut ips) = (Vec::new(), Vec::new());
    for r in rules {
        let value = r.value.trim();
        match r.kind() {
            RuleKind::RuleDomain => {
                let kind = if r.include_subdomains {
                    "domain"
                } else {
                    "full"
                };
                domains.push(format!("{kind}:{}", value.to_lowercase()));
            }
            RuleKind::RuleCidr => ips.extend(Prefix::parse(value).map(|p| p.to_string())),
            RuleKind::RuleApp | RuleKind::RuleUnspecified => {}
        }
    }
    (domains, ips)
}

fn is_ipv6(address: &str) -> bool {
    address.trim().parse::<IpAddr>().is_ok_and(|a| a.is_ipv6())
}

#[cfg(test)]
mod tests;
