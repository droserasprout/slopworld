use super::*;
use std::path::Path;

fn isolated_home() -> Option<PathBuf> {
    let root = crate::test_support::isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("home")).unwrap();
        command.env("HOME", root.join("home"));
    })?;
    Some(root.join("home"))
}

fn login(app: &str, profile: &str, file: &str, body: &serde_json::Value) {
    let table = crate::presets::Table::builtins();
    if !crate::profiles::dir(app, profile).unwrap().exists() {
        crate::profiles::create(&table, app, profile, false).unwrap();
    }
    let path = crate::profiles::dir(app, profile).unwrap().join(file);
    std::fs::write(path, body.to_string()).unwrap();
}

fn claude(profile: &str, account: &str) {
    login(
        "claude",
        profile,
        ".claude/.credentials.json",
        &serde_json::json!({"claudeAiOauth": {"accessToken": "t", "accountUuid": account}}),
    );
}

#[test]
fn with_no_profile_logged_in_nothing_is_read_not_even_this_computers_login() {
    let Some(home) = isolated_home() else { return };
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/.credentials.json"), "{}").unwrap();
    crate::profiles::create(
        &crate::presets::Table::builtins(),
        "claude",
        "default",
        false,
    )
    .unwrap();
    assert!(accounts(&Daemon::default(), "anthropic").is_empty());
}

#[test]
fn profiles_on_one_account_are_read_once_and_others_get_their_own_rows() {
    let Some(_) = isolated_home() else { return };
    claude("work", "acct-2");
    claude("default", "acct-1");
    claude("spare", "acct-1");
    // Logged out: no file, no account.
    crate::profiles::create(&crate::presets::Table::builtins(), "claude", "empty", false).unwrap();
    let found = accounts(&Daemon::default(), "anthropic");
    assert_eq!(
        found
            .iter()
            .map(|account| (account.source.as_str(), account.label.as_str()))
            .collect::<Vec<_>>(),
        [
            ("anthropic", " · default, spare"),
            ("anthropic~work", " · work")
        ]
    );
    assert!(
        found[0]
            .credentials
            .ends_with("default/.claude/.credentials.json")
    );

    let mut snapshot = crate::usage::parse(
        &serde_json::json!({"five_hour": {"utilization": 10}}),
        String::new(),
    );
    claim(&mut snapshot, &found[1]);
    claim(&mut snapshot, &found[1]);
    assert_eq!(snapshot.windows[0].key, "claude_session~work");
    assert!(snapshot.windows[0].label.ends_with(" · work"));
    assert!(!snapshot.windows[0].label.ends_with(" · work · work"));
    assert_eq!(base("claude_session~work"), "claude_session");
    assert_eq!(suffix("claude_session~work"), "~work");
    assert_eq!(suffix("claude_session"), "");
}

#[test]
fn a_codex_login_is_matched_by_its_account_id() {
    let Some(_) = isolated_home() else { return };
    for profile in ["default", "other"] {
        login(
            "codex",
            profile,
            ".codex/auth.json",
            &serde_json::json!({"tokens": {"access_token": "t", "account_id": "same"}}),
        );
    }
    let found = accounts(&Daemon::default(), "openai");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].label, "");
}

#[test]
fn a_settings_override_pins_one_file_but_the_old_default_spelling_does_not() {
    let Some(_) = isolated_home() else { return };
    claude("default", "acct-1");
    let mut d = Daemon {
        claude_credentials: DEFAULT_CLAUDE_CREDENTIALS.into(),
        ..Default::default()
    };
    assert!(
        accounts(&d, "anthropic")[0]
            .credentials
            .ends_with("default/.claude/.credentials.json")
    );
    // An older client saved the default expanded.
    d.claude_credentials = crate::config::expand(DEFAULT_CLAUDE_CREDENTIALS);
    assert!(
        accounts(&d, "anthropic")[0]
            .credentials
            .ends_with("default/.claude/.credentials.json")
    );
    d.claude_credentials = "/elsewhere/login.json".into();
    let found = accounts(&d, "anthropic");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].credentials, Path::new("/elsewhere/login.json"));
    // The pipelines read the account's file through the settings they are given.
    let settings = settings_for(&Daemon::default(), "anthropic", &found[0]);
    assert_eq!(
        settings.claude_credentials_path(),
        Path::new("/elsewhere/login.json")
    );
}
