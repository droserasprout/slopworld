use super::*;

#[test]
fn check_project_rejects_unsafe_names() {
    for name in ["../escape", "one/two", "/tmp/escape", ".", "..", r"one\two"] {
        let error = check_project(&ProjectCfg::at(name, "/tmp"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("path component"), "{name:?}: {error}");
    }
}

#[test]
fn startup_and_candidate_validation_share_the_agent_host_namespace() {
    let mut cfg = Config::default();
    cfg.daemon.token = "test-token".into();
    cfg.sessions.push(
        super::super::SessionCfg::named("same").with_state_id(crate::storage_id::draft_identity()),
    );
    cfg.host_terminals.push(super::super::HostTerminalCfg {
        name: "same".into(),
        id: crate::storage_id::draft_identity(),
        ..Default::default()
    });
    for error in [
        validate_config(&cfg).unwrap_err(),
        crate::storage::layout::validate(&cfg, &[]).unwrap_err(),
    ] {
        assert!(
            error
                .to_string()
                .contains("duplicate agent/host-shell name same")
        );
    }
    cfg.host_terminals[0].name = "different".into();
    validate_config(&cfg).unwrap();
    crate::storage::layout::validate(&cfg, &[]).unwrap();
}

#[test]
fn usage_intervals_beyond_the_client_limit_are_rejected() {
    let mut cfg = Config::default();
    cfg.daemon.token = "test-token".into();
    cfg.daemon.usage_poll_secs = crate::config::MAX_USAGE_POLL_SECS;
    validate_config(&cfg).unwrap();
    cfg.daemon.usage_poll_secs = i64::MAX as u64;
    assert!(
        validate_config(&cfg)
            .unwrap_err()
            .to_string()
            .contains("usage_poll_secs")
    );
    cfg.daemon.usage_poll_secs = 120;
    cfg.daemon.usage_items.insert(
        "claude_session".into(),
        crate::config::UsageItem {
            poll: true,
            interval_secs: Some(u64::MAX),
        },
    );
    assert!(
        validate_config(&cfg)
            .unwrap_err()
            .to_string()
            .contains("claude_session")
    );
}

#[test]
fn unresolved_default_preset_blocks_only_the_change_that_sets_it() {
    let mut old = Config::default();
    old.daemon.token = "test-token".into();
    old.defaults.agent = "missing-user-app".into();

    // Startup and unrelated commits keep working when an accepted default stops resolving.
    validate_config(&old).unwrap();
    crate::storage::layout::validate(&old, &[]).unwrap();
    let mut unrelated = old.clone();
    unrelated.projects.push(ProjectCfg::at("repo", "/tmp"));
    check_default_presets(Some(&old), &unrelated).unwrap();

    // Choosing a missing preset is still refused.
    let mut fresh = Config::default();
    fresh.daemon.token = "test-token".into();
    let error = check_default_presets(Some(&fresh), &old).unwrap_err();
    assert!(error.to_string().contains("missing-user-app"), "{error}");
    check_default_presets(None, &old).unwrap_err();
    check_default_presets(Some(&old), &fresh).unwrap();
}

#[test]
fn briefing_texts_are_limited_in_characters_and_refuse_control_characters() {
    use crate::shared::briefing::{PROJECT_TEXT_LIMIT, RULE_LIMIT};
    let valid = || {
        let mut cfg = Config::default();
        cfg.daemon.token = "test-token".into();
        cfg.projects.push(ProjectCfg::at("repo", "/tmp"));
        cfg
    };
    let with_rule = |text: String| {
        let mut cfg = valid();
        cfg.daemon.instructions.board.text = text;
        validate_config(&cfg)
    };
    let with_project = |text: String| {
        let mut cfg = valid();
        cfg.projects[0].instructions = text;
        validate_config(&cfg)
    };
    with_rule("é".repeat(RULE_LIMIT)).unwrap();
    with_rule("One.\n\tTwo.".into()).unwrap();
    with_project("é".repeat(PROJECT_TEXT_LIMIT)).unwrap();
    let message = |result: Result<()>| format!("{:#}", result.unwrap_err());
    let error = message(with_rule("é".repeat(RULE_LIMIT + 1)));
    assert!(
        error.contains("\"Board\"") && error.contains("at most 1200"),
        "{error}"
    );
    let error = message(with_project("é".repeat(PROJECT_TEXT_LIMIT + 1)));
    assert!(
        error.contains("\"repo\"") && error.contains("at most 2000"),
        "{error}"
    );
    for text in ["\u{1b}[2K", "a\rb", "\0"] {
        assert!(message(with_rule(text.into())).contains("control characters"));
        assert!(message(with_project(text.into())).contains("control characters"));
    }
}

#[test]
fn a_root_token_must_survive_the_request_header() {
    let mut cfg = Config::default();
    for token in [
        "test-token",
        "with inner space",
        "inner\ttab",
        "~!@#$%^&*()",
    ] {
        cfg.daemon.token = token.into();
        validate_config(&cfg).unwrap();
    }
    for token in ["töken", "to\nken", "to\u{7f}ken", " token", "token\t"] {
        cfg.daemon.token = token.into();
        for error in [
            validate_config(&cfg).unwrap_err(),
            crate::storage::layout::validate(&cfg, &[]).unwrap_err(),
        ] {
            assert!(format!("{error:#}").contains("HTTP header"), "{token:?}");
        }
    }
}
