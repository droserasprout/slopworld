//! Flows, runs and Inbox HTTP routes (SW-690). Wire shapes are the contract in
//! `shared/slopworld.proto`; these handlers own caller resolution and projection only. Flows
//! go through the flow store (`application::flows`), which owns their policy; checking
//! (`check_flow`) runs the engine's check pipeline; starts, dry runs and runs go through the
//! engine (`flows::engine`, permissions and projection in `flow_runs`). Decisions and the Inbox
//! (M4) go through `application::inbox`. Callers resolve their task identity first, so
//! `caller: true` routes keep the same admission.
use super::flow_runs::{self, ProjectNames};
use super::tasks::task_principal;
use super::{ApiResult, App, err};
use crate::api::events;
use crate::api::protobuf::{ApiError, Proto, Readmitted};
use crate::application::flows::{FlowError, FlowView, Flows, SaveRequest, StillAdmitted};
use crate::application::inbox::{Inbox, Viewer};
use crate::config::{ProjectCfg, valid_flow_name};
use crate::credentials::Cap;
use crate::digest::sha256_hex;
use crate::flows::access::{Caller, Refusal, SettingsChange};
use crate::flows::decisions::{AskRequest, Decision, DecisionError, Reference, Reply};
use crate::flows::engine::actions::RunAction;
use crate::flows::engine::check;
use crate::flows::engine::dry::DryRunRequest;
use crate::flows::engine::runs::RunFilter;
use crate::flows::engine::starts::StartRequest;
use crate::flows::engine::testing::TestResult;
use crate::flows::engine::views::LIST_LIMIT;
use crate::flows::events::{Actor, Outbox};
use crate::flows::store::FlowMode;
use crate::flows::store::{CommentRule, DecisionChoice, DecisionItem, DecisionItemAnswer};
use crate::flows::store::{Outcome, RunTrigger};
use crate::shared::wire;
use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use prost::Message;
use serde::Deserialize;

// ── Flows ──
//
// The flow store (`application::flows`) owns policy and commits; these handlers resolve the
// caller, decode the request and project the result.

fn flow_error(error: FlowError) -> ApiError {
    let status = match &error {
        FlowError::NotFound(_) => StatusCode::NOT_FOUND,
        FlowError::Refused(Refusal::Forbidden(_)) => StatusCode::FORBIDDEN,
        FlowError::Refused(Refusal::Conflict(_)) => StatusCode::CONFLICT,
        FlowError::Refused(Refusal::Invalid(_)) => StatusCode::BAD_REQUEST,
        FlowError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        FlowError::Revoked => StatusCode::UNAUTHORIZED,
        FlowError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(status, error)
}

/// The caller behind a resolved task principal.
async fn flow_caller(m: &App, principal: &str) -> Result<Caller, ApiError> {
    Flows::new(m).caller(principal).await.map_err(flow_error)
}

/// For routes the protocol does not mark `caller` (check, test): a root request without the
/// session header is the user's.
async fn flow_caller_or_user(m: &App, cap: &Cap, headers: &HeaderMap) -> Result<Caller, ApiError> {
    if cap.principal().is_none() && !headers.contains_key(crate::shared::protocol::SESSION_HEADER) {
        return Ok(Caller::Host);
    }
    flow_caller(m, &task_principal(cap, headers)?).await
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct FlowsQuery {
    /// A revision from an earlier read; an equal one answers `unchanged`.
    #[serde(default)]
    since: Option<String>,
    /// A project ID or name.
    #[serde(default)]
    project: Option<String>,
}

/// The flows the caller may see, by project then name, and the built-in templates
/// (`flows::templates`). The revision is the content's hash, so it moves with anything a
/// summary shows (settings, checks, live runs).
pub(crate) async fn list_flows(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<FlowsQuery>,
) -> ApiResult<wire::FlowsReply> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let views = Flows::new(&m)
        .list(&caller, q.project.as_deref())
        .await
        .map_err(flow_error)?;
    let names = ProjectNames::read(&m).await;
    let mut reply = wire::FlowsReply {
        flows: views
            .iter()
            .map(|view| flow_summary(&names, view))
            .collect(),
        templates: crate::flows::templates::wire_templates(),
        ..Default::default()
    };
    reply.revision = sha256_hex(reply.encode_to_vec());
    if q.since.as_deref() == Some(reply.revision.as_str()) {
        return Ok(Proto(wire::FlowsReply {
            revision: reply.revision,
            unchanged: true,
            ..Default::default()
        }));
    }
    Ok(Proto(reply))
}

/// The router admits a save or settings change staged (`staged_request`), holding no session
/// boundary while it prepares: the store asks this again under the boundary at its commit.
fn still_admitted(
    m: &App,
    cap: &Cap,
    generation: Option<Extension<crate::api::RootGeneration>>,
) -> StillAdmitted {
    let (m, cap, generation) = (m.clone(), cap.clone(), generation.map(|g| g.0.0));
    std::sync::Arc::new(move || m.config_authority.still_admits(&cap, generation))
}

pub(crate) async fn save_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Proto(q): Proto<wire::FlowSave>,
) -> ApiResult<wire::FlowSource> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let still = still_admitted(&m, &cap, generation);
    let view = Flows::new(&m)
        .save_admitted(
            &caller,
            SaveRequest {
                project: q.project,
                name: q.name,
                text: q.text,
                test_text: q.test_text,
                base_hash: q.base_hash.filter(|hash| !hash.is_empty()),
                // Empty names "no tests", a revision of its own.
                base_tests_hash: q.base_tests_hash,
            },
            still,
        )
        .await
        .map_err(flow_error)?;
    Ok(Proto(flow_source(&ProjectNames::read(&m).await, view)))
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct FlowQuery {
    /// A version a run pinned (`RunDetail.source_hash`), read-only.
    #[serde(default)]
    hash: Option<String>,
    /// A run: the entry and the loaded files it pinned, read-only. Wins over `hash`.
    #[serde(default)]
    run: Option<String>,
}

pub(crate) async fn one_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
    Query(q): Query<FlowQuery>,
) -> ApiResult<wire::FlowSource> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let flows = Flows::new(&m);
    let view = match q.run.as_deref().filter(|run| !run.is_empty()) {
        Some(run) => flows.read_run(&caller, &project, &name, run).await,
        None => {
            flows
                .read(&caller, &project, &name, q.hash.as_deref())
                .await
        }
    }
    .map_err(flow_error)?;
    Ok(Proto(flow_source(&ProjectNames::read(&m).await, view)))
}

pub(crate) async fn delete_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
) -> ApiResult<wire::Ack> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    Flows::new(&m)
        .delete(&caller, &project, &name)
        .await
        .map_err(flow_error)?;
    Ok(Proto(wire::Ack { ok: true }))
}

pub(crate) async fn set_flow_settings(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
    Proto(q): Proto<wire::FlowSettings>,
) -> ApiResult<wire::FlowSummary> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let mode = match q.mode.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => Some(FlowMode::parse(text).ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                format!("Flow mode `{text}` is not off, dry_run or on."),
            )
        })?),
    };
    let change = SettingsChange {
        mode,
        approved: q.approved,
        approved_hash: q.approved_hash,
    };
    let still = still_admitted(&m, &cap, generation);
    let view = Flows::new(&m)
        .set_settings_admitted(&caller, &project, &name, change, still)
        .await
        .map_err(flow_error)?;
    Ok(Proto(flow_summary(&ProjectNames::read(&m).await, &view)))
}

/// Checks unsaved flow text (the editor's diagnostics as you type, `slopctl flow check`), with
/// its tests when asked. It writes no store. Flow text is evaluated only in
/// `slopd flows-eval` children under memory, CPU and time limits, a few at a time
/// (`flows::engine::isolate`): a check cannot grow or stall the daemon, and concurrent checks
/// cannot exhaust the host; past the slot wait a check reports that evaluation is busy. The
/// user's tokens may check; an agent needs a `flows` permission other than `deny`. In a
/// project the caller may read, `load()` resolves among the project's saved flows and the
/// live workspace checks run.
pub(crate) async fn check_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::FlowCheckRequest>,
) -> ApiResult<wire::FlowCheckReply> {
    if let Some(agent) = cap.principal() {
        let access = m
            .sessions
            .acting_permissions(agent)
            .await
            .map(|permissions| permissions.flows)
            .unwrap_or_default();
        if !access.allowed() {
            return Err(err(
                StatusCode::FORBIDDEN,
                "Checking flows needs the flows permission.",
            ));
        }
    }
    if !valid_flow_name(&q.name) {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Flow names are file stems: lowercase letters, digits, `_` and `-`, starting with a letter or digit and not ending in `_test`.",
        ));
    }
    // A caller that does not resolve (a session gone meanwhile) checks purely: no project
    // files, no live checks.
    let caller = flow_caller_or_user(&m, &cap, &headers).await.ok();
    let report = Flows::new(&m)
        .check_text(
            caller.as_ref(),
            &q.project,
            &q.name,
            &q.text,
            q.test_text.as_deref(),
            q.run_tests,
        )
        .await
        .map_err(flow_error)?;
    Ok(Proto(check_reply(&q.project, &q.name, &report)))
}

/// The check as the wire shows it. The diagram is the check's own, drawn in its child: the
/// daemon never parses flow text.
fn check_reply(project: &str, name: &str, report: &check::CheckReport) -> wire::FlowCheckReply {
    wire::FlowCheckReply {
        diagnostics: report.diagnostics.iter().map(diagnostic).collect(),
        tests: report.tests.iter().map(test_result).collect(),
        summary: Some(summary(project, name, &report.summary)),
        diagram: Some(report.diagram.clone()),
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

/// The checked text's summary. Mode and approval belong to a saved flow's settings
/// ([`flow_summary`]); a check leaves them empty.
fn summary(project: &str, name: &str, s: &check::Summary) -> wire::FlowSummary {
    wire::FlowSummary {
        project: project.to_owned(),
        name: name.to_owned(),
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

/// A saved flow's summary: the checked source with its settings and live runs.
fn flow_summary(names: &ProjectNames, view: &FlowView) -> wire::FlowSummary {
    wire::FlowSummary {
        project_name: names.of(&view.project),
        mode: view.settings.mode.as_str().to_owned(),
        approval: view.settings.approval.as_str().to_owned(),
        live_runs: view.live.live,
        needs_you: view.live.needs_you,
        review_hash: view.review_hash.clone(),
        tests_hash: view.tests_hash.clone(),
        ..summary(&view.project, &view.name, &view.report.summary)
    }
}

fn flow_source(names: &ProjectNames, view: FlowView) -> wire::FlowSource {
    wire::FlowSource {
        summary: Some(flow_summary(names, &view)),
        diagnostics: view.report.diagnostics.iter().map(diagnostic).collect(),
        diagram: Some(view.report.diagram.clone()),
        loaded: view
            .loaded
            .into_iter()
            .map(|(path, text)| wire::FlowFile {
                hash: sha256_hex(&text),
                path,
                text,
            })
            .collect(),
        text: view.text,
        test_text: view.test_text,
    }
}

/// Runs the saved tests again in a child and answers the whole check.
pub(crate) async fn test_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
) -> ApiResult<wire::FlowCheckReply> {
    let caller = flow_caller_or_user(&m, &cap, &headers).await?;
    let view = Flows::new(&m)
        .test(&caller, &project, &name)
        .await
        .map_err(flow_error)?;
    Ok(Proto(wire::FlowCheckReply {
        summary: Some(flow_summary(&ProjectNames::read(&m).await, &view)),
        ..check_reply(&view.project, &view.name, &view.report)
    }))
}

/// One dry run of the saved flow against a recorded event (`outbox` and `seq`) or none:
/// the calls it would make, storing nothing. Same permission as starting it.
pub(crate) async fn dry_run_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
    Proto(q): Proto<wire::FlowDryRun>,
) -> ApiResult<wire::FlowDryRunReply> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let engine = flow_runs::engine(&m)?;
    let project_id = known_project(&m, &project, &name).await?;
    let event = match q.outbox.trim() {
        "" => None,
        outbox => {
            let outbox = match outbox {
                "board" => Outbox::Board,
                "workspace" => Outbox::Workspace,
                other => {
                    return Err(err(
                        StatusCode::BAD_REQUEST,
                        format!("Outbox `{other}` is not board or workspace."),
                    ));
                }
            };
            let seq = i64::try_from(q.seq).map_err(|error| {
                err(
                    StatusCode::BAD_REQUEST,
                    format!("The event sequence: {error}."),
                )
            })?;
            Some((outbox, seq))
        }
    };
    let report = engine
        .dry_run(DryRunRequest {
            project: project_id,
            flow: name,
            event,
            inputs: flow_runs::inputs(&q.inputs_json)?,
            caller_agent: caller.agent_name(),
            starter: caller.starter(),
        })
        .await
        .map_err(flow_runs::start_error)?;
    Ok(Proto(wire::FlowDryRunReply {
        calls: report
            .calls
            .iter()
            .map(|entry| flow_runs::call_view(entry, true))
            .collect(),
        outcome: report.outcome.to_owned(),
        error: report.error,
        log: report.log,
    }))
}

/// The ID of `project` (an ID or a name); 404 naming the flow when there is none. Whether the
/// flow exists, and whether the caller may act on it, the engine decides on its own snapshot.
async fn known_project(m: &App, project: &str, name: &str) -> Result<String, ApiError> {
    flow_runs::project_id(m, project).await.ok_or_else(|| {
        err(
            StatusCode::NOT_FOUND,
            format!("No flow `{name}` in project `{project}`."),
        )
    })
}

/// Starts a run with typed inputs, as the caller. Refused while the flow is Off or awaits
/// approval; a flow in Dry run (or `dry_run`) starts a dry run. A live run holding the key
/// answers 409. The engine authorizes the caller against the snapshot it starts.
pub(crate) async fn start_flow(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((project, name)): Path<(String, String)>,
    Proto(q): Proto<wire::FlowStart>,
) -> ApiResult<wire::RunSummary> {
    let caller_name = task_principal(&cap, &headers)?;
    let caller = flow_caller(&m, &caller_name).await?;
    let engine = flow_runs::engine(&m)?;
    let project_id = known_project(&m, &project, &name).await?;
    let by = crate::application::flow_events::admitted(&m.sessions, &cap, &caller_name).await;
    let row = engine
        .start(StartRequest {
            project: project_id,
            flow: name,
            inputs: flow_runs::inputs(&q.inputs_json)?,
            trigger: RunTrigger::Start { by },
            dry_run: q.dry_run,
            parent: None,
            event: None,
            schedule: None,
            caller_agent: caller.agent_name(),
            starter: caller.starter(),
        })
        .await
        .map_err(flow_runs::start_error)?;
    let view = engine
        .run_view(&row.id)
        .await
        .map_err(flow_runs::internal)?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "The run is gone."))?;
    Ok(Proto(flow_runs::summary(
        &ProjectNames::read(&m).await,
        &view,
    )))
}

// ── Runs ──

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RunsQuery {
    /// A revision from an earlier read; an equal one answers `unchanged`.
    #[serde(default)]
    since: Option<String>,
    /// A project ID or name.
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    flow: Option<String>,
    #[serde(default)]
    live: Option<bool>,
}

/// Runs newest first, filtered by project, flow and liveness. Agents see the runs of their
/// own project, or of every project, as their `flows` permission says. Unknown filter values match
/// nothing.
pub(crate) async fn list_runs(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<RunsQuery>,
) -> ApiResult<wire::RunsReply> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let engine = flow_runs::engine(&m)?;
    // Read before the query: a run that changes meanwhile moves it again.
    let engine_revision = engine.revision();
    // None: nothing to list (an unknown project, one the caller may not read, no `flows`).
    let scope = match q.project.as_deref().filter(|project| !project.is_empty()) {
        Some(project) => match flow_runs::project_id(&m, project).await {
            Some(id) => caller.run_scope(Some(id)),
            None => None,
        },
        // Scoped before the query's limit, so other projects' newer runs cannot crowd an
        // agent's own out.
        None => caller.run_scope(None),
    };
    let flow = q.flow.filter(|flow| !flow.is_empty());
    let live = q.live.unwrap_or(false);
    let names = ProjectNames::read(&m).await;
    // The revision names the authorized query as well as the runs: a caller whose access
    // or project changes, or a filter that resolves differently, reads afresh.
    // The scope named explicitly: every project, one project, or nothing to list, which
    // JSON would otherwise both write as null.
    let scope_key = match &scope {
        None => serde_json::json!({"none": true}),
        Some(None) => serde_json::json!({"all": true}),
        Some(Some(project)) => serde_json::json!({"project": project}),
    };
    let revision = sha256_hex(
        serde_json::json!({
            "runs": engine_revision,
            "caller": caller.fingerprint(),
            "scope": scope_key,
            "flow": flow,
            "live": live,
            "names": names.fingerprint(),
        })
        .to_string(),
    );
    if q.since.as_deref() == Some(revision.as_str()) {
        return Ok(Proto(wire::RunsReply {
            revision,
            unchanged: true,
            ..Default::default()
        }));
    }
    let Some(project) = scope else {
        return Ok(Proto(wire::RunsReply {
            revision,
            ..Default::default()
        }));
    };
    let filter = RunFilter {
        project,
        flow,
        live,
        limit: LIST_LIMIT,
    };
    let runs = engine.runs(filter).await.map_err(flow_runs::internal)?;
    Ok(Proto(wire::RunsReply {
        runs: runs
            .iter()
            .filter(|view| caller.may_read(&view.row.project).is_ok())
            .map(|view| flow_runs::summary(&names, view))
            .collect(),
        revision,
        unchanged: false,
    }))
}

/// A run's timeline, log, inputs and what it created; 404 when the caller may not read it.
pub(crate) async fn one_run(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::RunDetail> {
    let caller = flow_caller(&m, &task_principal(&cap, &headers)?).await?;
    let engine = flow_runs::engine(&m)?;
    let detail = engine
        .run_detail(&id)
        .await
        .map_err(flow_runs::internal)?
        .filter(|detail| caller.may_read(&detail.view.row.project).is_ok())
        .ok_or_else(|| err(StatusCode::NOT_FOUND, format!("No run `{id}`.")))?;
    Ok(Proto(flow_runs::detail(
        &ProjectNames::read(&m).await,
        &detail,
    )))
}

/// `cancel`, `retry` or `skip` an uncertain call, `reassign` fix tasks to `agent`.
pub(crate) async fn act_on_run(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Proto(q): Proto<wire::RunAction>,
) -> ApiResult<wire::RunSummary> {
    let caller_name = task_principal(&cap, &headers)?;
    let caller = flow_caller(&m, &caller_name).await?;
    let engine = flow_runs::engine(&m)?;
    let row = engine
        .run_row(&id)
        .await
        .map_err(flow_runs::internal)?
        .filter(|row| caller.may_read(&row.project).is_ok())
        .ok_or_else(|| err(StatusCode::NOT_FOUND, format!("No run `{id}`.")))?;
    caller
        .starter()
        .may_run(&row.project)
        .map_err(flow_runs::start_error)?;
    let action = match q.action.trim() {
        "cancel" => RunAction::Cancel,
        "retry" => RunAction::Retry,
        "skip" => RunAction::Skip,
        "reassign" => {
            let agent = q
                .agent
                .as_deref()
                .map(str::trim)
                .filter(|agent| !agent.is_empty())
                .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Reassign needs an agent."))?;
            let agent = engine
                .resolve_agent(&row, agent)
                .await
                .map_err(flow_runs::start_error)?;
            RunAction::Reassign(agent)
        }
        other => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                format!("Run action `{other}` is not cancel, retry, skip or reassign."),
            ));
        }
    };
    let by = crate::application::flow_events::admitted(&m.sessions, &cap, &caller_name).await;
    engine
        .act(&id, action, &by)
        .await
        .map_err(flow_runs::act_error)?;
    let view = engine
        .run_view(&id)
        .await
        .map_err(flow_runs::internal)?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, format!("No run `{id}`.")))?;
    Ok(Proto(flow_runs::summary(
        &ProjectNames::read(&m).await,
        &view,
    )))
}

/// Removes ended runs for good, with their timelines, logs and inputs. Administrative
/// (`root_io_routes`): the `flows` permission does not let an agent erase the record of what
/// its flows did. Runs that must
/// stay are named with the reason; unknown IDs are ignored, so a repeated request succeeds.
pub(crate) async fn remove_runs(
    State(m): State<App>,
    Readmitted(q): Readmitted<wire::RunsRemove>,
) -> ApiResult<wire::RunsRemoved> {
    if q.ids.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "Name the runs to remove."));
    }
    if q.ids.len() > LIST_LIMIT {
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!("At most {LIST_LIMIT} runs are removed at once."),
        ));
    }
    let engine = flow_runs::engine(&m)?;
    // Owned: a dropped request must not commit the removal without its revision and push.
    let removal = tokio::spawn(async move { engine.remove_runs(q.ids).await })
        .await
        .map_err(|error| flow_runs::internal(error.into()))?
        .map_err(flow_runs::internal)?;
    Ok(Proto(wire::RunsRemoved {
        removed: removal.removed,
        kept: removal
            .kept
            .into_iter()
            .map(|(id, kept)| wire::RunKept {
                id,
                reason: kept.to_string(),
            })
            .collect(),
    }))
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
    let config = m.config_authority.snapshot().await;
    Ok(DecisionCaller::Agent {
        permissions: config.acting_permissions(&session),
        project: config
            .project(&session.project)
            .map(|project| (project.id.clone(), project.name.clone())),
        identity: session.state_id,
        name,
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

fn asked_items(items: Vec<wire::DecisionItem>) -> Result<Vec<DecisionItem>, ApiError> {
    items
        .into_iter()
        .map(|item| {
            Ok(DecisionItem {
                input: input_rule(&item.input)?,
                key: item.key,
                label: item.label,
                description: item.description,
                checked: item.checked,
            })
        })
        .collect()
}

/// An item's input rule; empty is `optional`, as `item()` defaults it.
fn input_rule(text: &str) -> Result<CommentRule, ApiError> {
    let text = text.trim();
    CommentRule::parse(if text.is_empty() { "optional" } else { text }).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            format!("Item input `{text}` is not none, optional or required."),
        )
    })
}

fn item_answer_view(item: DecisionItemAnswer) -> wire::DecisionItemAnswer {
    wire::DecisionItemAnswer {
        key: item.key,
        checked: item.checked,
        text: item.text,
    }
}

/// [`decision_view`] with the asker's current name.
async fn named_decision_view(m: &App, mut decision: Decision) -> wire::Decision {
    Inbox::new(m)
        .name_askers(std::slice::from_mut(&mut decision))
        .await;
    decision_view(decision)
}

/// The caller has named the askers ([`Inbox::name_askers`]).
fn decision_view(decision: Decision) -> wire::Decision {
    wire::Decision {
        asker: decision.asker.label(),
        answer: decision.answer.map(|answer| wire::DecisionAnswer {
            choice: answer.choice,
            comment: answer.comment,
            by: answer.by.as_str().to_owned(),
            at_ms: answer.at_ms,
            items: answer.items.into_iter().map(item_answer_view).collect(),
        }),
        about: decision.about.into_iter().map(events::link).collect(),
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
        items: decision
            .items
            .into_iter()
            .map(|item| wire::DecisionItem {
                key: item.key,
                label: item.label,
                description: item.description,
                checked: item.checked,
                input: item.input.as_str().to_owned(),
            })
            .collect(),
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
        alerts: content
            .alerts
            .into_iter()
            .map(events::notification)
            .collect::<Result<_, _>>()
            .map_err(|error| err(StatusCode::INTERNAL_SERVER_ERROR, error))?,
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
    let mut decisions = match &caller {
        DecisionCaller::Host => store.recent().await,
        DecisionCaller::Agent { identity, .. } => store.asked_by_agent(identity).await,
    }
    .map_err(decision_error)?;
    Inbox::new(&m).name_askers(&mut decisions).await;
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
    let items = asked_items(q.items)?;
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
        items,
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
    Ok(Proto(named_decision_view(&m, decision).await))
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
    Ok(Proto(named_decision_view(&m, decision).await))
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

/// The user alone answers (`user_routes`): an agent must not settle its own questions.
pub(crate) async fn answer_decision(
    State(m): State<App>,
    Path(id): Path<String>,
    Proto(q): Proto<wire::DecisionReply>,
) -> ApiResult<wire::Decision> {
    let reply = Reply {
        choice: q.choice,
        comment: q.comment,
        items: q
            .items
            .into_iter()
            .map(|item| DecisionItemAnswer {
                key: item.key,
                checked: item.checked,
                text: item.text,
            })
            .collect(),
    };
    let decision = Inbox::new(&m)
        .answer(&id, reply)
        .await
        .map_err(decision_error)?;
    Ok(Proto(named_decision_view(&m, decision).await))
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
