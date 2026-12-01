use super::*;

fn doc(text: &str) -> toml::Value {
    toml::from_str(text).unwrap()
}

#[test]
fn legacy_agent_record_selects_recommended_variant_of_tuned_apps_only() {
    for (before, after) in [
        ("codex", "codex/recommended"),
        ("claude", "claude/recommended"),
        ("pi", "pi"),
        ("codex/recommended", "codex/recommended"),
    ] {
        let mut raw = doc(&format!("command = {before:?}"));
        upgrade_agent_record(&mut raw);
        assert_eq!(raw["command"].as_str(), Some(after), "{before}");
    }
}

#[test]
fn stamped_record_keeps_explicit_vanilla_selection() {
    let mut raw = doc("command = \"codex\"");
    stamp(&mut raw);
    upgrade_agent_record(&mut raw);
    assert_eq!(raw["command"].as_str(), Some("codex"));
    assert_eq!(raw[SCHEMA_KEY].as_integer(), Some(CURRENT));
}

#[test]
fn captured_snapshot_keeps_its_pinned_command_name() {
    let mut raw = doc(
        "command = \"codex\"\n[command_snapshot]\nname = \"codex\"\nkind = \"agent\"\ncmd = \"codex --yolo\"",
    );
    upgrade_agent_record(&mut raw);
    assert_eq!(raw["command"].as_str(), Some("codex"));
}

#[test]
fn settings_upgrade_runs_once_and_ignores_omitted_defaults() {
    let mut legacy = doc("[defaults]\nagent = \"claude\"");
    upgrade_settings(&mut legacy);
    assert_eq!(
        legacy["defaults"]["agent"].as_str(),
        Some("claude/recommended")
    );
    assert_eq!(legacy["defaults"][SCHEMA_KEY].as_integer(), Some(CURRENT));

    // A later vanilla choice survives reload.
    legacy["defaults"]
        .as_table_mut()
        .unwrap()
        .insert("agent".into(), "claude".into());
    upgrade_settings(&mut legacy);
    assert_eq!(legacy["defaults"]["agent"].as_str(), Some("claude"));

    let mut sparse = doc("[daemon]\nbind = \"127.0.0.1:1\"");
    upgrade_settings(&mut sparse);
    assert!(sparse.get("defaults").is_none());
}
