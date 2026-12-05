use super::*;
use crate::application::EventPublisher;

/// Most cases carry no project choices; this keeps them free of the ID table.
fn convert(text: &str) -> Result<(Layer, Layer), ImportError> {
    super::convert(text, &ProjectIds::new())
}

#[test]
fn resolves_the_mod_project_filter_names_to_project_ids() {
    let projects: ProjectIds = [("alpha", "id-a"), ("beta", "id-b")]
        .into_iter()
        .map(|(name, id)| (name.to_owned(), id.to_owned()))
        .collect();
    let filter = |value: &str| {
        let text = format!("theme = 'nord'\nsidebarFilter = {value:?}\n");
        super::convert(&text, &projects)
            .unwrap()
            .1
            .get("sidebarProjects")
            .cloned()
    };
    // Every project stays the absent key, so projects added later still show.
    assert_eq!(filter(""), None);
    assert_eq!(
        filter("beta\n[none]\nalpha"),
        Some(json!(["", "id-a", "id-b"]))
    );
    // The explicit empty selection and names without a project hide everything.
    assert_eq!(filter("[no projects]"), Some(json!([])));
    assert_eq!(filter("gone"), Some(json!([])));
    assert_eq!(filter("gone\nbeta"), Some(json!(["id-b"])));
}

#[test]
fn maps_xml_ids_and_only_imports_into_an_empty_preferences_store() {
    let temp = tempfile::tempdir().unwrap();
    let store =
        super::super::Store::new(temp.path().join("preferences.json"), EventPublisher::new(4));
    store
        .save(
            "desktop",
            &crate::shared::wire::ClientPreferencesUpdate {
                expected_revision: Some(0),
                device_json: Some(
                    r#"{"workspace":{"focused":"settings","sidebarVisible":true}}"#.into(),
                ),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(store.get("desktop").unwrap().can_import_profile);
    let text = include_str!("profile_fixture.xml");
    assert!(store.import(Some(text), &ProjectIds::new()).unwrap().ok);
    let settings = store.get("desktop").unwrap();
    let shared: Value = serde_json::from_str(&settings.shared_json).unwrap();
    let device: Value = serde_json::from_str(&settings.device_json).unwrap();
    assert_eq!(shared["uiTheme"], "dracula");
    assert!(shared.get("terminalTheme").is_none());
    assert_eq!(shared["codeLineNumbers"], false);
    assert_eq!(device["terminalFont"], "A & B Mono");
    assert_eq!(device["terminalSize"], 17.0);
    assert_eq!(device["workspace"]["sidebarTab"], "agents");
    assert_eq!(device["workspace"]["sidebarVisible"], false);
    assert_eq!(device["workspace"]["focused"], "settings");
    assert!(!settings.can_import_profile);
    assert_eq!(device["statusbarClock"], "12h");
    assert!(matches!(
        store.import(Some(text), &ProjectIds::new()),
        Err(ImportError::Save(SaveError::Conflict))
    ));
}

#[test]
fn reads_the_current_toml_profile_format() {
    let (shared, device) = convert("theme = 'nord'\nsidebarWidth = 240.0\n").unwrap();
    assert_eq!(shared["terminalTheme"], "nord");
    assert_eq!(device["sidebarWidth"], 240.0);
}

#[test]
fn preserves_device_choices_and_custom_theme_ids() {
    let (shared, device) = convert(
        r##"
uiScheme = "my-ui-theme"
theme = "match-ui"
cursorColor = "#123abc"
codePygmentsTheme = "monokai"
uiFontSize = 18
fullscreen = false
inhibitScreensaver = false
foldedProjects = "first\nsecond"
sidebarOpenFilesVisible = false
statusbarSummaryPosition = "center"
statusbarClockPosition = "hidden"
timeFormat = "12-hour"
dateFormat = "dd/MM/yyyy"
usageIcons = "codex=Steel\nclaude=Gold"
radio = "station:96"
radioOutput = "server"
radioHiddenSources = "ost\nspotify"
radioVolume = 0.25
radioMute = true
radioStopOnExit = false
askOnExit = false
stopSessionsOnExit = true
visualEffects = "mild"
sidebarAgentStatus = "active,shells"
"##,
    )
    .unwrap();
    assert_eq!(shared["uiTheme"], "my-ui-theme");
    assert_eq!(shared["terminalTheme"], "match-ui");
    assert_eq!(shared["terminalCursorColor"], "#123abc");
    assert_eq!(shared["codeTheme/pygments"], "monokai");
    assert_eq!(device["uiFontSize"], 18.0);
    assert_eq!(device["fullscreen"], false);
    assert_eq!(device["inhibitScreensaver"], false);
    assert_eq!(
        device["sidebarFolds"],
        json!(["project:first", "project:second", "section:open"])
    );
    assert_eq!(device["statusbarSummaryPosition"], "center");
    assert_eq!(device["statusbarClockPosition"], "hidden");
    assert_eq!(device["timeFormat"], "12-hour");
    assert_eq!(device["dateFormat"], "dd/MM/yyyy");
    assert_eq!(
        device["usageIcons"],
        json!({"codex": "Steel", "claude": "Gold"})
    );
    assert_eq!(device["radio"], "station:96");
    assert_eq!(device["radioOutput"], "host");
    assert_eq!(device["radioHiddenSources"], json!(["ost", "spotify"]));
    assert_eq!(device["radioVolume"], 0.25);
    assert_eq!(device["radioMute"], true);
    assert_eq!(device["radioStopOnExit"], false);
    assert_eq!(device["askOnExit"], false);
    assert_eq!(device["stopSessionsOnExit"], true);
    assert!(!device.contains_key("visualEffects"));
    assert_eq!(device["sidebarAgentStatus"], "active,shells");
}

#[test]
fn resetting_an_imported_option_removes_it_for_that_device_only() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("preferences.json");
    let store = super::super::Store::new(path.clone(), EventPublisher::new(4));
    store
        .import(Some("fontName = 'Example Mono'"), &ProjectIds::new())
        .unwrap();
    let revision = store.get("desktop").unwrap().revision;
    let reset = store
        .save(
            "desktop",
            &crate::shared::wire::ClientPreferencesUpdate {
                expected_revision: Some(revision),
                device_json: Some("{}".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(reset.device_json, "{}");
    let reopened = super::super::Store::new(path, EventPublisher::new(4));
    assert_eq!(reopened.get("desktop").unwrap().device_json, "{}");
    assert!(
        reopened
            .get("other")
            .unwrap()
            .device_json
            .contains("Example Mono")
    );
}
