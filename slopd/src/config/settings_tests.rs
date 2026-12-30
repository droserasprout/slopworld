use super::*;
use crate::config::{
    Config, HostTerminalCfg, LibraryItemCfg, ProjectCfg, SessionCfg, TOKEN_REDACTED,
};

fn workspace() -> Config {
    let mut cfg = Config {
        projects: vec![ProjectCfg::named("repo")],
        sessions: vec![SessionCfg::named("agent")],
        host_terminals: vec![HostTerminalCfg {
            name: "shell".into(),
            ..Default::default()
        }],
        library: vec![LibraryItemCfg::named("prompt")],
        ..Default::default()
    };
    cfg.daemon.token = "secret".into();
    cfg
}

#[test]
fn settings_serialization_excludes_workspace_and_runtime_serialization_stays_flat() {
    let cfg = workspace();
    let root = toml::Value::try_from(&cfg.settings).unwrap();
    for key in ["project", "session", "host_terminal", "library"] {
        assert!(root.get(key).is_none(), "{key}");
    }
    let view = toml::Value::try_from(&cfg).unwrap();
    assert_eq!(view.get("daemon"), root.get("daemon"));
    assert!(view.get("settings").is_none());
    assert_eq!(view["session"][0]["name"].as_str(), Some("agent"));
}

#[test]
fn root_replacement_retains_workspace_and_redacted_secret() {
    let old = workspace();
    let prepared = document::replace(&old, "", &format!(
        "[extension]\nnote = 'kept'\n[daemon]\nbind = '127.0.0.1:7717'\ntoken = '{TOKEN_REDACTED}'\n"
    )).unwrap();
    assert_eq!(prepared.candidate.daemon.token, "secret");
    assert_eq!(
        prepared.candidate.sessions[0].state_id,
        old.sessions[0].state_id
    );
    assert_eq!(prepared.candidate.projects[0].name, "repo");
    assert_eq!(prepared.candidate.host_terminals[0].name, "shell");
    assert_eq!(prepared.candidate.library[0].name, "prompt");
    let persisted: toml::Value = toml::from_str(&prepared.text).unwrap();
    assert_eq!(persisted["extension"]["note"].as_str(), Some("kept"));
    assert_eq!(persisted["daemon"]["token"].as_str(), Some("secret"));
    assert!(persisted.get("session").is_none());
    assert_eq!(old.daemon.token, "secret");
}

#[test]
fn patch_preserves_omission_and_applies_explicit_empty_false_and_zero() {
    let old = workspace();
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'secret'\nusage_poll_secs = 9\n[daemon.usage_items.claude]\npoll = true\n[daemon.extension]\nenabled = true\n[extension]\nkeep = 'yes'\nscalar = 'old'\nflag = true\ncount = 5\nitems = ['a']\n";
    let patch =
        toml::from_str("[daemon]\ntoken = ''\nusage_poll_secs = 0\n[daemon.usage_items.claude]\npoll = false\n[extension]\nflag = false\ncount = 0\nitems = []\n[extension.scalar]\nreplacement = 'new'\n")
            .unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();
    let raw: toml::Value = toml::from_str(&prepared.text).unwrap();
    assert_eq!(prepared.candidate.daemon.token, "");
    assert_eq!(prepared.candidate.daemon.usage_poll_secs, 0);
    assert!(!prepared.candidate.daemon.usage_items["claude"].poll);
    assert_eq!(raw["daemon"]["extension"]["enabled"].as_bool(), Some(true));
    assert_eq!(raw["extension"]["keep"].as_str(), Some("yes"));
    assert_eq!(
        raw["extension"]["scalar"]["replacement"].as_str(),
        Some("new")
    );
    assert_eq!(raw["extension"]["flag"].as_bool(), Some(false));
    assert_eq!(raw["extension"]["count"].as_integer(), Some(0));
    assert!(raw["extension"]["items"].as_array().unwrap().is_empty());
    assert_eq!(prepared.candidate.sessions.len(), 1);
}

#[test]
fn root_edits_reject_inline_sections_even_when_empty_and_malformed_settings() {
    let old = workspace();
    for key in ["project", "session", "host_terminal", "library"] {
        let text = format!("{key} = []");
        assert!(document::replace(&old, "", &text).is_err());
        assert!(document::patch(&old, "", toml::from_str(&text).unwrap()).is_err());
        assert!(document::patch(&old, &text, toml::from_str("").unwrap()).is_err());
    }
    assert!(document::replace(&old, "", "[daemon]\ntoken = false").is_err());
    assert!(document::patch(&old, "", toml::Value::Boolean(false)).is_err());
}

#[test]
fn unrelated_patch_persists_the_startup_clamp_but_a_patched_oversized_interval_is_refused() {
    let max = crate::config::MAX_USAGE_POLL_SECS;
    let mut old = workspace();
    old.daemon.usage_poll_secs = max;
    old.daemon.usage_items.insert(
        "claude".into(),
        toml::from_str(&format!("interval_secs = {max}")).unwrap(),
    );
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'secret'\nusage_poll_secs = 99999999999\n[daemon.usage_items.claude]\ninterval_secs = 99999999999\n";
    let patch = toml::from_str("[daemon]\nclaude_credentials = '/c'\n").unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();
    crate::config::validate_config(&prepared.candidate).unwrap();
    assert_eq!(prepared.candidate.daemon.usage_poll_secs, max);
    assert_eq!(
        prepared.candidate.daemon.usage_items["claude"].interval_secs,
        Some(max)
    );
    let saved: Settings = toml::from_str(&prepared.text).unwrap();
    assert_eq!(saved.daemon.usage_poll_secs, max);
    assert_eq!(saved.daemon.claude_credentials, "/c");
    let oversized = toml::from_str("[daemon]\nusage_poll_secs = 99999999999\n").unwrap();
    let prepared = document::patch(&old, text, oversized).unwrap();
    assert!(crate::config::validate_config(&prepared.candidate).is_err());
}

#[test]
fn usage_defaults_are_opt_in_with_a_two_minute_interval() {
    let defaults = crate::config::Daemon::default();
    assert_eq!(defaults.usage_poll_secs, 120);
    assert!(defaults.usage_items.is_empty());
    let omitted: crate::config::Daemon = serde_json::from_value(serde_json::json!({
        "bind": "127.0.0.1:7717",
        "usage_items": {"claude_session": {"interval_secs": 600}}
    }))
    .unwrap();
    assert_eq!(omitted.usage_poll_secs, 120);
    assert!(!omitted.usage_items["claude_session"].poll);
    let explicit: crate::config::Daemon = serde_json::from_value(serde_json::json!({
        "bind": "127.0.0.1:7717",
        "usage_poll_secs": 60,
        "usage_items": {"claude_session": {"poll": true}}
    }))
    .unwrap();
    assert_eq!(explicit.usage_poll_secs, 60);
    assert!(explicit.usage_items["claude_session"].poll);
}

#[test]
fn audio_output_patch_preserves_other_settings_and_reset_restores_automatic() {
    let old = workspace();
    let text = toml::to_string(&old.settings).unwrap();
    let patch = toml::from_str("[daemon.audio_output]\nbackend = 'pulse'\ndevice = 'headphones'\n")
        .unwrap();
    let prepared = document::patch(&old, &text, patch).unwrap();
    let saved: Settings = toml::from_str(&prepared.text).unwrap();
    assert_eq!(saved.daemon.audio_output.backend, AudioBackend::Pulse);
    assert_eq!(saved.daemon.audio_output.device, "headphones");
    assert_eq!(saved.daemon.token, old.daemon.token);
    let patch = toml::from_str("[daemon.audio_output]\nbackend = 'auto'\ndevice = ''\n").unwrap();
    let reset = document::patch(&prepared.candidate, &prepared.text, patch).unwrap();
    assert_eq!(
        reset.candidate.daemon.audio_output,
        AudioOutputSettings::default()
    );
    let invalid = toml::from_str("[daemon.audio_output]\nbackend = 'unknown'\n").unwrap();
    assert!(document::patch(&old, &text, invalid).is_err());
}

#[test]
fn pulse_backend_round_trips() {
    let settings: AudioOutputSettings =
        toml::from_str("backend = 'pulse'\ndevice = 'pipewire'\n").unwrap();
    assert_eq!(settings.backend, AudioBackend::Pulse);
    let encoded = toml::to_string(&settings).unwrap();
    assert!(encoded.contains("backend = \"pulse\""));
}

#[test]
fn settings_from_before_code_panes_still_load() {
    let settings: Settings =
        toml::from_str("[commands]\npager = 'bat'\neditor = 'micro'\nhighlighter = 'auto'\n")
            .unwrap();
    assert_eq!(settings.daemon.token, Settings::default().daemon.token);
}

#[test]
fn a_settings_parse_error_names_the_position_but_never_quotes_the_line() {
    let old = workspace();
    let text = "[daemon]\ntoken = \"SECRETSECRET\nbind = \"x\"\n";
    let replaced = document::replace(&old, "", text)
        .err()
        .expect("unterminated string");
    let patched = document::patch(&old, text, toml::from_str("").unwrap())
        .err()
        .expect("unterminated string");
    for error in [replaced, patched] {
        let message = format!("{error:#}");
        assert!(message.starts_with("parsing root settings: "), "{message}");
        assert!(message.contains("at line 2, column"), "{message}");
        assert!(!message.contains("SECRET"), "{message}");
    }
}

#[test]
fn replace_stores_the_text_as_given_and_restores_a_redacted_token_in_place() {
    let old = workspace();
    let text = format!(
        "# machine settings\n[daemon]\n# where clients connect\nbind   =   '127.0.0.1:7717'\ntoken = '{TOKEN_REDACTED}' # rotate by hand\n\n[extension]\nnote = 'kept'\n"
    );
    let prepared = document::replace(&old, "", &text).unwrap();
    assert_eq!(prepared.candidate.daemon.token, "secret");
    assert_eq!(
        prepared.text,
        text.replace(&format!("'{TOKEN_REDACTED}'"), "\"secret\"")
    );
    let unredacted = "# kept\n[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'other'\n";
    assert_eq!(
        document::replace(&old, "", unredacted).unwrap().text,
        unredacted
    );
}

#[test]
fn patch_edits_the_user_document_in_place_and_keeps_comments() {
    let old = workspace();
    let text = "# machine settings\n[daemon]\n# where clients connect\nbind = '127.0.0.1:7717' # loopback\ntoken = 'secret'\nusage_poll_secs = 9 # slow\n\n# my notes\n[extension]\nkeep = 'yes'\n";
    let patch = toml::from_str(
        "[daemon]\nusage_poll_secs = 30\n[daemon.audio_output]\nbackend = 'pulse'\n[extension]\nadded = 1\n",
    )
    .unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();
    for kept in [
        "# machine settings\n[daemon]\n# where clients connect\nbind = '127.0.0.1:7717' # loopback\ntoken = 'secret'\n",
        "usage_poll_secs = 30 # slow\n",
        "# my notes\n[extension]\nkeep = 'yes'\n",
    ] {
        assert!(
            prepared.text.contains(kept),
            "{kept:?} in {}",
            prepared.text
        );
    }
    let saved: Settings = toml::from_str(&prepared.text).unwrap();
    assert_eq!(saved.daemon.usage_poll_secs, 30);
    assert_eq!(saved.daemon.audio_output.backend, AudioBackend::Pulse);
    assert_eq!(
        prepared.candidate.daemon.audio_output.backend,
        AudioBackend::Pulse
    );
    let raw: toml::Value = toml::from_str(&prepared.text).unwrap();
    assert_eq!(raw["extension"]["added"].as_integer(), Some(1));
    // A sparse file stays sparse: untouched defaults are not written out.
    assert!(
        raw["daemon"].get("instructions").is_none(),
        "{}",
        prepared.text
    );
}

#[test]
fn a_leaf_added_to_an_omitted_section_keeps_the_rest_of_its_accepted_value() {
    let mut old = workspace();
    old.daemon.usage_items.insert(
        "claude_session".into(),
        toml::from_str("poll = true\ninterval_secs = 600").unwrap(),
    );
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'secret'\n";
    let patch = toml::from_str("[daemon.usage_items.codex]\npoll = true\n").unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();
    let items = &prepared.candidate.daemon.usage_items;
    assert_eq!(items["claude_session"].interval_secs, Some(600));
    assert!(items["codex"].poll);
    assert!(prepared.text.starts_with(text), "{}", prepared.text);
}

#[test]
fn a_patch_leaves_waiting_edits_in_the_file_and_out_of_the_candidate() {
    let mut old = workspace();
    old.daemon.usage_poll_secs = 60;
    old.daemon.usage_items.insert(
        "claude_session".into(),
        toml::from_str("poll = true\ninterval_secs = 600").unwrap(),
    );
    // Edited since startup: a value, a new token, and a section taken out.
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'next' # new\nusage_poll_secs = 9 # faster\n[extension]\nkeep = 'yes'\n";
    let patch = toml::from_str(
        "[daemon]\nclaude_credentials = '/c'\n[daemon.usage_items.codex]\npoll = true\n",
    )
    .unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();

    let mut expected = old.settings.clone();
    expected.daemon.claude_credentials = "/c".into();
    expected
        .daemon
        .usage_items
        .insert("codex".into(), toml::from_str("poll = true").unwrap());
    assert_eq!(
        toml::Value::try_from(&prepared.candidate.settings).unwrap(),
        toml::Value::try_from(&expected).unwrap()
    );

    assert!(
        prepared.text.contains("token = 'next' # new\n"),
        "{}",
        prepared.text
    );
    assert!(prepared.text.contains("usage_poll_secs = 9 # faster\n"));
    assert!(prepared.text.contains("keep = 'yes'\n"));
    let next: Settings = toml::from_str(&prepared.text).unwrap();
    assert_eq!(next.daemon.claude_credentials, "/c");
    assert!(next.daemon.usage_items["codex"].poll);
    assert!(!next.daemon.usage_items.contains_key("claude_session"));
}

#[test]
fn a_redacted_token_in_a_patch_changes_neither_the_token_nor_one_that_waits() {
    let old = workspace();
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'next'\n";
    let redacted = toml::from_str(&format!(
        "[daemon]\ntoken = '{}'\n",
        crate::config::TOKEN_REDACTED
    ))
    .unwrap();
    let prepared = document::patch(&old, text, redacted).unwrap();
    assert_eq!(prepared.candidate.daemon.token, "secret");
    assert_eq!(prepared.text, text);

    let rotation = toml::from_str("[daemon]\ntoken = 'rotated'\n").unwrap();
    let prepared = document::patch(&old, text, rotation).unwrap();
    assert_eq!(prepared.candidate.daemon.token, "rotated");
    let saved: Settings = toml::from_str(&prepared.text).unwrap();
    assert_eq!(saved.daemon.token, "rotated");
}

#[test]
fn a_hidden_token_in_a_replacement_keeps_the_one_that_waits_in_the_file() {
    let old = workspace();
    let text = |token: &str| format!("[daemon]\nbind = '127.0.0.1:7717'\ntoken = {token}\n");
    let hidden = text(&format!("'{TOKEN_REDACTED}'"));

    let prepared = document::replace(&old, &text("'next'"), &hidden).unwrap();
    assert_eq!(prepared.text, text("\"next\""));
    assert_eq!(prepared.candidate.daemon.token, "secret");

    // Nothing usable waits: the accepted token stays in the file.
    for current in ["", "[daemon", &text("' '"), &text("7"), &hidden] {
        let prepared = document::replace(&old, current, &hidden).unwrap();
        assert_eq!(prepared.text, text("\"secret\""), "{current}");
        assert_eq!(prepared.candidate.daemon.token, "secret");
    }

    // A token the user typed wins over the waiting one and applies at once.
    let prepared = document::replace(&old, &text("'next'"), &text("'typed'")).unwrap();
    assert_eq!(prepared.text, text("'typed'"));
    assert_eq!(prepared.candidate.daemon.token, "typed");
}

#[test]
fn a_waiting_edit_with_a_wrong_value_does_not_block_a_patch() {
    let old = workspace();
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'secret'\nusage_poll_secs = 'often'\n";
    let patch = toml::from_str("[daemon]\nclaude_credentials = '/c'\n").unwrap();
    let prepared = document::patch(&old, text, patch).unwrap();
    assert_eq!(prepared.candidate.daemon.claude_credentials, "/c");
    assert!(prepared.text.contains("usage_poll_secs = 'often'\n"));
    assert!(prepared.text.contains("claude_credentials = \"/c\"\n"));
}

#[test]
fn a_settings_value_error_names_the_position_but_never_the_value() {
    let old = workspace();
    let text = "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 4242424242\n";
    let message = format!(
        "{:#}",
        document::replace(&old, "", text).err().expect("token type")
    );
    assert!(message.starts_with("decoding root settings: "), "{message}");
    assert!(!message.contains("4242424242"), "{message}");
}
