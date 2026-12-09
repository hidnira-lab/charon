//! Reading what Xray prints. Ported from `v2/platform/windows/supervisor`.
//! Plain text matching, no platform calls.

use charon_core::proto::{FailureReason, LogLevel};

/// The level of one line of Xray output, and whether it belongs to the access
/// log (a connection Xray accepted) rather than the core log.
pub fn classify_line(line: &str) -> (LogLevel, bool) {
    let lower = line.to_lowercase();
    let level = if lower.contains("[error]") || lower.contains("failed") {
        LogLevel::Error
    } else if lower.contains("[warning]") || lower.contains("warn") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    };
    (
        level,
        lower.contains("accepted ") || lower.contains("from "),
    )
}

/// Why Xray stopped by itself, from what it printed before.
pub fn classify_failure(output: &str) -> FailureReason {
    let lower = output.to_lowercase();
    if lower.contains("address already in use")
        || lower.contains("only one usage of each socket address")
    {
        FailureReason::FailurePortInUse
    } else if lower.contains("wintun") || (lower.contains("tun") && lower.contains("adapter")) {
        FailureReason::FailureAdapterFailed
    } else if lower.contains("failed to read config")
        || lower.contains("failed to load config")
        || lower.contains("invalid config")
    {
        FailureReason::FailureConfigRejected
    } else {
        FailureReason::FailureXrayExited
    }
}

/// `1.2.3` from the first line of `xray version` that starts with `Xray `.
pub fn parse_xray_version(output: &str) -> Option<String> {
    output.lines().find_map(|l| {
        let v = l.strip_prefix("Xray ")?.split_whitespace().next()?;
        let parts: Vec<_> = v.split('.').collect();
        let ok = parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        ok.then(|| v.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_gets_its_level_and_its_log() {
        assert_eq!(classify_line("[Info] started"), (LogLevel::Info, false));
        assert_eq!(classify_line("[Warning] slow"), (LogLevel::Warn, false));
        assert_eq!(
            classify_line("[Error] dial failed"),
            (LogLevel::Error, false)
        );
        // `failed` outranks `warn`, and the match ignores case.
        assert_eq!(classify_line("WARN: it FAILED").0, LogLevel::Error);
        assert_eq!(
            classify_line("from 192.0.2.7:5000 accepted tcp:example.com:443"),
            (LogLevel::Info, true)
        );
    }

    #[test]
    fn a_dead_xray_is_told_apart_by_its_last_words() {
        use FailureReason::*;
        let cases = [
            ("listen tcp: address already in use", FailurePortInUse),
            (
                "Only one usage of each socket address is normally permitted",
                FailurePortInUse,
            ),
            ("failed to create wintun device", FailureAdapterFailed),
            ("cannot open TUN adapter", FailureAdapterFailed),
            ("Failed to read config file", FailureConfigRejected),
            ("invalid config: no outbounds", FailureConfigRejected),
            // What Xray 26.10.31 prints for a key it cannot use. v2 did not know
            // this line and counted it as a plain exit.
            (
                "Failed to start: main: failed to load config files: [stdin:] > infra/conf: invalid \"password\"",
                FailureConfigRejected,
            ),
            ("segmentation fault", FailureXrayExited),
            ("", FailureXrayExited),
        ];
        for (out, want) in cases {
            assert_eq!(classify_failure(out), want, "{out:?}");
        }
    }

    #[test]
    fn the_version_is_read_from_the_banner_only() {
        let out = "Xray 26.10.31 (Xray, Penetrates Everything.) 1a2b3c (go1.26 windows/amd64)\nA unified platform\n";
        assert_eq!(parse_xray_version(out).as_deref(), Some("26.10.31"));
        assert_eq!(parse_xray_version("no banner"), None);
        assert_eq!(parse_xray_version("Xray 26.10"), None);
        assert_eq!(parse_xray_version("Xray 26.10.x"), None);
        assert_eq!(
            parse_xray_version("junk\nXray 1.2.3\nXray 4.5.6").as_deref(),
            Some("1.2.3")
        );
    }
}
