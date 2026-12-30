//! HTTP handlers for task mailboxes and worker creation.
use crate::api::protobuf::{ApiError, Proto, domain};
use crate::application::worker_tasks;
use crate::application::workers::Workers;
use crate::shared::wire;

use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};

use crate::credentials::Cap;
use crate::shared::protocol::SESSION_HEADER;

use super::super::types::*;
use super::{ApiResult, App, err};

/// Persistence identities stay private; the wire contract exposes participant labels.
fn task_view(task: crate::tasks::Task) -> wire::Task {
    wire::Task {
        id: task.id,
        from: task.from,
        to: task.to,
        body: task.body,
        status: task.status.name().into(),
        note: task.note,
        created_ms: task.created_ms,
        updated_ms: task.updated_ms,
        history: task
            .history
            .into_iter()
            .map(|update| wire::TaskUpdate {
                sender: update.sender,
                status: update.status.name().into(),
                note: update.note,
                timestamp_ms: update.timestamp_ms,
            })
            .collect(),
        worker: task.worker.map(|worker| wire::WorkerTask {
            session: worker.session,
            parent: worker.parent,
            durable: worker.durable,
        }),
        worker_slot_ahead: None,
        worker_warning: None,
        recipient_held: None,
        stalled: false,
        gate: task.gate.map(|gate| wire::TaskGate {
            attempts: gate.attempts,
            runs: gate.runs,
            skipped: gate.skipped,
            passed: gate.passed,
            reason: gate.reason,
        }),
        result: task
            .result
            .iter()
            .map(|field| wire::TaskResultField {
                name: field.name.clone(),
                kind: field.kind.name().to_owned(),
                choices: field.choices.clone(),
            })
            .collect(),
        fields_json: task
            .fields
            .as_ref()
            .map(|fields| crate::tasks::result::fields_json(fields).to_string()),
    }
}

/// A task view that says how many queued spawns start before its worker.
fn task_view_queued(m: &App, task: crate::tasks::Task) -> wire::Task {
    let ahead = m.services.worker_queue.ahead(&task.id);
    let mut view = task_view(task);
    view.worker_slot_ahead = ahead.map(|ahead| u32::try_from(ahead).unwrap_or(u32::MAX));
    view
}

/// The request must hold the session boundary through identity resolution and store access.
async fn task_identity(m: &App, cap: &Cap, headers: &HeaderMap) -> Result<String, ApiError> {
    task_participant(m, cap, headers)
        .await
        .map(|participant| participant.identity)
}

async fn task_participant(
    m: &App,
    cap: &Cap,
    headers: &HeaderMap,
) -> Result<crate::tasks::Participant, ApiError> {
    let name = task_principal(cap, headers)?;
    m.sessions
        .task_participant(&name)
        .await
        .map_err(|error| err(StatusCode::BAD_REQUEST, error))
}

pub(crate) fn task_principal(
    cap: &Cap,
    headers: &HeaderMap,
) -> Result<String, crate::api::protobuf::ApiError> {
    worker_tasks::principal(
        cap,
        headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok()),
    )
    .map_err(operation_error)
}

/// A task endpoint can be a live session or `host`.
/// The daemon checks `host` here because it is not a session.
/// It has no session record for the access check, and grants cannot include it.
/// Agents can use the host mailbox to report results to the user.
pub(crate) async fn task_endpoint_known(m: &App, who: &str) -> bool {
    who == crate::tasks::HOST || m.sessions.session_known(who).await
}

pub(crate) async fn create_task(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::CreateTaskReq>,
) -> ApiResult<wire::TaskResult> {
    let q: CreateTaskReq = domain(q)?;
    let result =
        TaskResultField::declared(q.result).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let from = task_principal(&cap, &headers)?;
    if !task_endpoint_known(&m, &from).await {
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!("Session {from} does not exist."),
        ));
    }
    if !task_endpoint_known(&m, &q.to).await {
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!("Session {} does not exist.", q.to),
        ));
    }
    if q.to != crate::tasks::HOST
        && !m.sessions.cap_ok(&cap, &q.to).await
        && !m
            .sessions
            .worker_access(&cap, &q.to)
            .await
            .is_some_and(|access| access.followup)
    {
        return Err(err(StatusCode::FORBIDDEN, format!("not allowed: {}", q.to)));
    }
    let from = m
        .sessions
        .task_participant(&from)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let to = m
        .sessions
        .task_participant(&q.to)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let options = crate::tasks::TaskOptions {
        result,
        hold_gate: false,
        ..Default::default()
    };
    let task = m
        .sessions
        .create_task_with(from, to, q.body, None, options)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::TaskResult {
        task: Some(task_view(task)),
    }))
}

/// A spawn admission refusal carries its own status through the worker orchestration.
#[derive(Debug)]
struct SpawnRefused(StatusCode, &'static str);

impl std::fmt::Display for SpawnRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

impl std::error::Error for SpawnRefused {}

/// Create the task and child session as one operation.
/// The daemon saves the task before it starts the worker.
/// A failed start leaves a failed, queryable task and, when requested, a stopped session.
/// The user can choose any project. Scoped agents need the `spawn` permission, which
/// also says whether they may choose another project than their own.
/// Takes the session boundary per stage, so credentials are rechecked at each admission.
pub(crate) async fn spawn_worker(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Proto(value): Proto<wire::SpawnWorkerReq>,
) -> ApiResult<wire::WorkerResult> {
    let q: SpawnWorkerReq = domain(value)?;
    let result =
        TaskResultField::declared(q.result).map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    let from = task_principal(&cap, &headers)?;
    let generation = generation.map(|g| g.0.0);
    let new_worktree = q.new_worktree;
    let project = q.project.clone();
    let admit = || async {
        if !m.config_authority.still_admits(&cap, generation) {
            return Err(SpawnRefused(StatusCode::UNAUTHORIZED, "capability revoked").into());
        }
        if new_worktree {
            let scope = m.sessions.worktree_scope(&cap).await;
            let reached = Workers::new(&m)
                .project_in_scope(&from, &project, scope)
                .await;
            if !scope.allowed() || reached.is_err() {
                return Err(
                    SpawnRefused(StatusCode::FORBIDDEN, "Worktree management is denied.").into(),
                );
            }
        }
        Ok(())
    };
    let checkout = if q.new_worktree {
        if !q.worktree.is_empty() {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "Choose an existing worktree or request a new one.",
            ));
        }
        crate::application::workers::WorkerCheckout::New {
            base: q.base,
            name: q.worktree_name,
        }
    } else {
        if !q.base.is_empty() || !q.worktree_name.is_empty() {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "Set new_worktree to true to use base or worktree_name.",
            ));
        }
        crate::application::workers::WorkerCheckout::Existing(q.worktree)
    };
    let worker = Workers::new(&m)
        .spawn(
            crate::application::workers::WorkerRequest {
                caller: from.clone(),
                name: q.name,
                project: q.project,
                template: q.template,
                body: q.body,
                durable: q.durable,
                checkout,
                options: crate::tasks::TaskOptions {
                    card_text: q.card_text,
                    result,
                    hold_gate: false,
                    ..Default::default()
                },
                run: None,
            },
            None,
            admit,
        )
        .await
        .map_err(|e| match e.downcast_ref::<SpawnRefused>() {
            Some(SpawnRefused(status, message)) => err(*status, message),
            None => err(StatusCode::BAD_REQUEST, e),
        })?;
    let mut task = task_view(worker.task);
    task.worker_slot_ahead = worker
        .queued_ahead
        .map(|ahead| u32::try_from(ahead).unwrap_or(u32::MAX));
    Ok(Proto(wire::WorkerResult {
        task: Some(task),
        worker: Some(wire::WorkerIdentity {
            worktree: worker.worktree,
            name: worker.session.clone(),
            session: worker.session,
            parent: from,
            durable: q.durable,
        }),
    }))
}

/// Spawns waiting for a worker slot. The user and an agent with SlopWorld control see every
/// project; another agent sees its own project's entries and its own workers elsewhere.
pub(crate) async fn worker_queue(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::WorkerQueueReply> {
    let caller = task_principal(&cap, &headers)?;
    let everything = if cap.may_create() {
        caller == crate::tasks::HOST
    } else {
        m.sessions.administers(&cap).await
    };
    let project = if everything {
        None
    } else {
        Some(
            Workers::new(&m)
                .worker_project(&caller, "")
                .await
                .map_err(|error| err(StatusCode::BAD_REQUEST, error))?,
        )
    };
    let max_running = m
        .config_authority
        .read_config()
        .await
        .daemon
        .workers
        .max_running;
    Ok(Proto(wire::WorkerQueueReply {
        workers: m
            .services
            .worker_queue
            .snapshot()
            .into_iter()
            .filter(|entry| {
                project
                    .as_ref()
                    .is_none_or(|own| *own == entry.project || entry.parent == caller)
            })
            .map(|entry| wire::QueuedWorker {
                task: entry.task,
                session: entry.session,
                parent: entry.parent,
                project: entry.project,
                template: entry.template,
                durable: entry.durable,
                queued_ms: entry.queued_ms,
            })
            .collect(),
        max_running,
        running: u32::try_from(Workers::new(&m).occupied_slots().await).unwrap_or(u32::MAX),
    }))
}

pub(crate) async fn list_tasks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<ListTasksQuery>,
) -> ApiResult<wire::TasksReply> {
    let who = task_identity(&m, &cap, &headers).await?;
    if q.all {
        super::guard_admin(&m, &cap, "list all tasks").await?;
    }
    if q.all && q.direction.is_some() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "A direction narrows the caller's own tasks; it does not combine with all.",
        ));
    }
    let store = m.sessions.task_store();
    // Only the complete list is revised: a mailbox also depends on the caller's identity.
    let (revision, tasks) = if q.all {
        store.all_tasks_since_async(q.since, q.summary).await
    } else {
        store.tasks_for_async(&who).await.map(|mut tasks| {
            // Direction follows identities; the labels may predate a rename.
            match q.direction {
                Some(TaskDirection::Sent) => tasks.retain(|task| task.sent_by(&who)),
                Some(TaskDirection::Received) => tasks.retain(|task| task.recipient_is(&who)),
                None => {}
            }
            (String::new(), Some(tasks))
        })
    }
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Proto(wire::TasksReply {
        unchanged: tasks.is_none(),
        tasks: tasks.into_iter().flatten().map(task_view).collect(),
        revision,
    }))
}

pub(crate) async fn one_task(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::TaskResult> {
    let who = task_identity(&m, &cap, &headers).await?;
    // Who lists every task can open each of them, including agent-to-agent work. The user
    // acting as a session sees what that session does.
    let everything = if cap.may_create() {
        who == crate::tasks::HOST
    } else {
        m.sessions.administers(&cap).await
    };
    let task = if everything {
        m.sessions.task_store().task_any_async(&id).await
    } else {
        m.sessions.task_store().task_for_async(&who, &id).await
    };
    let task = task
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| {
            err(
                StatusCode::NOT_FOUND,
                format!("Task {id} was not found or is not available to this caller."),
            )
        })?;
    let warning = crate::application::worker_turn::warning(&m, &task).await;
    let held = recipient_held(&m, &task).await;
    let stalled = crate::application::worker_turn::stalled(&task, warning.as_ref(), held.is_some());
    let mut view = task_view_queued(&m, task);
    view.stalled = stalled;
    view.worker_warning = warning.map(|warning| warning.text);
    view.recipient_held = held;
    Ok(Proto(wire::TaskResult { task: Some(view) }))
}

/// Why an open task's recipient cannot read follow-ups: it waits on a dialog only a person
/// should answer. `task show` and `task wait` print it, so a parent does not wait silently.
async fn recipient_held(m: &App, task: &crate::tasks::Task) -> Option<String> {
    use crate::tasks::Status;
    if !matches!(
        task.status,
        Status::Queued | Status::Accepted | Status::Working
    ) {
        return None;
    }
    let dialog = m.sessions.input_hold_for_identity(&task.to_id).await?;
    Some(format!("{} waits on {}", task.to, dialog.describe()))
}

pub(crate) async fn update_task(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Proto(q): Proto<wire::UpdateTaskReq>,
) -> ApiResult<wire::TaskResult> {
    let q: UpdateTaskReq = domain(q)?;
    let who = task_participant(&m, &cap, &headers).await?;
    let task = worker_tasks::update(
        &m,
        &cap,
        who,
        &id,
        q.status,
        q.note,
        q.skip_checks,
        q.fields,
    )
    .await
    .map_err(operation_error)?;
    Ok(Proto(wire::TaskResult {
        task: Some(task_view(task)),
    }))
}

pub(crate) async fn prune_tasks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Query(q): Query<PruneTasksQuery>,
) -> ApiResult<wire::TaskBatchResult> {
    let who = task_participant(&m, &cap, &headers).await?;
    if q.all {
        super::guard_admin(&m, &cap, "prune tasks for all participants").await?;
    }
    let removed = m
        .sessions
        .task_store()
        .prune_tasks_async(&who, q.all)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(batch_view(removed, true)))
}

fn operation_error(error: worker_tasks::OperationError) -> ApiError {
    use worker_tasks::Failure;
    let status = match error.failure {
        Failure::Invalid => StatusCode::BAD_REQUEST,
        Failure::Forbidden => StatusCode::FORBIDDEN,
        Failure::Missing => StatusCode::NOT_FOUND,
        Failure::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        Failure::Unauthorized => StatusCode::UNAUTHORIZED,
    };
    err(status, error.message)
}

pub(crate) async fn followup_task(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    generation: Option<Extension<crate::api::RootGeneration>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Proto(q): Proto<wire::WorkerFollowupReq>,
) -> ApiResult {
    worker_tasks::followup(
        &m,
        &cap,
        generation.map(|g| g.0.0),
        headers
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
        id,
        q.body,
    )
    .await
    .map_err(operation_error)?;
    Ok(Proto(wire::Ack { ok: true }))
}

pub(crate) async fn set_agent_permissions(
    State(m): State<App>,
    Path(name): Path<String>,
    Proto(q): Proto<wire::AgentPermissionsReq>,
) -> ApiResult {
    let access = domain(
        q.permissions
            .ok_or_else(|| err(StatusCode::BAD_REQUEST, "Worker permissions are required."))?,
    )?;
    super::ack_result(Workers::new(&m).set_access(&name, &q.task_id, access).await)
}

pub(crate) async fn cancel_tasks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::RemoveTasksReq>,
) -> ApiResult<wire::TaskBatchResult> {
    let q: RemoveTasksReq = domain(q)?;
    let who = task_participant(&m, &cap, &headers).await?;
    let tasks = worker_tasks::cancel(&m, &cap, who, q.ids)
        .await
        .map_err(operation_error)?;
    Ok(Proto(batch_view(tasks, false)))
}

pub(crate) async fn remove_task(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<wire::TaskResult> {
    let who = task_participant(&m, &cap, &headers).await?;
    let task = m
        .sessions
        .task_store()
        .remove_task_async(&who, &id, m.sessions.administers(&cap).await)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::TaskResult {
        task: Some(task_view(task)),
    }))
}

pub(crate) async fn remove_tasks(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::RemoveTasksReq>,
) -> ApiResult<wire::TaskBatchResult> {
    let q: RemoveTasksReq = domain(q)?;
    let who = task_participant(&m, &cap, &headers).await?;
    let removed = m
        .sessions
        .task_store()
        .remove_tasks_async(&who, &q.ids, m.sessions.administers(&cap).await)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(batch_view(removed, true)))
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;

fn batch_view(result: crate::tasks::BatchResult, removal: bool) -> wire::TaskBatchResult {
    wire::TaskBatchResult {
        removed: if removal {
            result.committed.len() as u64
        } else {
            0
        },
        committed: result.committed,
        unchanged: result.unchanged,
        absent: result.absent,
        failed: result
            .failed
            .into_iter()
            .map(|failure| wire::TaskBatchFailure {
                id: failure.id,
                error: failure.error,
            })
            .collect(),
        unattempted: result.unattempted,
        tasks: result.tasks.into_iter().map(task_view).collect(),
    }
}

/// Exclusive admission serializes hooks with follow-up delivery and explicit finishes.
pub(crate) async fn worker_turn(
    State(m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(q): Proto<wire::WorkerTurnReq>,
) -> ApiResult<wire::WorkerTurnReply> {
    let who = task_participant(&m, &cap, &headers).await?;
    if matches!(q.event.as_str(), "SessionStart" | "WorkerPrompt") {
        let task = m
            .sessions
            .task_store()
            .task_for_async(&who.identity, &q.task)
            .await
            .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let prompt = task.and_then(|task| {
            crate::application::worker_prompt::reprint(
                task,
                &who.identity,
                q.event == "WorkerPrompt",
            )
        });
        return Ok(Proto(wire::WorkerTurnReply {
            prompt,
            retry: None,
        }));
    }
    let retry = crate::application::worker_turn::handle(&m, who, q)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::WorkerTurnReply {
        retry,
        prompt: None,
    }))
}
