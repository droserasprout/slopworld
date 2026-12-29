//! Match app hooks to the launch task, and settle a paused Claude turn after idle.
//! Session admission serializes the match and finish with a sender's reopen.
use super::{Application, Configuration, finish_gate::FinishGates};
use crate::shared::wire::WorkerTurnReq;
use crate::tasks::{Participant, Status, Task, WorkerTurn, Writer};
use anyhow::{Context, Result, ensure};
use std::time::Duration;

const IDLE_MS: u64 = 600_000;
/// Longest last message kept as a result, in bytes: room for a long report, not for pasted logs.
const MAX_RESULT: usize = 64 * 1024;

fn open(task: &Task) -> bool {
    task.worker.is_some()
        && task.turn.is_some()
        && !task.status.is_terminal()
        && task.status != Status::Checking
}

/// Fit a result into the limit by cutting its middle: long answers end with their conclusion.
fn bounded(message: String) -> String {
    const CUT: &str = "\n\n[Middle of the result cut to fit 64 KiB]\n\n";
    if message.trim().is_empty() {
        return "The worker returned no message.".into();
    }
    if message.len() <= MAX_RESULT {
        return message;
    }
    let half = (MAX_RESULT - CUT.len()) / 2;
    let (start, _) = message.split_at(message.floor_char_boundary(half));
    let (_, end) = message.split_at(message.ceil_char_boundary(message.len() - half));
    format!("{start}{CUT}{end}")
}

pub(crate) fn command(task: &Task) -> String {
    field_template(task, true)
}

pub(super) fn field_template(task: &Task, choices: bool) -> String {
    let mut cmd = format!("slopctl task finish --id {}", task.id);
    for field in &task.result {
        let value = if !choices || field.choices.is_empty() {
            "VALUE".into()
        } else {
            field.choices.join("|").replace('\'', r"'\''")
        };
        cmd.push_str(&format!(" --field {}='{value}'", field.name));
    }
    cmd.push_str(" \"RESULT\"");
    cmd
}

async fn save(app: &Application, task: &Task, turn: WorkerTurn) -> Result<()> {
    let id = task.id.clone();
    app.sessions
        .task_store()
        .run(move |tasks| tasks.bind_turn(&id, turn))
        .await
}

pub(crate) async fn handle(
    app: &Application,
    who: Participant,
    request: WorkerTurnReq,
) -> Result<Option<String>> {
    let WorkerTurnReq {
        task: id,
        turn: turn_id,
        event,
        message,
        background,
        delivery,
    } = request;
    let Some(task) = app
        .sessions
        .task_store()
        .task_for_async(&who.identity, &id)
        .await?
    else {
        return Ok(None);
    };
    if !task.recipient_is(&who.identity) || !open(&task) {
        return Ok(None);
    }
    ensure!(
        !turn_id.is_empty() && turn_id.len() <= 256,
        "Missing or invalid worker turn ID"
    );
    let mut turn = task.turn.clone().context("Missing worker turn")?;
    // A lost reply can replay the same hook. Preserve mailbox exclusion and
    // replay a field reminder without spending the worker's second attempt.
    ensure!(delivery.len() <= 64, "Invalid hook delivery ID");
    if !delivery.is_empty() && turn.delivery == delivery {
        return Ok(
            (event == "Stop" && turn.reminded && turn.pending.is_none()).then(|| reminder(&task))
        );
    }
    turn.delivery = delivery;
    match event.as_str() {
        "UserPromptSubmit" => {
            if turn.mailbox {
                turn.mailbox = false;
                turn.id.clear();
            } else {
                turn.id = turn_id;
            }
            turn.pending = None;
            save(app, &task, turn).await?;
        }
        "Stop" if turn.id == turn_id => {
            let message = bounded(message);
            if !background {
                return complete(app, &task, turn, who, message).await;
            }
            turn.pending = Some(message);
            turn.stopped_ms = crate::clock::unix_ms();
            save(app, &task, turn.clone()).await?;
            watch(app, task.id, turn.stopped_ms);
        }
        _ => {}
    }
    Ok(None)
}

fn reminder(task: &Task) -> String {
    format!("Supply every required field with: {}", command(task))
}

async fn complete(
    app: &Application,
    task: &Task,
    mut turn: WorkerTurn,
    who: Participant,
    message: String,
) -> Result<Option<String>> {
    let status = if task.result.is_empty() {
        if FinishGates::new(app)
            .finish(&who, &task.id, Some(message.clone()), None, None)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        Status::Done
    } else if turn.reminded {
        Status::Failed
    } else {
        turn.reminded = true;
        turn.pending = None;
        save(app, task, turn).await?;
        return Ok(Some(reminder(task)));
    };
    let id = task.id.clone();
    let saved = app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.update_gated(
                &who.identity,
                Writer::from(&who),
                &id,
                status,
                Some(message),
                None,
                None,
            )
        })
        .await?;
    app.sessions.notify_task(&saved).await;
    Ok(None)
}

async fn idle_since(app: &Application, task: &Task) -> Option<u64> {
    app.sessions.worker_idle_since(&task.to_id, &task.id).await
}

pub(crate) async fn warning(app: &Application, task: &Task) -> Option<String> {
    if !open(task) {
        return None;
    }
    let since = idle_since(app, task).await?;
    if task.turn.as_ref()?.pending.is_some() {
        return Some("worker paused for background work".into());
    }
    (crate::clock::unix_ms().saturating_sub(since.max(task.updated_ms)) >= 30_000)
        .then(|| "worker idle without a result, check its terminal or send a follow-up".into())
}

pub(super) fn rearm(app: &Application, task: &Task) {
    if open(task)
        && let Some(turn) = &task.turn
        && turn.pending.is_some()
    {
        watch(app, task.id.clone(), turn.stopped_ms);
    }
}

fn watch(app: &Application, id: String, stamp: u64) {
    let app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            match Configuration::new(&app)
                .session_request(expire(&app, &id, stamp))
                .await
            {
                Ok(true) => break,
                Ok(false) => {}
                Err(error) => tracing::warn!(task=%id,"paused worker: {error:#}"),
            }
        }
    });
}

fn expired(stamp: u64, since: u64, now: u64) -> bool {
    now.saturating_sub(since.max(stamp)) >= IDLE_MS
}

async fn expire(app: &Application, id: &str, stamp: u64) -> Result<bool> {
    let Some(task) = app.sessions.task_store().task_any_async(id).await? else {
        return Ok(true);
    };
    let Some(turn) = task
        .turn
        .as_ref()
        .filter(|t| open(&task) && t.stopped_ms == stamp)
    else {
        return Ok(true);
    };
    let Some(message) = turn.pending.clone() else {
        return Ok(true);
    };
    let Some(since) = idle_since(app, &task).await else {
        return Ok(false);
    };
    if !expired(stamp, since, crate::clock::unix_ms()) {
        return Ok(false);
    }
    let Some(session) = app.sessions.session_cfg_by_identity(&task.to_id).await else {
        return Ok(true);
    };
    let who = Participant {
        name: session.name.clone(),
        identity: task.to_id.clone(),
    };
    if let Some(reason) = complete(app, &task, turn.clone(), who, message).await? {
        let target = app
            .sessions
            .prepare_followup_for(&session.name, &task.to_id, &reason)
            .await?;
        app.sessions.submit_followup(&target, &reason).await?;
    }
    Ok(true)
}

#[cfg(test)]
#[path = "worker_turn_tests.rs"]
mod tests;
