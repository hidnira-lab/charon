//! The changes the Servers and Split pages make to the Config. The UI is its
//! only writer; the service takes exactly the next version.

use charon_core::proto::{Config, Rule, Server, SplitMode};

pub const MAX_SERVERS: usize = 32;
pub const MAX_RULES: usize = 1000;

pub fn add_server(cfg: &mut Config, server: Server) -> bool {
    if cfg.servers.len() >= MAX_SERVERS || cfg.servers.iter().any(|s| s.id == server.id) {
        return false;
    }
    if cfg.chosen_server_id.is_empty() {
        cfg.chosen_server_id = server.id.clone();
    }
    cfg.servers.push(server);
    true
}

pub fn update_server(cfg: &mut Config, server: Server) -> bool {
    match cfg.servers.iter_mut().find(|s| s.id == server.id) {
        Some(old) => {
            *old = server;
            true
        }
        None => false,
    }
}

/// The chosen server moves to the first of the list when it is the one removed.
pub fn delete_server(cfg: &mut Config, id: &str) -> bool {
    let before = cfg.servers.len();
    cfg.servers.retain(|s| s.id != id);
    if cfg.chosen_server_id == id {
        cfg.chosen_server_id = cfg
            .servers
            .first()
            .map_or_else(String::new, |s| s.id.clone());
    }
    cfg.servers.len() != before
}

/// All except listed until the user says otherwise.
pub fn mode(cfg: &Config) -> SplitMode {
    match cfg.split.as_ref().map(|s| s.mode()) {
        Some(SplitMode::SplitOnlyListed) => SplitMode::SplitOnlyListed,
        _ => SplitMode::SplitAllExceptListed,
    }
}

/// The list of the mode in use; each mode keeps its own.
pub fn rules(cfg: &Config) -> &[Rule] {
    let only = mode(cfg) == SplitMode::SplitOnlyListed;
    cfg.split.as_ref().map_or(&[], |s| {
        if only {
            &s.only_listed
        } else {
            &s.all_except_listed
        }
    })
}

fn rules_mut(cfg: &mut Config) -> &mut Vec<Rule> {
    let only = mode(cfg) == SplitMode::SplitOnlyListed;
    let split = cfg.split.get_or_insert_default();
    if only {
        &mut split.only_listed
    } else {
        &mut split.all_except_listed
    }
}

pub fn set_mode(cfg: &mut Config, next: SplitMode) -> bool {
    if mode(cfg) == next {
        return false;
    }
    cfg.split.get_or_insert_default().set_mode(next);
    true
}

pub fn add_rule(cfg: &mut Config, rule: Rule) -> bool {
    if rules(cfg).len() >= MAX_RULES {
        return false;
    }
    rules_mut(cfg).push(rule);
    true
}

pub fn remove_rule(cfg: &mut Config, index: usize) -> bool {
    if index >= rules(cfg).len() {
        return false;
    }
    rules_mut(cfg).remove(index);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str) -> Server {
        Server {
            id: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_first_server_is_chosen_and_the_choice_survives_a_delete() {
        let mut cfg = Config::default();
        assert!(add_server(&mut cfg, server("SRV-01")));
        assert!(add_server(&mut cfg, server("SRV-02")));
        assert!(!add_server(&mut cfg, server("SRV-02")));
        assert_eq!(cfg.chosen_server_id, "SRV-01");
        assert!(delete_server(&mut cfg, "SRV-01"));
        assert_eq!(cfg.chosen_server_id, "SRV-02");
        assert!(delete_server(&mut cfg, "SRV-02"));
        assert_eq!(cfg.chosen_server_id, "");
        for i in 0..MAX_SERVERS {
            assert!(add_server(&mut cfg, server(&format!("SRV-{i:02}"))));
        }
        assert!(!add_server(&mut cfg, server("SRV-99")));
    }

    #[test]
    fn each_mode_keeps_its_own_list() {
        let mut cfg = Config::default();
        let rule = |v: &str| Rule {
            value: v.into(),
            ..Default::default()
        };
        assert!(add_rule(&mut cfg, rule("a.example.com")));
        assert!(set_mode(&mut cfg, SplitMode::SplitOnlyListed));
        assert!(!set_mode(&mut cfg, SplitMode::SplitOnlyListed));
        assert!(rules(&cfg).is_empty());
        assert!(!remove_rule(&mut cfg, 0));
        assert!(add_rule(&mut cfg, rule("b.example.com")));
        assert!(set_mode(&mut cfg, SplitMode::SplitAllExceptListed));
        assert_eq!(rules(&cfg), [rule("a.example.com")]);
        assert!(remove_rule(&mut cfg, 0));
        assert!(rules(&cfg).is_empty());
    }
}
