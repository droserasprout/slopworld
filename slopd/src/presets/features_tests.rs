use super::*;

fn app(features: &str) -> CommandPreset {
    toml::from_str(&format!(
        "name = \"agent\"\nkind = \"agent\"\ncmd = \"agent --embedded\"\nsettings_flag = \"--settings\"\n{features}"
    ))
    .unwrap()
}

fn feature(name: &str, body: &str) -> String {
    format!("[[features]]\nname = \"{name}\"\n{body}\n")
}

#[test]
fn enabled_features_flatten_in_order_with_settings_merged_once() {
    let preset = app(&[
        feature("quiet", "args = \"--quiet\""),
        feature(
            "calm",
            r#"settings = '{"motion":false,"env":{"A":"1"},"hooks":["one"]}'"#,
        ),
        feature(
            "off",
            "enabled = false\nargs = \"--never\"\nsettings = '{\"motion\":true}'",
        ),
        feature(
            "private",
            r#"args = "-c x=1"
settings = '{"env":{"B":"2"},"hooks":["two"],"motion":false}'"#,
        ),
    ]
    .concat());
    preset.validate_features().unwrap();

    let flat = preset.flattened().unwrap();
    assert_eq!(
        flat.cmd,
        r#"agent --embedded --quiet -c x=1 --settings '{"env":{"A":"1","B":"2"},"hooks":["one","two"],"motion":false}'"#
    );
    assert_eq!(flat.name, "agent");
    assert!(flat.features.is_empty());
    assert_eq!(flat.settings_flag, None);
    assert_eq!(preset.launch_cmd(), flat.cmd);
    // The stored definition keeps its bare command line for editors and files.
    assert_eq!(preset.cmd, "agent --embedded");
}

#[test]
fn disabling_every_feature_leaves_the_vanilla_command_line() {
    let preset = app(&[
        feature("quiet", "enabled = false\nargs = \"--quiet\""),
        feature("calm", "enabled = false\nsettings = '{\"motion\":false}'"),
    ]
    .concat());
    assert_eq!(preset.flattened().unwrap().cmd, "agent --embedded");
}

#[test]
fn settings_are_quoted_as_one_shell_argument() {
    let preset = app(&feature(
        "note",
        r#"settings = "{\"text\":\"it's $HOME\"}""#,
    ));
    let flat = preset.flattened().unwrap();
    let args = crate::sandbox::shell_split(&flat.cmd).unwrap();
    assert_eq!(args[2], "--settings");
    assert_eq!(args[3], r#"{"text":"it's $HOME"}"#);
    assert_eq!(args.len(), 4);
}

#[test]
fn enabled_features_that_disagree_are_rejected_by_name_and_path() {
    let preset = app(&[
        feature("one", r#"settings = '{"env":{"A":"1"}}'"#),
        feature("two", r#"settings = '{"env":{"A":"2"}}'"#),
    ]
    .concat());
    let error = preset.validate_features().unwrap_err().to_string();
    assert!(
        error.contains("\"one\"") && error.contains("\"two\"") && error.contains("env.A"),
        "{error}"
    );
    preset.flattened().unwrap_err();

    // The same pair is accepted once only one side is enabled.
    let preset = app(&[
        feature("one", r#"settings = '{"env":{"A":"1"}}'"#),
        feature(
            "two",
            "enabled = false\nsettings = '{\"env\":{\"A\":\"2\"}}'",
        ),
    ]
    .concat());
    preset.validate_features().unwrap();
}

#[test]
fn malformed_feature_definitions_are_rejected() {
    for features in [
        [feature("a", ""), feature("a", "")].concat(),
        feature("a/b", ""),
        feature("", ""),
        feature("a", "settings = 'not json'"),
        feature("a", "settings = '[1]'"),
        // Disabled features must still parse, so enabling one cannot break the app.
        feature("a", "enabled = false\nsettings = '{'"),
    ] {
        assert!(app(&features).validate_features().is_err(), "{features}");
    }

    let no_flag: CommandPreset = toml::from_str(&format!(
        "name = \"x\"\nkind = \"agent\"\ncmd = \"x\"\n{}",
        feature("a", "settings = '{}'")
    ))
    .unwrap();
    assert!(no_flag.validate_features().is_err());
    let spaced: CommandPreset =
        toml::from_str("name = \"x\"\nkind = \"agent\"\ncmd = \"x\"\nsettings_flag = \"--a --b\"")
            .unwrap();
    assert!(spaced.validate_features().is_err());
}

#[test]
fn table_commands_resolve_flattened_and_apps_stay_stored() {
    let mut table = crate::presets::Table::default();
    table.merge(crate::presets::PresetFile {
        sandbox: Vec::new(),
        command: vec![app(&feature("quiet", "args = \"--quiet\""))],
    });
    assert_eq!(
        table.command("agent").unwrap().cmd,
        "agent --embedded --quiet"
    );
    assert_eq!(table.app("agent").unwrap().cmd, "agent --embedded");
    assert_eq!(table.app("agent").unwrap().features.len(), 1);
    // A pre-features variant name runs its app with the app's own features.
    assert_eq!(
        table.command("agent/quiet").unwrap().cmd,
        "agent --embedded --quiet"
    );
}

#[test]
fn builtin_apps_have_valid_features() {
    for command in &crate::presets::Table::builtins().commands {
        command.validate_features().unwrap();
        command.flattened().unwrap();
    }
}
