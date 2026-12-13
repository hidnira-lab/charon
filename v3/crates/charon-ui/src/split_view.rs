//! What the Split page says, decided apart from how it is drawn: whether typed
//! text is a rule, which rule already covers it, and the words of the route map.
//! Ported from v2 (`split_view.dart`, `rule_validator.dart`).

use crate::tr::Lang;
use charon_core::proto::{Rule, RuleKind};
use std::net::Ipv4Addr;

/// The first and last address of `a.b.c.d` or `a.b.c.d/n`, and `n`.
fn cidr(s: &str) -> Option<(u32, u32, u32)> {
    let (ip, bits) = match s.split_once('/') {
        Some((ip, bits)) => (ip, bits.parse::<u32>().ok().filter(|n| *n <= 32)?),
        None => (s, 32),
    };
    let ip = u32::from(ip.parse::<Ipv4Addr>().ok()?);
    let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
    Some((ip & mask, ip | !mask, bits))
}

/// The same test as the core: a rule it refuses would be dropped with the whole
/// change.
pub fn valid(input: &str, kind: RuleKind) -> bool {
    let input = input.trim();
    match kind {
        RuleKind::RuleDomain => {
            let name = input.strip_prefix("*.").unwrap_or(input);
            name.contains('.')
                && !name.starts_with('.')
                && !name.ends_with('.')
                && !name.contains("..")
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }
        RuleKind::RuleCidr => cidr(input).is_some(),
        _ => false,
    }
}

/// A domain is stored as the bare name plus "includes subdomains"; `*.` is only
/// how it is typed and shown.
pub fn new_rule(typed: &str, kind: RuleKind) -> Rule {
    let text = typed.trim();
    let wildcard = (kind == RuleKind::RuleDomain)
        .then(|| text.strip_prefix("*."))
        .flatten();
    let mut rule = Rule {
        value: wildcard.unwrap_or(text).into(),
        include_subdomains: wildcard.is_some(),
        ..Default::default()
    };
    rule.set_kind(kind);
    rule
}

/// What the list shows for a rule.
pub fn shown(rule: &Rule) -> String {
    if rule.kind() == RuleKind::RuleDomain
        && rule.include_subdomains
        && !rule.value.starts_with("*.")
    {
        format!("*.{}", rule.value)
    } else {
        rule.value.clone()
    }
}

/// The rule that already covers what is typed, as the list shows it.
pub fn conflict(input: &str, kind: RuleKind, rules: &[Rule]) -> Option<String> {
    let input = input.trim().to_ascii_lowercase();
    if input.is_empty() {
        return None;
    }
    let under = |name: &str, base: &str| {
        name == base
            || name
                .strip_suffix(base)
                .is_some_and(|head| head.ends_with('.'))
    };
    let mut same_kind = rules.iter().filter(|r| r.kind() == kind);
    match kind {
        RuleKind::RuleDomain => {
            let wild = input.starts_with("*.");
            let base = input.strip_prefix("*.").unwrap_or(&input);
            same_kind.find_map(|r| {
                let value = r.value.to_ascii_lowercase();
                let value_wild = value.starts_with("*.") || r.include_subdomains;
                let value_base = value.strip_prefix("*.").unwrap_or(&value);
                (value == input
                    || (value_wild && under(base, value_base))
                    || (wild && under(value_base, base)))
                .then(|| shown(r))
            })
        }
        RuleKind::RuleCidr => {
            let (start, end, _) = cidr(&input)?;
            same_kind.find_map(|r| {
                let (from, to, _) = cidr(&r.value)?;
                (start.max(from) <= end.min(to)).then(|| r.value.clone())
            })
        }
        _ => None,
    }
}

/// The line under a rule.
pub fn describe(rule: &Rule, lang: Lang) -> String {
    match rule.kind() {
        RuleKind::RuleDomain if rule.include_subdomains || rule.value.starts_with("*.") => {
            lang.split_helper_domain_wildcard().into()
        }
        RuleKind::RuleDomain => lang.split_helper_domain_exact().into(),
        RuleKind::RuleCidr => match cidr(&rule.value) {
            Some((.., bits)) if bits < 32 => lang.split_helper_cidr(1u64 << (32 - bits)),
            _ => lang.split_helper_single_ip().into(),
        },
        RuleKind::RuleApp => lang.split_helper_app(&rule.value),
        _ => String::new(),
    }
}

/// The words that depend on the rule list (board: `__rv()`).
#[derive(Debug, PartialEq)]
pub struct SplitView {
    /// "NO RULES", "4 RULES". Also the chip on the route map.
    pub count_line: String,
    /// Right side of the list header.
    pub tally: String,
    pub tun_note: String,
    pub dir_note: String,
    /// Each line, and whether it is the quiet "nothing yet".
    pub tun_list: Vec<(String, bool)>,
    pub dir_list: Vec<(String, bool)>,
}

impl SplitView {
    pub fn of(lang: Lang, connected: bool, only_listed: bool, rules: &[Rule]) -> Self {
        let n = rules.len() as u64;
        let count_line = if n == 0 {
            lang.split_count_none().into()
        } else {
            lang.split_count_n(n)
        };
        let tally = match (n, only_listed) {
            (0, _) => lang.split_rules_n(0),
            (_, true) => lang.split_rules_use_tunnel_tally(n),
            (_, false) => lang.split_rules_go_direct_tally(n),
        };
        let one = |s: &str| vec![(s.to_owned(), false)];
        let none = vec![(lang.split_nothing_yet().to_owned(), true)];
        let rule_note = if n == 0 {
            lang.split_no_rules_yet().into()
        } else {
            lang.split_rules_n(n)
        };
        let listed = |mark: &str| {
            rules
                .iter()
                .map(|r| (format!("{mark} {}", shown(r)), false))
                .collect::<Vec<_>>()
        };
        let (tun_note, dir_note, tun_list, dir_list) = if !connected {
            (
                lang.split_off_rules_wait().into(),
                lang.split_until_connect().into(),
                none,
                one(lang.split_everything()),
            )
        } else if only_listed {
            (
                rule_note,
                lang.split_the_default().into(),
                if n == 0 { none } else { listed("→") },
                one(lang.split_everything_else_direct()),
            )
        } else {
            (
                lang.split_the_default().into(),
                rule_note,
                one(lang.split_everything_else_tunnel()),
                if n == 0 { none } else { listed("×") },
            )
        };
        Self {
            count_line,
            tally,
            tun_note,
            dir_note,
            tun_list,
            dir_list,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RuleKind::{RuleCidr, RuleDomain};

    #[test]
    fn what_counts_as_a_rule() {
        for good in ["example.com", "*.example.com", "a-b.example.org"] {
            assert!(valid(good, RuleDomain), "{good}");
        }
        for bad in [
            "",
            "localhost",
            ".a.com",
            "a.com.",
            "a..com",
            "https://a.com",
        ] {
            assert!(!valid(bad, RuleDomain), "{bad}");
        }
        for good in ["198.51.100.7", "198.51.100.0/24", "0.0.0.0/0"] {
            assert!(valid(good, RuleCidr), "{good}");
        }
        for bad in ["198.51.100", "198.51.100.0/33", "256.0.0.1", "example.com"] {
            assert!(!valid(bad, RuleCidr), "{bad}");
        }
    }

    #[test]
    fn a_wildcard_is_typed_and_shown_but_not_stored() {
        let r = new_rule(" *.example.com ", RuleDomain);
        assert_eq!(
            (r.value.as_str(), r.include_subdomains),
            ("example.com", true)
        );
        assert_eq!(shown(&r), "*.example.com");
    }

    #[test]
    fn rules_may_not_overlap() {
        let rules = [
            new_rule("*.example.com", RuleDomain),
            new_rule("example.org", RuleDomain),
            new_rule("198.51.100.0/24", RuleCidr),
        ];
        let hit = |s: &str, k| conflict(s, k, &rules);
        let wild = Some("*.example.com".to_owned());
        assert_eq!(hit("media.example.com", RuleDomain), wild);
        assert_eq!(hit("EXAMPLE.com", RuleDomain), wild);
        assert_eq!(hit("notexample.com", RuleDomain), None);
        assert_eq!(hit("*.example.org", RuleDomain), Some("example.org".into()));
        assert_eq!(hit("a.example.org", RuleDomain), None);
        assert_eq!(
            hit("198.51.100.9", RuleCidr),
            Some("198.51.100.0/24".into())
        );
        assert_eq!(hit("203.0.113.1", RuleCidr), None);
    }

    #[test]
    fn the_route_map_words_follow_the_mode_and_the_tunnel() {
        let rules = [new_rule("example.com", RuleDomain)];
        let off = SplitView::of(Lang::En, false, false, &rules);
        assert_eq!(off.tun_list, [("nothing yet".into(), true)]);
        assert_eq!(off.count_line, "1 RULE");
        let except = SplitView::of(Lang::En, true, false, &rules);
        assert_eq!(except.dir_list, [("× example.com".into(), false)]);
        let only = SplitView::of(Lang::En, true, true, &rules);
        assert_eq!(only.tun_list, [("→ example.com".into(), false)]);
        assert_eq!(only.tally, "1 rule · use the tunnel");
    }
}
