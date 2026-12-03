use super::*;
use crate::application::EventPublisher;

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
    assert!(store.import(Some(text)).unwrap().ok);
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
        store.import(Some(text)),
        Err(ImportError::Save(SaveError::Conflict))
    ));
}

#[test]
fn reads_the_current_toml_profile_format() {
    let (shared, device) = convert("theme = 'nord'\nsidebarWidth = 240.0\n").unwrap();
    assert_eq!(shared["terminalTheme"], "nord");
    assert_eq!(device["sidebarWidth"], 240.0);
}
