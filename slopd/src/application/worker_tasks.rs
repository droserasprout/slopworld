//! Worker task authorization, destination planning, and follow-up delivery coordination.
//! Session owns identity and delivery leases; tasks owns mutation policy and persistence.
use super::{Application, Configuration};
use crate::credentials::Cap;
use crate::shared::protocol::SESSION_HEADER;
use crate::tasks::Writer;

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
/// The alternate form keeps an `anyhow::Error`'s whole context chain in the reply; other
/// `Display` types ignore the flag.
fn err(failure: Failure, error: impl std::fmt::Display) -> OperationError {
    OperationError {
        failure,
        message: format!("{error:#}"),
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
    if m.sessions.administers(cap).await {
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
        .map(|destination| destination.name)
}

pub(crate) struct FollowupDestination {
    pub(crate) name: String,
    pub(crate) recipient: String,
    /// Only the sender, the user or an agent with SlopWorld control reopens a finished or
    /// checking task; others just deliver.
    pub(crate) may_reopen: bool,
}

pub(crate) async fn followup_destination(
    m: &Application,
    cap: &Cap,
    caller: &str,
    id: &str,
) -> Result<FollowupDestination, OperationError> {
    let administers = m.sessions.administers(cap).await;
    let task = m
        .sessions
        .task_store()
        .task_any_async(id)
        .await
        .map_err(|e| err(Failure::Internal, e))?;
    // One answer for unknown and unpermitted tasks, so IDs cannot be probed.
    let Some(task) = task else {
        return Err(if administers {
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
    if !administers {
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
    let may_reopen = administers
        || m.sessions
            .sender_participant(caller)
            .await
            .is_ok_and(|caller| caller.identity == task.from_id);
    Ok(FollowupDestination {
        name: target.name,
        recipient: task.to_id,
        may_reopen,
    })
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
    let (target, launch_task) = Configuration::new(m)
        .session_request(async {
            validate_credentials()?;
            let name =
                followup_target(m, cap, &principal(cap, requested_caller.as_deref())?, &id).await?;
            // The task the recipient's SLOPWORLD_TASK_ID names, fixed at its launch.
            let launch_task = m.sessions.session_cfg(&name).await.map(|s| s.task_id);
            let target = m
                .sessions
                .prepare_followup(&name, &body)
                .await
                .map_err(|e| err(Failure::Invalid, e))?;
            Ok((target, launch_task))
        })
        .await?;
    m.sessions
        .wait_followup(&target)
        .await
        .map_err(|e| err(Failure::Invalid, e))?;
    // Revalidate first: cancellation must not leave a reopened task undelivered.
    Configuration::new(m)
        .session_request(async {
            validate_credentials()?;
            let sender = principal(cap, requested_caller.as_deref())?;
            let destination = followup_destination(m, cap, &sender, &id).await?;
            // The sender's identity now, under this admission, for the reopen's record.
            let by = Writer::from(
                &m.sessions
                    .sender_participant(&sender)
                    .await
                    .map_err(|e| err(Failure::Invalid, e))?,
            );
            let (app, sessions) = (m.clone(), m.sessions.clone());
            let (id, body) = (id.clone(), body.clone());
            // Failed delivery undoes the reopen unless the task changed meanwhile.
            m.sessions
                .owned_session_operation(Box::pin(async move {
                    let launch = match launch_task.as_deref().filter(|id| !id.is_empty()) {
                        Some(id) => sessions.task_store().task_any_async(id).await?,
                        None => None,
                    };
                    let raw = launch
                        .as_ref()
                        .is_some_and(|t| t.turn.is_some() && t.to_id == destination.recipient);
                    let reopened = if destination.may_reopen {
                        let (task_id, recipient) = (id.clone(), destination.recipient);
                        sessions
                            .task_store()
                            .run(move |tasks| tasks.reopen_for_followup(&task_id, &recipient, by))
                            .await?
                    } else {
                        None
                    };
                    let body = match &reopened {
                        _ if raw && launch_task.as_deref() == Some(&id) => body,
                        Some(_) => reopened_followup_text(&body, &id),
                        None if launch_task.as_deref() != Some(id.as_str()) => {
                            other_task_followup_text(&body, &id)
                        }
                        None => body,
                    };
                    let delivered = sessions.submit_followup(&target, &body).await;
                    // The new submit hook waits for this boundary. Invalidate the old
                    // turn even on an open task, which did not go through reopen.
                    if delivered.is_ok()
                        && raw
                        && let Some(task) = launch
                        && !task.status.is_terminal()
                        && task.status != crate::tasks::Status::Checking
                        && let Some(mut turn) = task.turn
                    {
                        turn.id.clear();
                        turn.pending = None;
                        turn.mailbox = task.id != id;
                        sessions
                            .task_store()
                            .run(move |tasks| tasks.bind_turn(&task.id, turn))
                            .await?;
                    }
                    if delivered.is_err()
                        && let Some(reopened) = reopened
                    {
                        undo_reopen(&app, &id, reopened).await;
                    }
                    delivered
                }))
                .await
                .map_err(|e| err(Failure::Invalid, e))
        })
        .await
}

/// Undoes the reopen of a follow-up that was not delivered; the checks of a round it ended
/// start again, as a new round.
pub(super) async fn undo_reopen(m: &Application, id: &str, reopened: crate::tasks::Reopened) {
    let ended = reopened.ended_runs().to_vec();
    let restored = m
        .sessions
        .task_store()
        .run(move |tasks| tasks.restore_reopened(reopened))
        .await;
    match restored {
        Ok(Some(task)) if task.status == crate::tasks::Status::Checking => {
            // Not awaited: starting checks must not hold the session boundary.
            let app = m.clone();
            tokio::spawn(async move {
                // The old watcher does so too, but only once it reads the task again.
                super::finish_gate::cancel_runs(&app, &ended).await;
                super::finish_gate::FinishGates::new(&app)
                    .restart(task)
                    .await;
            });
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(
            task = %id,
            error = %format!("{error:#}"),
            "could not restore a task after a failed follow-up"
        ),
    }
}

/// Plain text only: control characters were checked on the caller's text.
pub(crate) fn reopened_followup_text(body: &str, id: &str) -> String {
    format!(
        "{body}\n\n(This follow-up reopened task {id}. Run `slopctl task accept --id {id}` \
         and follow what it prints.)"
    )
}

/// A follow-up about a task other than the recipient's launch task names it, because
/// the recipient's SLOPWORLD_TASK_ID does not.
pub(crate) fn other_task_followup_text(body: &str, id: &str) -> String {
    format!(
        "{body}\n\n(This follow-up is about task {id}; pass `--id {id}` to slopctl task commands.)"
    )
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
    let (by, force) = (Writer::from(&who), m.sessions.administers(cap).await);
    let tasks = if supervised.is_empty() {
        m.sessions
            .task_store()
            .cancel_tasks_async(&who.identity, by, &ids, force)
            .await
    } else {
        let identity = who.identity;
        m.sessions
            .task_store()
            .run(move |tasks| tasks.cancel_supervised(&identity, by, &ids, force, &supervised))
            .await
    }
    .map_err(|e| err(Failure::Invalid, e))?;
    Ok(tasks)
}

/// The store retains transition policy; application adds relationship authorization.
/// `fields` are a finish's structured values as given (`--field NAME=VALUE`); only a
/// finish carries them, checked against the task's declared result.
#[expect(
    clippy::too_many_arguments,
    reason = "one update request: caller, task, status, note, gate skip, result values"
)]
pub(crate) async fn update(
    m: &Application,
    cap: &Cap,
    who: crate::tasks::Participant,
    id: &str,
    status: crate::tasks::Status,
    note: Option<String>,
    skip_checks: Option<String>,
    fields: std::collections::BTreeMap<String, String>,
) -> Result<crate::tasks::Task, OperationError> {
    use crate::tasks::Status;
    if status == Status::Canceled {
        require_cancel_permission(m, cap, &who.identity, id).await?;
    }
    if status == Status::Checking {
        return Err(err(
            Failure::Invalid,
            "Only the finish gate sets a task to checking; report done instead.",
        ));
    }
    let skip_checks = skip_checks.filter(|reason| !reason.trim().is_empty());
    if skip_checks.is_some() && status != Status::Done {
        return Err(err(Failure::Invalid, "Only a finish can skip the checks."));
    }
    if !fields.is_empty() && status != Status::Done {
        return Err(err(
            Failure::Invalid,
            "Only a finish carries result fields.",
        ));
    }
    // Checked before the gate: a finish the declaration refuses never starts checks.
    let fields = if status == Status::Done {
        let (identity, id) = (who.identity.clone(), id.to_owned());
        m.sessions
            .task_store()
            .run(move |tasks| tasks.finish_fields(&identity, &id, &fields))
            .await
            .map_err(|e| err(Failure::Invalid, e))?
    } else {
        None
    };
    // A gated finish runs the project checks first; the gate settles the task.
    if status == Status::Done
        && let Some(task) = super::finish_gate::FinishGates::new(m)
            .finish(&who, id, note.clone(), skip_checks, fields.clone())
            .await
            .map_err(|e| err(Failure::Invalid, e))?
    {
        return Ok(task);
    }
    let (identity, by, id) = (
        who.identity.clone(),
        crate::tasks::Writer::from(&who),
        id.to_owned(),
    );
    let task = m
        .sessions
        .task_store()
        .run(move |tasks| tasks.update_gated(&identity, by, &id, status, note, None, fields))
        .await
        .map_err(|e| err(Failure::Invalid, e))?;
    m.sessions.notify_task(&task).await;
    Ok(task)
}

#[cfg(test)]
#[path = "worker_tasks_tests.rs"]
mod tests;
