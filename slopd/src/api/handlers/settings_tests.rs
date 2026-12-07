use super::*;
use crate::config::{NetworkMode, ProjectCfg, SessionCfg};
use serde_json::json;

#[tokio::test]
async fn preview_uses_unsaved_overrides_without_persisting() {
    let original = SessionCfg {
        name: "agent".into(),
        project: "repo".into(),
        command: "codex".into(),
        ..Default::default()
    };
    let cfg = crate::config::Config {
        sessions: vec![original.clone()],
        projects: vec![ProjectCfg {
            name: "repo".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = crate::application::test_application(cfg);
    let request: wire::SettingsPreviewRequest = serde_json::from_value(json!({
            "existing":"agent", "session":{"name":"agent","project":"repo","command":"codex","network":"none","limits":{"memory_mb":2048}}
        })).unwrap();
    let Proto(result) = settings_preview(State(manager.clone()), Proto(request))
        .await
        .unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert!(result.to_string().contains("codex --no-daemon"));
    assert_eq!(preview_values(&result, "Network"), ["none — agent setting"]);
    assert!(
        preview_values(&result, "Resource limits").contains(&"Memory (MiB): 2048 — agent setting")
    );
    let saved = manager
        .sessions
        .config()
        .await
        .session("agent")
        .unwrap()
        .clone();
    assert_eq!(saved.network, NetworkMode::Private);
    assert_eq!(saved.network, original.network);
    assert_eq!(saved.limits, original.limits);
}

#[tokio::test]
async fn recipe_preview_uses_explicit_agent_defaults() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let request: wire::SettingsPreviewRequest = serde_json::from_value(json!({
        "recipe":true,"template":{"name":"recipe","defaults":{}}
    }))
    .unwrap();
    let Proto(result) = settings_preview(State(manager.clone()), Proto(request))
        .await
        .unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert_eq!(
        preview_values(&result, "Network"),
        ["private — agent setting"]
    );
    assert!(manager.sessions.config().await.sessions.is_empty());
    assert!(manager.services.templates.list().await.is_empty());
}

fn preview_values<'a>(result: &'a serde_json::Value, label: &str) -> Vec<&'a str> {
    result["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["label"] == label)
        .unwrap()["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect()
}
