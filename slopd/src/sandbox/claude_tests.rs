use super::*;
use std::path::PathBuf;

fn preset(rw: &[&str]) -> SandboxPreset {
    SandboxPreset {
        name: "claude".into(),
        rw: rw.iter().map(|path| (*path).into()).collect(),
        ..Default::default()
    }
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("slopd-claude-state-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_missing_shared_state_file_is_created_so_first_run_setup_persists() {
    let home = scratch();
    let state = home.join(".claude.json");
    let shared = preset(&[state.to_str().unwrap()]);
    prepare_state_file(&[&shared], &home, &crate::desktop::Environment::inherited()).unwrap();
    assert_eq!(std::fs::read_to_string(&state).unwrap(), "{}\n");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn an_existing_state_file_is_never_rewritten() {
    let home = scratch();
    let state = home.join(".claude.json");
    std::fs::write(&state, r#"{"theme":"dark"}"#).unwrap();
    let shared = preset(&[state.to_str().unwrap()]);
    prepare_state_file(&[&shared], &home, &crate::desktop::Environment::inherited()).unwrap();
    prepare_state_file(&[&shared], &home, &crate::desktop::Environment::inherited()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&state).unwrap(),
        r#"{"theme":"dark"}"#
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn nothing_is_created_unless_a_preset_shares_the_file() {
    let home = scratch();
    let other = preset(&[home.join(".other.json").to_str().unwrap()]);
    prepare_state_file(&[&other], &home, &crate::desktop::Environment::inherited()).unwrap();
    assert!(!home.join(".claude.json").exists());
    assert!(!home.join(".other.json").exists());
    std::fs::remove_dir_all(home).unwrap();
}
