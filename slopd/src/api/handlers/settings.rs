use crate::api::protobuf::{Proto, domain, reply};
use crate::shared::wire;
use axum::extract::State;
use axum::http::StatusCode;

use serde::Deserialize;
use serde_json::Value;

use super::{ApiResult, App, err};

#[derive(Deserialize)]
pub(crate) struct SettingsPreviewReq {
    #[serde(default)]
    existing: String,
    session: Option<Value>,
    project: Option<Value>,
    template: Option<Value>,
    #[serde(default)]
    recipe: bool,
}

/// Root-only, read-only resolution of an unsaved project, recipe or agent form.
pub(crate) async fn settings_preview(
    State(m): State<App>,
    Proto(req): Proto<wire::SettingsPreviewRequest>,
) -> ApiResult<wire::SettingsPreview> {
    let req: SettingsPreviewReq = domain(req)?;
    crate::application::Configuration::new(&m)
        .reload_if_changed()
        .await;
    let cfg = m.config_authority.snapshot().await;
    let requested_session = req
        .session
        .clone()
        .map(domain::<crate::config::SessionCfg>)
        .transpose()?;
    let requested_project = req
        .project
        .clone()
        .map(domain::<crate::config::ProjectCfg>)
        .transpose()?;
    let requested_template = req
        .template
        .clone()
        .map(domain::<crate::agent_templates::AgentTemplate>)
        .transpose()?;
    let previous = if req.existing.is_empty() {
        None
    } else {
        Some(
            cfg.session(&req.existing)
                .ok_or_else(|| err(StatusCode::NOT_FOUND, "Agent no longer exists"))?
                .clone(),
        )
    };
    let mut session = requested_session
        .clone()
        .or_else(|| previous.clone())
        .unwrap_or_default();
    if let Some(template) = requested_template {
        let mut base = template.instantiate(session.name.clone(), session.project.clone());
        if requested_session.is_some() {
            template.apply_overrides(&mut base, &session);
        }
        session = base;
    }
    let project = requested_project
        .unwrap_or_else(|| cfg.project(&session.project).cloned().unwrap_or_default());
    if !req.recipe && !session.project.is_empty() && project.name.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "Choose an available project"));
    }
    let project = m
        .sessions
        .resolve_worktree(&project, &session.worktree)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let result = cfg
        .settings_preview(&session, &project, req.recipe)
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    reply(result)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
