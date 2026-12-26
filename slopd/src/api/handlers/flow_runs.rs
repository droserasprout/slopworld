//! Run routes' callers, permissions and wire projection (SW-690 M2). The engine
//! (`flows::engine`) owns runs; this module decides who may read, start and act on them and
//! shapes `RunSummary`, `RunDetail` and call transcripts.
//!
//! Permissions: the user (root, as `host`) may do everything. An agent's `flows` permission
//! decides: `deny` nothing; `project` reads the runs of its project, and starts and acts on
//! them; `all` does so in every project.
use super::{App, err};
use crate::api::protobuf::ApiError;
use crate::config::ProjectScope;
use crate::flows::engine::actions::ActError;
use crate::flows::engine::daemon::DaemonEngine;
use crate::flows::engine::runs::JournalEntry;
use crate::flows::engine::starts::{StartError, Starter};
use crate::flows::engine::views::{RunDetailView, RunView, references};
use crate::flows::store::{JournalState, Outcome};
use crate::shared::wire;
use axum::http::StatusCode;
use serde_json::Value as Json;
use std::sync::Arc;

/// Who calls a flow or run route.
pub(super) enum FlowCaller {
    Host,
    Agent {
        name: String,
        identity: String,
        /// ID of the session's project, when it has one.
        project: Option<String>,
        access: ProjectScope,
    },
}

impl FlowCaller {
    /// Whether the caller may read runs of `project`.
    pub(super) fn reads(&self, project: &str) -> bool {
        match self {
            FlowCaller::Host => true,
            FlowCaller::Agent {
                project: own,
                access,
                ..
            } => access.reaches(own.as_deref() == Some(project)),
        }
    }

    /// Whether the caller may act on runs of `project`; the refusal says why.
    pub(super) fn may_change(&self, project: &str) -> Result<(), ApiError> {
        let FlowCaller::Agent {
            project: own,
            access,
            ..
        } = self
        else {
            return Ok(());
        };
        let forbidden = |message: &str| Err(err(StatusCode::FORBIDDEN, message.to_owned()));
        if !access.allowed() {
            return forbidden("Running flows needs the flows permission.");
        }
        if !access.reaches(own.as_deref() == Some(project)) {
            return forbidden("This agent acts only on flows of its own project.");
        }
        Ok(())
    }

    /// The project filter for a run list asked for `asked`: as asked for the host and an agent
    /// whose `flows` reaches every project; another agent's is always its own project. `None`: nothing to list (another project, or no `flows`).
    pub(super) fn run_scope(&self, asked: Option<String>) -> Option<Option<String>> {
        match self {
            FlowCaller::Host
            | FlowCaller::Agent {
                access: ProjectScope::All,
                ..
            } => Some(asked),
            FlowCaller::Agent { project, .. } => {
                let own = project.clone().filter(|own| self.reads(own))?;
                asked.is_none_or(|asked| asked == own).then_some(Some(own))
            }
        }
    }

    /// What decides what the caller reads, for a conditional read's revision: who it is, its
    /// project and its `flows` permission.
    pub(super) fn fingerprint(&self) -> Json {
        match self {
            FlowCaller::Host => Json::from("host"),
            FlowCaller::Agent {
                identity,
                project,
                access,
                ..
            } => serde_json::json!({
                "identity": identity,
                "project": project,
                "access": format!("{access:?}"),
            }),
        }
    }

    /// The caller as a start authorizes it, against the snapshot of the flow it admits (never
    /// against a flow read here first: the flow can change in between).
    pub(super) fn starter(&self) -> Starter {
        match self {
            FlowCaller::Host => Starter::Host,
            FlowCaller::Agent {
                project, access, ..
            } => Starter::Agent {
                project: project.clone(),
                access: *access,
            },
        }
    }

    /// The calling agent's name, for `param.agent(default="attached")`.
    pub(super) fn agent_name(&self) -> Option<String> {
        match self {
            FlowCaller::Host => None,
            FlowCaller::Agent { name, .. } => Some(name.clone()),
        }
    }
}

/// The caller `task_principal` resolved (handlers resolve it themselves), with its project
/// and `flows` permission.
pub(super) async fn flow_caller(m: &App, name: &str) -> Result<FlowCaller, ApiError> {
    if name == crate::tasks::HOST {
        return Ok(FlowCaller::Host);
    }
    let session = m
        .sessions
        .session_cfg(name)
        .await
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "task session no longer exists"))?;
    let config = m.config_authority.snapshot().await;
    Ok(FlowCaller::Agent {
        name: name.to_owned(),
        access: config.acting_permissions(&session).flows,
        project: config
            .project(&session.project)
            .map(|project| project.id.clone()),
        identity: session.state_id,
    })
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

pub(super) fn summary(view: &RunView) -> wire::RunSummary {
    let row = &view.row;
    let place = view.place.clone().unwrap_or_default();
    wire::RunSummary {
        id: row.id.clone(),
        project: row.project.clone(),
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

pub(super) fn detail(detail: &RunDetailView) -> wire::RunDetail {
    wire::RunDetail {
        run: Some(summary(&detail.view)),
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
