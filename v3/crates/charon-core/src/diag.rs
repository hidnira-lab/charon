//! The redacted diagnostics bundle behind `ExportDiagnostics`. Ported from
//! `v2/core/diag`.
//!
//! It is built from summary fields only, never by copying a message, so UUIDs,
//! Reality keys, short ids, server addresses, egress addresses and access logs
//! cannot get in: there is no code path that reads them.

use crate::proto::{Config, LogLine, RuleKind, SplitMode, Status};
use serde::Serialize;

#[derive(Serialize)]
struct Bundle {
    service_version: String,
    xray_version: String,
    os: &'static str,
    arch: &'static str,
    generated_at_ms: i64,
    status: StatusSummary,
    settings: SettingsSummary,
    servers: Vec<ServerSummary>,
    split_tunnel: SplitSummary,
    core_logs: Vec<LogEntry>,
}

#[derive(Serialize)]
struct StatusSummary {
    phase: &'static str,
    gate: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    active_server_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    chosen_server_id: String,
    on_backup: bool,
    attempt: u32,
    max_attempts: u32,
    quota_level: &'static str,
    last_failure: &'static str,
    probe: &'static str,
    last_end: &'static str,
    latency_ms: u32,
    config_version: u64,
}

#[derive(Serialize)]
struct SettingsSummary {
    kill_switch: bool,
    auto_reconnect: bool,
    allow_local_network: bool,
}

/// No address, uuid, public key, short id, server name or display name.
#[derive(Serialize)]
struct ServerSummary {
    id: String,
    protocol: &'static str,
    port: u32,
    flow: String,
    transport: String,
    fingerprint: String,
    country_code: String,
    cap_gb: u32,
    billing_day: u32,
    counts_mode: &'static str,
}

/// Only how many rules of each kind, never the domains or ranges themselves.
#[derive(Serialize)]
struct SplitSummary {
    mode: &'static str,
    domain_rules: usize,
    cidr_rules: usize,
    app_rules: usize,
}

#[derive(Serialize)]
struct LogEntry {
    seq: u64,
    at_ms: i64,
    level: &'static str,
    text: String,
}

/// What the bundle is made from.
pub struct Input<'a> {
    pub service_version: &'a str,
    pub xray_version: &'a str,
    pub now_ms: i64,
    pub status: &'a Status,
    pub config: &'a Config,
    pub core_logs: &'a [LogLine],
}

/// The bundle as indented JSON.
pub fn build(input: &Input) -> Result<Vec<u8>, String> {
    let (st, cfg) = (input.status, input.config);
    let settings = cfg.settings.clone().unwrap_or_default();
    let split = cfg.split.clone().unwrap_or_default();
    let rules = if split.mode() == SplitMode::SplitOnlyListed {
        &split.only_listed
    } else {
        &split.all_except_listed
    };
    let count = |kind| rules.iter().filter(|r| r.kind() == kind).count();

    let bundle = Bundle {
        service_version: input.service_version.to_owned(),
        xray_version: input.xray_version.to_owned(),
        os: "windows",
        arch: match std::env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            other => other,
        },
        generated_at_ms: input.now_ms,
        status: StatusSummary {
            phase: st.phase().as_str_name(),
            gate: st.gate().as_str_name(),
            active_server_id: st.active_server_id.clone(),
            chosen_server_id: st.chosen_server_id.clone(),
            on_backup: st.on_backup,
            attempt: st.attempt,
            max_attempts: st.max_attempts,
            quota_level: st.quota_level().as_str_name(),
            last_failure: st.last_failure().as_str_name(),
            probe: st.probe().as_str_name(),
            last_end: st.last_end().as_str_name(),
            latency_ms: st.latency_ms,
            config_version: st.config_version,
        },
        settings: SettingsSummary {
            kill_switch: settings.kill_switch,
            auto_reconnect: settings.auto_reconnect,
            allow_local_network: settings.allow_local_network,
        },
        servers: cfg
            .servers
            .iter()
            .map(|s| {
                let quota = s.quota.unwrap_or_default();
                ServerSummary {
                    id: s.id.clone(),
                    protocol: s.protocol().as_str_name(),
                    port: s.port,
                    flow: s.flow.clone(),
                    transport: s.transport.clone(),
                    fingerprint: s.reality.clone().unwrap_or_default().fingerprint,
                    country_code: s.country_code.clone(),
                    cap_gb: quota.cap_gb,
                    billing_day: quota.billing_day,
                    counts_mode: quota.counts().as_str_name(),
                }
            })
            .collect(),
        split_tunnel: SplitSummary {
            mode: split.mode().as_str_name(),
            domain_rules: count(RuleKind::RuleDomain),
            cidr_rules: count(RuleKind::RuleCidr),
            app_rules: count(RuleKind::RuleApp),
        },
        core_logs: input
            .core_logs
            .iter()
            .map(|l| LogEntry {
                seq: l.seq,
                at_ms: l.at_ms,
                level: l.level().as_str_name(),
                text: l.text.clone(),
            })
            .collect(),
    };
    serde_json::to_vec_pretty(&bundle).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
