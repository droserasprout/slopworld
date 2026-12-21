//! Flows, runs and Inbox HTTP routes (SW-690). Wire shapes are the contract in
//! `shared/slopworld.proto`; these handlers own authorization and projection only. Checking
//! (`check_flow`) runs the engine's check pipeline. Each stub below answers 501 until its
//! milestone replaces it: flows and runs (M2/M3). Decisions and the Inbox (M4) go through
//! `application::inbox`. Callers resolve their task identity first, so `caller: true` routes
//! keep the same admission once implemented.
use super::tasks::task_principal;
use super::{ApiResult, App, err};
use crate::api::protobuf::{ApiError, Proto};
use crate::application::inbox::{Inbox, Viewer};
use crate::config::FlowAccess;
use crate::config::ProjectCfg;
use crate::credentials::Cap;
use crate::flows::decisions::{AskRequest, Decision, DecisionError, Reference, Reply};
use crate::flows::engine::check;
use crate::flows::engine::evaluate::Sources;
use crate::flows::engine::isolate::check_isolated;
use crate::flows::engine::testing::TestResult;
use crate::flows::events::Actor;
use crate::flows::store::Outcome;
use crate::flows::store::{CommentRule, DecisionChoice};
use crate::shared::wire;
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;

fn pending<T>(what: &str) -> ApiResult<T> {
    Err(err(
        StatusCode::NOT_IMPLEMENTED,
        format!("{what} is not implemented yet"),
    ))
}

// ── Flows ──

pub(crate) async fn list_flows(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::FlowsReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Listing flows")
}

pub(crate) async fn save_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(_q): Proto<wire::FlowSave>,
) -> ApiResult<wire::FlowSource> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Saving flows")
}

pub(crate) async fn one_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::FlowSource> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Reading flows")
}

pub(crate) async fn delete_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::Ack> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Deleting flows")
}

pub(crate) async fn set_flow_settings(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowSettings>,
) -> ApiResult<wire::FlowSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Flow settings")
}

/// Checks unsaved flow text (the editor's diagnostics as you type, `slopctl flow check`), with
/// its tests when asked. It reads and writes no store. Flow text is evaluated only in
/// `slopd flows-eval` children under memory, CPU and time limits, a few at a time
/// (`flows::engine::isolate`): a check cannot grow or stall the daemon, and concurrent checks
/// cannot exhaust the host; past the slot wait a check reports that evaluation is busy. The
/// user's tokens may check; an agent needs a `flows` permission other than `deny`.
pub(crate) async fn check_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    Proto(q): Proto<wire::FlowCheckRequest>,
) -> ApiResult<wire::FlowCheckReply> {
    if let Some(agent) = cap.principal() {
        let access = m
            .sessions
            .session_cfg(agent)
            .await
            .map(|session| session.permissions.flows)
            .unwrap_or_default();
        if access == FlowAccess::Deny {
            return Err(err(
                StatusCode::FORBIDDEN,
                "Checking flows needs the flows permission.",
            ));
        }
    }
    if !valid_flow_name(&q.name) {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Flow names are file stems: lowercase letters, digits, `_` and `-`, starting with a letter or digit.",
        ));
    }
    Ok(Proto(check_reply(&q).await))
}

/// `[a-z0-9][a-z0-9_-]*`, the file stem of `<name>.star`.
fn valid_flow_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

async fn check_reply(q: &wire::FlowCheckRequest) -> wire::FlowCheckReply {
    let path = format!("{}.star", q.name);
    let others = Sources::new();
    let report = check_isolated(
        &check::CheckRequest {
            path: &path,
            text: &q.text,
            test_text: q.test_text.as_deref(),
            run_tests: q.run_tests,
            others: &others,
        },
        &check::NoWorkspaceChecks,
    )
    .await;
    wire::FlowCheckReply {
        diagnostics: report.diagnostics.iter().map(diagnostic).collect(),
        tests: report.tests.iter().map(test_result).collect(),
        summary: Some(summary(q, &report.summary)),
        // Generated from the AST in M6.
        diagram: Some(wire::FlowDiagram::default()),
    }
}

fn diagnostic(d: &check::Diagnostic) -> wire::FlowDiagnostic {
    wire::FlowDiagnostic {
        severity: d.severity.as_str().to_owned(),
        stage: d.stage.as_str().to_owned(),
        message: d.message.clone(),
        line: d.range.line,
        column: d.range.column,
        end_line: d.range.end_line,
        end_column: d.range.end_column,
        code: d.code.clone(),
        path: d.path.clone(),
    }
}

fn test_result(t: &TestResult) -> wire::FlowTestResult {
    wire::FlowTestResult {
        name: t.name.clone(),
        passed: t.passed,
        message: t.message.clone(),
        line: t.line.unwrap_or(0),
        calls: t
            .calls
            .iter()
            .enumerate()
            .map(|(idx, call)| {
                let (state, outcome_json, error) = match &call.outcome {
                    Some(Outcome::Value(value)) => ("finished", value.to_string(), false),
                    Some(Outcome::Error(message)) => ("finished", message.clone(), true),
                    // The call the flow stopped at when the script ran out or diverged.
                    None => ("planned", String::new(), false),
                };
                wire::FlowCallView {
                    idx: u32::try_from(idx).unwrap_or(u32::MAX),
                    name: call.call.name.clone(),
                    args_json: call.call.args.to_string(),
                    state: state.to_owned(),
                    outcome_json,
                    error,
                    ..Default::default()
                }
            })
            .collect(),
    }
}

/// The checked text's summary. Mode, owner and approval belong to a saved flow's settings:
/// a check leaves them empty.
fn summary(q: &wire::FlowCheckRequest, s: &check::Summary) -> wire::FlowSummary {
    wire::FlowSummary {
        project: q.project.clone(),
        name: q.name.clone(),
        description: s.description.clone(),
        triggers: s
            .triggers
            .iter()
            .map(|t| wire::FlowTrigger {
                r#type: t.kind.clone(),
                summary: t.summary.clone(),
            })
            .collect(),
        inputs: s
            .inputs
            .iter()
            .map(|(name, param)| wire::FlowInput {
                name: name.clone(),
                kind: serde_json::to_value(&param.kind)
                    .ok()
                    .and_then(|kind| kind.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                description: param.description.clone(),
                default_json: param.default.as_ref().map(ToString::to_string),
                choices: param.choices.clone(),
            })
            .collect(),
        key: s.key.clone(),
        valid: s.valid,
        hash: s.hash.clone(),
        title: s.title.clone(),
        ..Default::default()
    }
}

pub(crate) async fn test_flow(
    State(_m): State<App>,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::FlowCheckReply> {
    pending("Testing flows")
}

pub(crate) async fn dry_run_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowDryRun>,
) -> ApiResult<wire::FlowDryRunReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Dry runs")
}

pub(crate) async fn start_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowStart>,
) -> ApiResult<wire::RunSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Starting flows")
}

// ── Runs ──

pub(crate) async fn list_runs(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::RunsReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Listing runs")
}

pub(crate) async fn one_run(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> ApiResult<wire::RunDetail> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Reading runs")
}

pub(crate) async fn act_on_run(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
    Proto(_q): Proto<wire::RunAction>,
) -> ApiResult<wire::RunSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Run actions")
}

// ── Inbox ──

/// Who calls a decision route: the user (root as `host`), or an agent session with its
/// stable identity and the project it may ask in.
enum DecisionCaller {
    Host,
    Agent {
        identity: String,
        name: String,
        /// ID and name of the session's project.
        project: Option<(String, String)>,
        /// What the agent may read beyond its decisions: boards, for card references.
        permissions: crate::config::AgentPermissions,
    },
}

impl DecisionCaller {
    fn actor(&self) -> Actor {
        match self {
            DecisionCaller::Host => Actor::Host,
            DecisionCaller::Agent { identity, name, .. } => Actor::Agent {
                id: identity.clone(),
                name: name.clone(),
            },
        }
    }

    /// The user sees every decision; an agent only its own.
    fn sees(&self, decision: &Decision) -> bool {
        match self {
            DecisionCaller::Host => true,
            DecisionCaller::Agent { identity, .. } => decision.asked_by_agent(identity),
        }
    }
}

/// The caller `task_principal` resolved, with what decisions need to know about it. One
/// session snapshot gives its identity, project and permissions, so a rename or name
/// reuse between reads cannot mix two sessions. A session names its project by name,
/// never by ID.
async fn decision_caller(m: &App, name: String) -> Result<DecisionCaller, ApiError> {
    if name == crate::tasks::HOST {
        return Ok(DecisionCaller::Host);
    }
    let session = m
        .sessions
        .session_cfg(&name)
        .await
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "task session no longer exists"))?;
    if session.state_id.is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "task session has no stable identity",
        ));
    }
    let project = m
        .config_authority
        .read_config()
        .await
        .project(&session.project)
        .map(|project| (project.id.clone(), project.name.clone()));
    Ok(DecisionCaller::Agent {
        identity: session.state_id,
        name,
        project,
        permissions: session.permissions,
    })
}

/// A project by ID or name.
fn find_project(cfg: &crate::config::Config, project: &str) -> Option<ProjectCfg> {
    (!project.is_empty())
        .then(|| {
            cfg.projects
                .iter()
                .find(|p| p.id == project)
                .or_else(|| cfg.project(project))
                .cloned()
        })
        .flatten()
}

fn decision_error(error: DecisionError) -> ApiError {
    let status = match &error {
        DecisionError::Invalid(_) => StatusCode::BAD_REQUEST,
        DecisionError::NotFound => StatusCode::NOT_FOUND,
        DecisionError::Closed(_) => StatusCode::CONFLICT,
        DecisionError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(status, error)
}

fn comment_rule(text: &str) -> Result<CommentRule, ApiError> {
    let text = text.trim();
    CommentRule::parse(if text.is_empty() { "none" } else { text }).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            format!("Comment rule `{text}` is not none, optional or required."),
        )
    })
}

fn link_view(reference: Reference) -> wire::FlowLink {
    wire::FlowLink {
        kind: reference.kind.as_str().to_owned(),
        id: reference.id,
        label: reference.label,
    }
}

fn decision_view(decision: Decision) -> wire::Decision {
    wire::Decision {
        asker: decision.asker.label(),
        answer: decision.answer.map(|answer| wire::DecisionAnswer {
            choice: answer.choice,
            comment: answer.comment,
            by: answer.by.as_str().to_owned(),
            at_ms: answer.at_ms,
        }),
        about: decision.about.into_iter().map(link_view).collect(),
        choices: decision
            .choices
            .into_iter()
            .map(|choice| wire::DecisionChoice {
                key: choice.key,
                label: choice.label,
                comment: choice.comment.as_str().to_owned(),
            })
            .collect(),
        comment: decision.comment.as_str().to_owned(),
        state: decision.state.as_str().to_owned(),
        earlier: decision.earlier.into_iter().map(decision_view).collect(),
        id: decision.id,
        project: decision.project,
        run: decision.run,
        title: decision.title,
        body: decision.body,
        deadline_ms: decision.deadline_ms,
        default_choice: decision.default_choice,
        created_ms: decision.created_ms,
    }
}

/// Alerts as the `notification` push carries them.
fn alert_views(
    alerts: &[crate::application::notifications::NotificationView],
) -> Result<Vec<wire::Notification>, ApiError> {
    serde_json::to_value(alerts)
        .and_then(serde_json::from_value)
        .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct InboxQuery {
    /// A revision from an earlier read; an equal one answers `unchanged`.
    #[serde(default)]
    since: Option<String>,
}

pub(crate) async fn inbox(
    State(m): State<App>,
    Query(q): Query<InboxQuery>,
) -> ApiResult<wire::InboxReply> {
    let view = Inbox::new(&m)
        .read(q.since.as_deref())
        .await
        .map_err(decision_error)?;
    let Some(content) = view.content else {
        return Ok(Proto(wire::InboxReply {
            revision: view.revision,
            unchanged: true,
            ..Default::default()
        }));
    };
    Ok(Proto(wire::InboxReply {
        decisions: content.decisions.into_iter().map(decision_view).collect(),
        alerts: alert_views(&content.alerts)?,
        revision: view.revision,
        unchanged: false,
    }))
}

/// The user's decisions are all of them; an agent's are those it asked. Newest first.
pub(crate) async fn list_decisions(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::DecisionsReply> {
    let caller = decision_caller(&m, task_principal(&cap, &headers)?).await?;
    let store = &m.services.decisions;
    let decisions = match &caller {
        DecisionCaller::Host => store.recent().await,
        DecisionCaller::Agent { identity, .. } => store.asked_by_agent(identity).await,
    }
    .map_err(decision_error)?;
    Ok(Proto(wire::DecisionsReply {
        decisions: decisions.into_iter().map(decision_view).collect(),
    }))
}

/// Agents ask in their own project; the user in any.
pub(crate) async fn ask_decision(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::DecisionAsk>,
) -> ApiResult<wire::Decision> {
    let caller = decision_caller(&m, task_principal(&cap, &headers)?).await?;
    let requested = q.project.trim();
    let project = match &caller {
        DecisionCaller::Host => {
            find_project(&*m.config_authority.read_config().await, requested)
                .ok_or_else(|| {
                    err(
                        StatusCode::BAD_REQUEST,
                        format!("Unknown project `{requested}`."),
                    )
                })?
                .id
        }
        DecisionCaller::Agent { project, .. } => {
            let own = project.clone().ok_or_else(|| {
                err(
                    StatusCode::BAD_REQUEST,
                    "This session belongs to no project to ask in.",
                )
            })?;
            let (id, name) = own;
            if !requested.is_empty() && requested != id && requested != name {
                return Err(err(
                    StatusCode::FORBIDDEN,
                    "Agents ask only in their own project.",
                ));
            }
            id
        }
    };
    let now = crate::clock::unix_ms();
    let deadline_ms = match q.deadline.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => {
            let secs = crate::config::timer_trigger::duration(text)
                .map_err(|error| err(StatusCode::BAD_REQUEST, error))?;
            Some(now.saturating_add(secs.saturating_mul(1000)))
        }
    };
    let choices = q
        .choices
        .into_iter()
        .map(|choice| {
            Ok(DecisionChoice {
                comment: comment_rule(&choice.comment)?,
                key: choice.key,
                label: choice.label,
            })
        })
        .collect::<Result<Vec<_>, ApiError>>()?;
    let about = q
        .about
        .iter()
        .map(|text| Reference::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(decision_error)?;
    let request = AskRequest {
        project,
        asker: caller.actor(),
        run: None,
        idx: None,
        thread: None,
        title: q.title,
        body: q.body,
        about,
        choices,
        comment: comment_rule(&q.comment)?,
        deadline_ms,
        default_choice: q.default_choice,
    };
    let viewer = match &caller {
        DecisionCaller::Host => Viewer::Any,
        // Agents ask only in their own project, checked above.
        DecisionCaller::Agent {
            identity,
            permissions,
            project,
            ..
        } => Viewer::Agent {
            identity,
            permissions,
            project: project.as_ref().map_or("", |(id, _)| id.as_str()),
        },
    };
    let decision = Inbox::new(&m)
        .ask(request, viewer)
        .await
        .map_err(decision_error)?;
    Ok(Proto(decision_view(decision)))
}

/// A decision the caller can see; others answer 404, so agents never learn of them.
async fn visible_decision(
    m: &App,
    caller: &DecisionCaller,
    id: &str,
) -> Result<Decision, ApiError> {
    m.services
        .decisions
        .get(id)
        .await
        .map_err(decision_error)?
        .filter(|decision| caller.sees(decision))
        .ok_or_else(|| decision_error(DecisionError::NotFound))
}

pub(crate) async fn one_decision(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::Decision> {
    let caller = decision_caller(&m, task_principal(&cap, &headers)?).await?;
    let decision = visible_decision(&m, &caller, &id).await?;
    Ok(Proto(decision_view(decision)))
}

/// The asker takes its question back. A run's question goes when the run is cancelled.
pub(crate) async fn withdraw_decision(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::Ack> {
    let caller = decision_caller(&m, task_principal(&cap, &headers)?).await?;
    let decision = visible_decision(&m, &caller, &id).await?;
    if decision.run.is_some() {
        return Err(err(
            StatusCode::CONFLICT,
            "A run asked this; cancel the run to withdraw it.",
        ));
    }
    Inbox::new(&m)
        .withdraw(&decision.id, caller.actor())
        .await
        .map_err(decision_error)?;
    Ok(Proto(wire::Ack { ok: true }))
}

/// Root only (`root_routes`): only the user answers.
pub(crate) async fn answer_decision(
    State(m): State<App>,
    Path(id): Path<String>,
    Proto(q): Proto<wire::DecisionReply>,
) -> ApiResult<wire::Decision> {
    let reply = Reply {
        choice: q.choice,
        comment: q.comment,
    };
    let decision = Inbox::new(&m)
        .answer(&id, reply)
        .await
        .map_err(decision_error)?;
    Ok(Proto(decision_view(decision)))
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
