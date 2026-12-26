//! Configuration HTTP boundaries.
use crate::api::protobuf::{ApiError, Proto, domain, reply};
use crate::shared::wire;

use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;

use serde_json::json;

use super::super::types::*;
use super::{ApiResult, App, ack_result, err};
use crate::credentials::Cap;

pub(crate) async fn get_config(State(m): State<App>) -> ApiResult<wire::ConfigResult> {
    // Keep the raw text and parsed values from different snapshots when a user edits the file
    // outside the daemon.
    crate::application::Configuration::new(&m)
        .reload_if_changed()
        .await;
    let text = tokio::fs::read_to_string(m.workspace.settings_path())
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    // Replace the token with the redaction sentinel in raw text and parsed values.
    // Writing the sentinel preserves the token. Authentication still protects this endpoint.
    // Redaction prevents the raw editor and other configuration readers from displaying the secret.
    let cfg = m.config_authority.snapshot().await;
    let redacted_text = crate::config::redact_token_text(&text)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let factory = crate::config::Config::default();
    let mut values = cfg.redacted();
    // Host IDs belong to persistence, not the existing host-terminal wire view.
    // Clear only the response copy; storage and accepted configuration keep them.
    for host in &mut values.host_terminals {
        host.id.clear();
    }
    for session in &mut values.sessions {
        session.parent_id.clear();
    }
    // Flow settings change through the flow routes and the settings file; the wire config
    // has no fields for them.
    for project in &mut values.projects {
        project.flows.clear();
    }
    let values = config_wire_values(&values)?;
    reply(json!({
        "path": m.workspace.settings_path(),
        "text": redacted_text,
        "values": values,
        "metadata": {
            // Factory defaults are deliberately a response-only read model. They are not
            // accepted as a client patch and contain no secrets.
            "defaults": factory,
            "usage_catalog": crate::usage::catalog(),
            "temporary_root": crate::paths::TEMP_ROOT,
            "terminal": crate::runtime::terminal_capabilities(),
            "builtin_instructions": crate::application::briefing::builtin(),
        },
    }))
}

/// Host terminals send `autostart` explicitly: Protobuf reads storage's omitted `true` as false.
fn config_wire_values(values: &crate::config::Config) -> Result<serde_json::Value, ApiError> {
    let mut json =
        serde_json::to_value(values).map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if let Some(hosts) = json
        .get_mut("host_terminal")
        .and_then(serde_json::Value::as_array_mut)
    {
        for (host, cfg) in hosts.iter_mut().zip(&values.host_terminals) {
            if let Some(host) = host.as_object_mut() {
                host.insert("autostart".into(), cfg.autostart.into());
            }
        }
    }
    Ok(json)
}

pub(crate) async fn capabilities(State(m): State<App>) -> ApiResult<wire::Capabilities> {
    reply(json!(
        crate::runtime::capabilities(m.services.music.output_device().is_some()).await
    ))
}

pub(crate) async fn whereis() -> ApiResult<wire::WhereIsReply> {
    reply(json!({ "binaries": crate::runtime::whereis() }))
}

pub(crate) async fn put_config(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    Proto(req): Proto<wire::ReplaceConfigRequest>,
) -> ApiResult<wire::Ack> {
    let req: ConfigReq = domain(req)?;
    ack_result(editor(&m, &cap).replace_config(&req.text).await)
}

/// The root token is the user's: an agent that set it would hold it, and lock the user out.
fn editor(m: &App, cap: &Cap) -> crate::application::Configuration {
    let configuration = crate::application::Configuration::new(m);
    if cap.may_create() {
        configuration
    } else {
        configuration.keeping_root_token()
    }
}

/// Apply only the fields named by the client, leaving unmentioned fields untouched.
pub(crate) async fn put_config_patch(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    Proto(req): Proto<wire::ConfigPatch>,
) -> ApiResult<wire::Ack> {
    ack_result(editor(&m, &cap).patch_config(config_patch(req)?).await)
}

/// Assemble only selected editable leaves. Decode escaped map keys before looking up source values.
pub(crate) fn config_patch(patch: wire::ConfigPatch) -> Result<serde_json::Value, ApiError> {
    let values = serde_json::to_value(patch.values.unwrap_or_default())
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let mut result = serde_json::json!({});
    for path in patch.paths {
        let parts: Vec<_> = path
            .split('.')
            .map(|p| p.replace("~1", ".").replace("~0", "~"))
            .collect();
        let root = parts.first().map(String::as_str);
        if parts.len() < 2 || !matches!(root, Some("daemon" | "defaults")) {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "This config path is not valid for editing.",
            ));
        }
        let mut source = &values;
        for part in &parts {
            source = source.get(part).ok_or_else(|| {
                err(
                    StatusCode::BAD_REQUEST,
                    format!("unknown config path: {path}"),
                )
            })?;
        }
        if source.is_object() {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "Choose a config path that identifies one value.",
            ));
        }
        #[expect(
            clippy::expect_used,
            reason = "the path length was validated before splitting its final component"
        )]
        let (leaf, parents) = parts.split_last().expect("validated path length");
        let mut target = &mut result;
        for part in parents {
            target = target
                .as_object_mut()
                .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Config paths must not overlap."))?
                .entry(part.clone())
                .or_insert_with(|| serde_json::json!({}));
        }
        target
            .as_object_mut()
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Config paths must not overlap."))?
            .insert(leaf.clone(), source.clone());
    }
    Ok(result)
}
