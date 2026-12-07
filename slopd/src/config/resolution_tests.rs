use super::*;
use crate::agent_templates::AgentTemplate;
use crate::config::{Limits, Mount, MountMode, NetworkMode};

#[test]
fn retired_presets_resolve_to_nothing() {
    let session = SessionCfg {
        sandbox: vec!["rust-cache".into(), "slopworld-dev".into(), "codex".into()],
        ..Default::default()
    };
    let names = crate::test_support::without_default_hides(
        Config::default().sandbox_of(&session, &ProjectCfg::default()),
    );
    assert!(
        !names
            .iter()
            .any(|name| name == "rust-cache" || name == "slopworld-dev")
    );
    assert!(names.iter().any(|name| name == "codex"));
}

#[test]
fn sparse_recipe_uses_documented_agent_defaults() {
    let sparse: AgentTemplate = toml::from_str("name = 'sparse'\n[defaults]\n").unwrap();
    crate::agent_templates::validate_definition(&sparse).unwrap();
    let cfg = Config::default();
    let project = ProjectCfg::default();
    let session = sparse.instantiate("agent".into(), "repo".into());
    assert_eq!(cfg.network_of(&session, &project), NetworkMode::Private);
    assert_eq!(cfg.limits_of(&session, &project), Limits::default());
}

#[test]
fn capture_copies_agent_settings_but_not_project_settings() {
    let source = SessionCfg {
        name: "source".into(),
        network: NetworkMode::Host,
        limits: Limits {
            memory_mb: Some(512),
            ..Default::default()
        },
        ..Default::default()
    };
    let sparse = AgentTemplate::capture("sparse".into(), "".into(), &source).unwrap();
    assert_eq!(sparse.defaults.network, Some(NetworkMode::Host));
    assert_eq!(
        sparse.defaults.dns,
        Some(crate::config::DnsConfig::Resolved)
    );
    assert!(sparse.defaults.command.is_none());
    assert!(sparse.defaults.sandbox.is_empty());
    assert_eq!(sparse.defaults.limits.memory_mb, Some(512));
    assert!(source.sandbox.is_empty());
}

#[test]
fn preview_names_command_wiring_and_live_presets() {
    let edit = SessionCfg {
        command: "codex".into(),
        cmd: Some("custom-command-line".into()),
        ..Default::default()
    };
    let project = ProjectCfg {
        name: "repo".into(),
        mounts: vec![Mount {
            from: "/tmp".into(),
            to: "/mnt/other".into(),
            mode: MountMode::Ro,
        }],
        ..Default::default()
    };
    let result = Config::default()
        .settings_preview(&edit, &project, false)
        .unwrap()
        .to_string();
    assert!(result.contains("Project mounts"));
    assert!(result.contains("Project: repo"));
    assert!(result.contains("codex — command"));
    assert!(result.contains("custom-command-line"));
}

#[test]
fn command_preview_uses_normalized_execution_precedence() {
    let cfg = Config::default();
    let project = ProjectCfg::default();
    let mut session = SessionCfg {
        command: "  ".into(),
        cmd: Some("  ".into()),
        ..Default::default()
    };
    let preview = |s: &SessionCfg, recipe| {
        cfg.settings_preview(s, &project, recipe).unwrap()["fields"][0].to_string()
    };
    assert!(preview(&session, false).contains("daemon default"));
    assert!(preview(&session, true).contains("Use destination daemon"));
    session.args = Some("--model preview".into());
    assert!(preview(&session, true).contains("append arguments: --model preview"));
    session.args = None;
    session.cmd = Some("  explicit-line  ".into());
    assert_eq!(cfg.command_of(&session), "explicit-line");
    assert!(preview(&session, true).contains("explicit-line — agent command line"));
    session.cmd = None;
    session.command = " bash ".into();
    assert!(preview(&session, true).contains("selected command preset"));
}

#[test]
fn arguments_extend_preset_default_and_explicit_commands() {
    let cfg = Config::default();
    let mut session = SessionCfg {
        command: "bash".into(),
        args: Some(" --model 'two words' --label \"\" ".into()),
        ..Default::default()
    };
    assert_eq!(
        crate::sandbox::shell_split(&cfg.command_of(&session)).unwrap(),
        ["bash", "--model", "two words", "--label", ""]
    );
    session.cmd = Some("custom --flag".into());
    assert!(
        cfg.command_of(&session)
            .starts_with("custom --flag --model")
    );
    session.args = Some("  ".into());
    assert_eq!(cfg.command_of(&session), "custom --flag");
    session.cmd = None;
    session.command.clear();
    session.args = None;
    let default = cfg.command_of(&session);
    session.args = Some("--extra".into());
    assert_eq!(cfg.command_of(&session), format!("{default} --extra"));
    session.command = "missing-arguments-test-preset".into();
    assert!(cfg.command_of(&session).is_empty());
}
