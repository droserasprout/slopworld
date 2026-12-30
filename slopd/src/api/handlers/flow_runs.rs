//! Run routes' permissions and wire projection (SW-690 M2). The engine
//! (`flows::engine`) owns runs; `flows::access` resolves what a caller may read, the engine's
//! `Starter` what it may start and act on; this module scopes lists by them and
//! shapes `RunSummary`, `RunDetail` and call transcripts.
//!
//! Permissions: the user (root, as `host`) may do everything. An agent's `flows` permission
//! decides: `deny` nothing; `project` reads the runs of its project, and starts and acts on
//! them; `all` does so in every project.
use super::{App, err};
use crate::api::protobuf::ApiError;
use crate::config::ProjectScope;
use crate::flows::access::Caller;
use crate::flows::engine::actions::ActError;
use crate::flows::engine::daemon::DaemonEngine;
use crate::flows::engine::runs::JournalEntry;
use crate::flows::engine::starts::{StartError, Starter};
use crate::flows::engine::views::{RunDetailView, RunView, references};
use crate::flows::store::{JournalState, Outcome};
use crate::shared::wire;
use axum::http::StatusCode;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::sync::Arc;

impl Caller {
    /// The project filter for a run list asked for `asked`: as asked for the host and an agent
    /// whose `flows` reaches every project; another agent's is always its own project. `None`: nothing to list (another project, or no `flows`).
    pub(super) fn run_scope(&self, asked: Option<String>) -> Option<Option<String>> {
        match self {
            Caller::Host => Some(asked),
            Caller::Agent(agent) if agent.access == ProjectScope::All => Some(asked),
            Caller::Agent(agent) => {
                let own = agent
                    .project
                    .clone()
                    .filter(|own| self.may_read(own).is_ok())?;
                asked.is_none_or(|asked| asked == own).then_some(Some(own))
            }
        }
    }

    /// What decides what the caller reads, for a conditional read's revision: who it is, its
    /// project and its `flows` permission.
    pub(super) fn fingerprint(&self) -> Json {
        match self {
            Caller::Host => Json::from("host"),
            Caller::Agent(agent) => serde_json::json!({
                "identity": agent.identity,
                "project": agent.project,
                "access": format!("{:?}", agent.access),
            }),
        }
    }

    /// The caller as a start authorizes it, against the snapshot of the flow it admits (never
    /// against a flow read here first: the flow can change in between).
    pub(super) fn starter(&self) -> Starter {
        match self {
            Caller::Host => Starter::Host,
            Caller::Agent(agent) => Starter::Agent {
                project: agent.project.clone(),
                access: agent.access,
            },
        }
    }

    /// The calling agent's name, for `param.agent(default="attached")`.
    pub(super) fn agent_name(&self) -> Option<String> {
        match self {
            Caller::Host => None,
            Caller::Agent(agent) => Some(agent.name.clone()),
        }
    }
}

/// The running engine.
pub(super) fn engine(m: &App) -> Result<Arc<DaemonEngine>, ApiError> {
    m.services.flow_engine.get().cloned().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The flow engine is not running.",
        )
    })
}

/// A project's ID from an ID or a name (ID first); `None` when there is none.
pub(super) async fn project_id(m: &App, project: &str) -> Option<String> {
    let config = m.config_authority.read_config().await;
    (!project.is_empty())
        .then(|| {
            config
                .projects
                .iter()
                .find(|candidate| candidate.id == project)
                .or_else(|| config.project(project))
                .map(|found| found.id.clone())
        })
        .flatten()
}

/// Project names by ID, for display: flows and runs store only the ID.
#[derive(Default)]
pub(super) struct ProjectNames(BTreeMap<String, String>);

impl ProjectNames {
    pub(super) async fn read(m: &App) -> Self {
        let config = m.config_authority.read_config().await;
        Self(
            config
                .projects
                .iter()
                .map(|project| (project.id.clone(), project.name.clone()))
                .collect(),
        )
    }

    /// The project's name, or empty when it is gone.
    pub(super) fn of(&self, id: &str) -> String {
        self.0.get(id).cloned().unwrap_or_default()
    }

    /// What a conditional read's revision holds of the names.
    pub(super) fn fingerprint(&self) -> Json {
        serde_json::json!(self.0)
    }
}

pub(super) fn start_error(error: StartError) -> ApiError {
    let status = match &error {
        StartError::NotFound(_) => StatusCode::NOT_FOUND,
        StartError::Forbidden(_) => StatusCode::FORBIDDEN,
        StartError::Refused(_) | StartError::KeyHeld { .. } => StatusCode::CONFLICT,
        StartError::Limit(_) => StatusCode::TOO_MANY_REQUESTS,
        StartError::Invalid(_) => StatusCode::BAD_REQUEST,
        StartError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        StartError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(status, error)
}

pub(super) fn act_error(error: ActError) -> ApiError {
    let status = match &error {
        ActError::NotFound => StatusCode::NOT_FOUND,
        ActError::Conflict(_) => StatusCode::CONFLICT,
        ActError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        ActError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(status, error)
}

pub(super) fn internal(error: anyhow::Error) -> ApiError {
    err(StatusCode::INTERNAL_SERVER_ERROR, error)
}

/// `inputs_json`: empty is no inputs.
pub(super) fn inputs(text: &str) -> Result<Json, ApiError> {
    if text.trim().is_empty() {
        return Ok(Json::Null);
    }
    serde_json::from_str(text).map_err(|error| {
        err(
            StatusCode::BAD_REQUEST,
            format!("inputs_json is not JSON: {error}"),
        )
    })
}

// ── Projection ──

/// A reference (`{"$ref", "id", "label"}`) as a link.
fn link(reference: &Json) -> Option<wire::FlowLink> {
    let text = |field: &str| reference.get(field).and_then(Json::as_str);
    let id = text("id")?;
    Some(wire::FlowLink {
        kind: text("$ref")?.to_owned(),
        id: id.to_owned(),
        label: text("label").unwrap_or(id).to_owned(),
    })
}

pub(super) fn summary(names: &ProjectNames, view: &RunView) -> wire::RunSummary {
    let row = &view.row;
    let place = view.place.clone().unwrap_or_default();
    wire::RunSummary {
        id: row.id.clone(),
        project: row.project.clone(),
        project_name: names.of(&row.project),
        flow: row.flow.clone(),
        status: row.status.as_str().to_owned(),
        mode: row.mode.as_str().to_owned(),
        subject: row.subject.as_ref().and_then(link),
        key: row.key.clone(),
        waiting_on: view.waiting_on(),
        deadline_ms: view.wait.as_ref().and_then(|wait| wait.deadline_ms),
        started_ms: row.started_ms,
        updated_ms: row.updated_ms,
        finished_ms: row.finished_ms,
        error: row.error.clone().unwrap_or_default(),
        parent: row.parent.clone(),
        calls: u32::try_from(view.calls).unwrap_or(u32::MAX),
        decision: view.decision().map(str::to_owned),
        line: place.line,
        source_hash: row.entry.clone(),
        path_hash: row.loads.get(&place.path).cloned().unwrap_or_default(),
        path: place.path,
    }
}

/// One journaled call; `planned` marks a dry run's transcript.
pub(super) fn call_view(entry: &JournalEntry, planned: bool) -> wire::FlowCallView {
    let (outcome_json, error, links) = match &entry.outcome {
        Some(Outcome::Value(value)) => (
            value.to_string(),
            false,
            references(value).iter().filter_map(link).collect(),
        ),
        Some(Outcome::Error(message)) => (message.clone(), true, Vec::new()),
        None => (String::new(), false, Vec::new()),
    };
    let state = if planned {
        "planned"
    } else {
        match entry.state {
            JournalState::Started => "started",
            JournalState::Finished => "finished",
            JournalState::Skipped => "skipped",
        }
    };
    let place = entry.place.clone().unwrap_or_default();
    wire::FlowCallView {
        idx: u32::try_from(entry.idx).unwrap_or(u32::MAX),
        name: entry.call.name.clone(),
        args_json: entry.call.args.to_string(),
        state: state.to_owned(),
        outcome_json,
        error,
        line: place.line,
        path: place.path,
        started_ms: entry.started_ms,
        finished_ms: entry.finished_ms,
        links,
    }
}

pub(super) fn detail(names: &ProjectNames, detail: &RunDetailView) -> wire::RunDetail {
    wire::RunDetail {
        run: Some(summary(names, &detail.view)),
        calls: detail
            .journal
            .iter()
            .map(|entry| call_view(entry, false))
            .collect(),
        log: detail.log.iter().map(|line| line.line.clone()).collect(),
        inputs_json: detail.view.inputs().to_string(),
        source_hash: detail.view.row.entry.clone(),
        created: detail.created().iter().filter_map(link).collect(),
    }
}

#[cfg(test)]
#[path = "flow_runs_tests.rs"]
mod tests;
