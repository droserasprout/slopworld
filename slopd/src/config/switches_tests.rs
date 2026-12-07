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
        "hide-forges",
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
    // The keys stay hidden: `ssh` requires hide-ssh and re-exposes only what ssh needs.
    let hide = names.iter().position(|name| name == "hide-ssh").unwrap();
    let access = names.iter().position(|name| name == "ssh").unwrap();
    assert!(hide < access, "{names:?}");
}

#[test]
fn an_allowed_path_wins_over_another_switch_hide_list() {
    // hide-secrets hides ~/.1password; the SSH switch mounts it for the 1Password agent.
    let mut cfg = Config::default();
    cfg.settings.defaults.allow.insert("ssh".into(), true);
    let names = resolved(&cfg, &SessionCfg::default());
    let secrets = names
        .iter()
        .position(|name| name == "hide-secrets")
        .unwrap();
    let access = names.iter().position(|name| name == "ssh").unwrap();
    assert!(secrets < access, "{names:?}");
}

#[test]
fn app_and_agent_presets_cannot_apply_what_a_switch_owns() {
    let session = SessionCfg {
        sandbox: vec![
            "containers".into(),
            "slopworld-control".into(),
            "slopworld-dev".into(),
        ],
        ..Default::default()
    };
    let names = resolved(&Config::default(), &session);
    assert!(
        !names
            .iter()
            .any(|name| name == "containers" || name == "slopworld-control")
    );
    assert!(names.iter().any(|name| name == "slopworld-dev"));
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
