//! Match app hooks to the launch task, and settle a paused Claude turn after idle.
//! Session admission serializes the match and finish with a sender's reopen.
use super::{Application, Configuration, finish_gate::FinishGates};
use crate::shared::wire::WorkerTurnReq;
use crate::tasks::{Participant, Status, Task, WorkerTurn, Writer};
use anyhow::{Context, Result, ensure};
use std::time::Duration;

const IDLE_MS: u64 = 600_000;
/// Idle time after which a worker without a result gets a warning.
const WARN_MS: u64 = 30_000;
/// The same for a worker that has not taken its prompt yet: a slow start also looks idle.
const START_MS: u64 = 300_000;
/// Commands named in the question about those a turn left running.
const MAX_COMMANDS: usize = 5;
/// Longest provider error kept on a task, in characters.
const MAX_ERROR: usize = 400;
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

/// One line that names a provider error, as `rate_limit: API Error: ...`.
fn provider_error(kind: &str, message: &str) -> String {
    let words = |text: &str| {
        text.split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let line = match (words(kind), words(message)) {
        (kind, message) if message.is_empty() => kind,
        (kind, message) if kind.is_empty() => message,
        (kind, message) => format!("{kind}: {message}"),
    };
    if line.is_empty() {
        return "no details".into();
    }
    match line.char_indices().nth(MAX_ERROR) {
        Some((cut, _)) => format!("{}…", line.split_at(cut).0),
        None => line,
    }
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
        error,
        running,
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
    // A lost reply can replay the same hook. Preserve mailbox exclusion and repeat the
    // answer without spending the worker's second attempt.
    ensure!(delivery.len() <= 64, "Invalid hook delivery ID");
    if !delivery.is_empty() && turn.delivery == delivery {
        return Ok(turn.reply);
    }
    turn.delivery = delivery;
    turn.reply = None;
    match event.as_str() {
        "UserPromptSubmit" => {
            // A turn that finished background work started is not the follow-up a mailbox
            // exclusion waits for.
            if turn.mailbox && !background {
                turn.mailbox = false;
                turn.id.clear();
            } else {
                // A prompt that steers the running turn does not give it a second question.
                turn.asked &= turn.id == turn_id;
                turn.id = turn_id;
            }
            turn.pending = None;
            turn.error = None;
            save(app, &task, turn).await?;
        }
        "Stop" if turn.id == turn_id => {
            let message = bounded(message);
            turn.error = None;
            // Codex does not wake up when a command ends, so ask once per turn. The turn goes
            // on, so its message is not an answer yet.
            if !running.is_empty() && !turn.asked {
                turn.asked = true;
                turn.pending = None;
                turn.reply = Some(still_running(&task, &running));
                let reply = turn.reply.clone();
                save(app, &task, turn).await?;
                return Ok(reply);
            }
            if !background {
                return complete(app, &task, turn, who, message).await;
            }
            turn.pending = Some(message);
            turn.stopped_ms = crate::clock::unix_ms();
            save(app, &task, turn.clone()).await?;
            watch(app, task.id, turn.stopped_ms);
        }
        // The turn is over without an answer, and what an earlier one said while it waited for
        // background work is none either. Keep the task open for a follow-up.
        "StopFailure" if turn.id == turn_id => {
            turn.pending = None;
            turn.error = Some(provider_error(&error, &message));
            save(app, &task, turn).await?;
        }
        _ => {}
    }
    Ok(None)
}

fn still_running(task: &Task, commands: &[String]) -> String {
    let mut names = commands
        .iter()
        .take(MAX_COMMANDS)
        .map(|command| format!("`{command}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let more = commands.len().saturating_sub(MAX_COMMANDS);
    if more > 0 {
        names.push_str(&format!(" and {more} more"));
    }
    // A declared result comes with the finish command instead.
    let repeat = if task.result.is_empty() {
        " Your last message is the result, so give it in full again."
    } else {
        ""
    };
    format!(
        "Commands from this session still run in the background: {names}. If your result needs \
         their output, wait for them now: nothing wakes you when they end. Otherwise end your \
         turn again and leave them running.{repeat}"
    )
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
        turn.reply = Some(reminder(task));
        let reply = turn.reply.clone();
        save(app, task, turn).await?;
        return Ok(reply);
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

/// What a reader of an open task should know about its idle worker.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Warning {
    pub(crate) text: String,
    /// No result will come by itself, so a wait on the task should end.
    pub(crate) stalled: bool,
}

/// The worker left an answer that becomes the result unless background work brings a newer one.
pub(crate) fn paused(task: &Task) -> bool {
    open(task)
        && task
            .turn
            .as_ref()
            .is_some_and(|turn| turn.pending.is_some())
}

/// Whether a wait on the task cannot end by itself. A paused worker's can, even when its
/// background work opened the dialog that holds it.
pub(crate) fn stalled(task: &Task, warning: Option<&Warning>, held: bool) -> bool {
    warning.is_some_and(|warning| warning.stalled) || (held && !paused(task))
}

pub(crate) async fn warning(app: &Application, task: &Task) -> Option<Warning> {
    if !open(task) {
        return None;
    }
    let since = idle_since(app, task).await?;
    idle_warning(task, since, crate::clock::unix_ms())
}

fn idle_warning(task: &Task, since: u64, now: u64) -> Option<Warning> {
    let turn = task.turn.as_ref()?;
    if paused(task) {
        return Some(Warning {
            text: "worker paused for background work".into(),
            stalled: false,
        });
    }
    // The app said that the turn is over, so there is no idle time to wait for. Background work
    // may still start another turn, whose Stop finishes the task as usual.
    if let Some(error) = &turn.error {
        return Some(Warning {
            text: format!("worker stopped on a provider error: {error}"),
            stalled: true,
        });
    }
    let idle = now.saturating_sub(since.max(task.updated_ms));
    (idle >= WARN_MS).then(|| Warning {
        text: "worker idle without a result, check its terminal or send a follow-up".into(),
        stalled: !turn.id.is_empty() || idle >= START_MS,
    })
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
