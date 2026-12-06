//! Worker task authorization, destination planning, and follow-up delivery coordination.
//! Session owns identity and delivery leases; tasks owns mutation policy and persistence.
use super::{Application, Configuration};
use crate::credentials::Cap;
use crate::shared::protocol::SESSION_HEADER;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Failure {
    Invalid,
    Forbidden,
    Missing,
    Internal,
    Unauthorized,
}

#[derive(Debug)]
pub(crate) struct OperationError {
    pub(crate) failure: Failure,
    pub(crate) message: String,
}
fn err(failure: Failure, error: impl std::fmt::Display) -> OperationError {
    OperationError {
        failure,
        message: error.to_string(),
    }
}

pub(crate) fn principal(
    cap: &Cap,
    requested_caller: Option<&str>,
) -> Result<String, OperationError> {
    let who = cap
        .principal()
        .map(str::to_string)
        .or_else(|| requested_caller.map(str::to_owned))
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            err(
                Failure::Invalid,
                format!("Set the {SESSION_HEADER} header for this root task request."),
            )
        })?;
    // A session named `host` must not acquire host authority through a grant.
    if who == crate::tasks::HOST && !cap.may_create() {
        return Err(err(
            Failure::Forbidden,
            "Only the root token can use the host identity.",
        ));
    }
    Ok(who)
}

/// Task participation and each worker action permission are checked independently.
async fn require_cancel_permission(
    m: &Application,
    cap: &Cap,
    who: &str,
    id: &str,
) -> Result<bool, OperationError> {
    if cap.may_create() {
        return Ok(false);
    }
    let Some(task) = m
        .sessions
        .task_store()
        .task_any_async(id)
        .await
        .map_err(|e| err(Failure::Internal, e))?
    else {
        return Ok(false);
    };
    if task.to_id == who {
        return Ok(false);
    }
    let target = m
        .sessions
        .views()
        .await
        .into_iter()
        .find(|view| view.launch.state_id == task.to_id);
    let access = match target {
        Some(target) => m.sessions.worker_access(cap, &target.name).await,
        None => None,
    };
    if !access.is_some_and(|access| access.cancel) {
        return Err(err(Failure::Forbidden, "Task cancellation is denied."));
    }
    Ok(true)
}

fn followup_denied() -> OperationError {
    err(Failure::Forbidden, "Follow-ups to this agent are denied.")
}

pub(crate) async fn followup_target(
    m: &Application,
    cap: &Cap,
    caller: &str,
    id: &str,
) -> Result<String, OperationError> {
    followup_destination(m, cap, caller, id)
        .await
        .map(|(name, _)| name)
}

/// Resolve the worker session name and the recipient identity the task records.
async fn followup_destination(
    m: &Application,
    cap: &Cap,
    _caller: &str,
    id: &str,
) -> Result<(String, String), OperationError> {
    let task = m
        .sessions
        .task_store()
        .task_any_async(id)
        .await
        .map_err(|e| err(Failure::Internal, e))?;
    // A scoped caller gets one answer for unknown and unpermitted tasks, so it cannot
    // probe which task IDs exist.
    let Some(task) = task else {
        return Err(if cap.may_create() {
            err(Failure::Missing, "Task is unavailable.")
        } else {
            followup_denied()
        });
    };
    let target = m
        .sessions
        .views()
        .await
        .into_iter()
        .find(|view| view.launch.state_id == task.to_id);
    if !cap.may_create() {
        let access = match &target {
            Some(target) => m.sessions.worker_access(cap, &target.name).await,
            None => None,
        };
        if !access.is_some_and(|access| access.followup) {
            return Err(followup_denied());
        }
    }
    if task.status == crate::tasks::Status::Canceled {
        return Err(err(Failure::Invalid, "Task is canceled."));
    }
    let target = target.ok_or_else(|| err(Failure::Missing, "Worker no longer exists."))?;
    let cfg = m
        .sessions
        .session_cfg(&target.name)
        .await
        .ok_or_else(|| err(Failure::Missing, "Worker no longer exists."))?;
    if cfg.state_id != task.to_id {
        return Err(err(Failure::Forbidden, "Worker identity changed."));
    }
    Ok((target.name, task.to_id))
}

pub(crate) async fn followup(
    m: &Application,
    cap: &Cap,
    generation: Option<u64>,
    requested_caller: Option<String>,
    id: String,
    body: String,
) -> Result<(), OperationError> {
    let validate_credentials = || {
        if !cap.is_valid()
            || (cap.may_create()
                && generation.is_none_or(|g| g != m.config_authority.root_generation()))
        {
            Err(err(Failure::Unauthorized, "capability revoked"))
        } else {
            Ok(())
        }
    };
    // Prepare under admission, then wait for readiness outside the boundary.
    let target = Configuration::new(m)
        .session_request(async {
            validate_credentials()?;
            let name =
                followup_target(m, cap, &principal(cap, requested_caller.as_deref())?, &id).await?;
            m.sessions
                .prepare_followup(&name, &body)
                .await
                .map_err(|e| err(Failure::Invalid, e))
        })
        .await?;
    m.sessions
        .wait_followup(&target)
        .await
        .map_err(|e| err(Failure::Invalid, e))?;
    // Revalidate before handing reopen and submission to an owned operation, so
    // requester cancellation cannot leave a reopened task without its delivery.
    Configuration::new(m)
        .session_request(async {
            validate_credentials()?;
            let sender = principal(cap, requested_caller.as_deref())?;
            let (_, recipient) = followup_destination(m, cap, &sender, &id).await?;
            let (sessions, id, body) = (m.sessions.clone(), id.clone(), body.clone());
            // A follow-up is an explicit reopen: a finished task returns to `queued`
            // before the text reaches the worker, so the worker's accept, progress and
            // finish cycle and the sender's `task wait` see an open task. Failed
            // delivery undoes the reopen unless the task changed meanwhile.
            m.sessions
                .owned_session_operation(async move {
                    let task_id = id.clone();
                    let reopened = sessions
                        .task_store()
                        .run(move |tasks| tasks.reopen_for_followup(&task_id, &recipient, &sender))
                        .await?;
                    let delivered = sessions.submit_followup(&target, &body).await;
                    if delivered.is_err()
                        && let Some(reopened) = reopened
                        && let Err(error) = sessions
                            .task_store()
                            .run(move |tasks| tasks.restore_reopened(reopened))
                            .await
                    {
                        tracing::warn!(
                            task = %id,
                            error = %format!("{error:#}"),
                            "could not restore a task after a failed follow-up"
                        );
                    }
                    delivered
                })
                .await
                .map_err(|e| err(Failure::Invalid, e))
        })
        .await
}

pub(crate) async fn cancel(
    m: &Application,
    cap: &Cap,
    who: crate::tasks::Participant,
    ids: Vec<String>,
) -> Result<crate::tasks::BatchResult, OperationError> {
    let mut supervised = Vec::new();
    for id in &ids {
        if require_cancel_permission(m, cap, &who.identity, id).await? {
            supervised.push(id.clone());
        }
    }
    let (identity, sender, ids, force) = (who.identity, who.name, ids, cap.may_create());
    let tasks = if supervised.is_empty() {
        m.sessions
            .task_store()
            .cancel_tasks_async(&identity, &sender, &ids, force)
            .await
    } else {
        m.sessions
            .task_store()
            .run(move |tasks| tasks.cancel_supervised(&identity, &sender, &ids, force, &supervised))
            .await
    }
    .map_err(|e| err(Failure::Invalid, e))?;
    Ok(tasks)
}

/// The store retains transition policy; application adds relationship authorization.
pub(crate) async fn update(
    m: &Application,
    cap: &Cap,
    who: crate::tasks::Participant,
    id: &str,
    status: crate::tasks::Status,
    note: Option<String>,
) -> Result<crate::tasks::Task, OperationError> {
    if status == crate::tasks::Status::Canceled {
        require_cancel_permission(m, cap, &who.identity, id).await?;
    }
    m.sessions
        .task_store()
        .update_task_async(&who.identity, &who.name, id, status, note)
        .await
        .map_err(|e| err(Failure::Invalid, e))
}
