use super::*;
use crate::config::{Config, SessionCfg};

fn resolved(cfg: &Config, session: &SessionCfg) -> Vec<String> {
    cfg.sandbox_of(session, &Default::default())
}

#[test]
fn every_switch_names_built_in_presets() {
    let table = crate::presets::Table::builtins();
    for switch in SWITCHES {
        for name in switch.off.iter().chain(switch.on) {
            assert!(
                table.sandbox(name).is_some(),
                "switch {} names a missing preset {name}",
                switch.id
            );
        }
    }
}

#[test]
fn with_every_switch_off_only_the_protections_apply() {
    let names = resolved(&Config::default(), &SessionCfg::default());
    for protection in [
        "hide-ssh",
        "hide-gpg",
        "hide-dev-tokens",
        "hide-cloud",
        "hide-secrets",
        "hide-browsers",
        "protect-startup",
    ] {
        assert!(
            names.iter().any(|name| name == protection),
            "{protection} missing from {names:?}"
        );
    }
    for access in [
        "ssh-agent",
        "docker",
        "systemd",
        "x11",
        "slopworld-control",
        "wayland",
        "audio",
    ] {
        assert!(
            !names.iter().any(|name| name == access),
            "{access} applied while off"
        );
    }
}

#[test]
fn a_global_switch_replaces_its_protection_with_its_access() {
    let mut cfg = Config::default();
    cfg.settings.defaults.allow.insert("ssh".into(), true);
    let names = resolved(&cfg, &SessionCfg::default());
    assert!(!names.iter().any(|name| name == "hide-ssh"));
    assert!(names.iter().any(|name| name == "ssh-agent"));
}

#[test]
fn an_agent_choice_overrides_the_global_one_both_ways() {
    let mut cfg = Config::default();
    cfg.settings.defaults.allow.insert("ssh".into(), true);
    let mut session = SessionCfg::default();
    session.allow.insert("ssh".into(), false);
    session.allow.insert("audio".into(), true);
    let names = resolved(&cfg, &session);
    assert!(names.iter().any(|name| name == "hide-ssh"));
    assert!(names.iter().any(|name| name == "audio"));
}

#[test]
fn an_unknown_switch_is_rejected() {
    let mut cfg = Config::default();
    cfg.settings.daemon.token = "token".into();
    cfg.settings.defaults.allow.insert("telepathy".into(), true);
    let error = crate::config::validate_config(&cfg)
        .unwrap_err()
        .to_string();
    assert!(error.contains("telepathy"), "{error}");
}
