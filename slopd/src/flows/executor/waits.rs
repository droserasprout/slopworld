//! The core waits (`wait_any`, `wait_all`, `wait_event`, `sleep`) and the re-check of every
//! [`WaitSpec`]. A check reads state, not just the event that woke it: a task that already
//! ended, a card already in its column. An event wait matches the event the engine passes;
//! without one (the tick after a restart) it scans once from the wait's positions.
//!
//! Group waits answer in the order the script listed its operands. A check that knows the
//! waiting call reads that order from its `of`; without it, tasks come before runs (the
//! order `WaitSpec::Group` keeps them in).
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::args::decode;
use super::board::Boards;
use super::inbox::Inbox;
use super::refs::Waitable;
use super::{board, deadline, inbox, runs, tasks, worktrees};
use crate::application::Application;
use crate::config::BoardAccess;
use crate::flows::api::call::Call;
use crate::flows::api::decl::TriggerSpec;
use crate::flows::api::values;
use crate::flows::events::{EventKind, EventSource, Outbox, WorkspaceEvent};
use crate::flows::exec::{Checked, ChildRuns, Executed, RunContext};
use crate::flows::store::{Outcome, WaitSpec};

/// Events read per page while a check looks for a match after a wait's position.
const PAGE: usize = 256;

pub(super) async fn execute<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    call: &Call,
) -> Result<Executed> {
    match call.name.as_str() {
        "wait_any" | "wait_all" => group(app, runs, ctx, call).await,
        "wait_event" => wait_event(app, ctx, call).await,
        "sleep" => sleep(ctx, call),
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

// ── Groups ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct GroupArgs {
    of: Json,
    #[serde(default)]
    timeout: Option<String>,
}

async fn group<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    call: &Call,
) -> Result<Executed> {
    let args: GroupArgs = decode(call)?;
    let members = Waitable::list(&args.of)?;
    if members.is_empty() {
        bail!("{} needs a task, worker or run", call.name);
    }
    let all = call.name == "wait_all";
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    if let Checked::Ready(outcome) = settle(app, runs, ctx, &members, all).await? {
        return Ok(Executed::Done(outcome));
    }
    let mut tasks = Vec::new();
    let mut child_runs = Vec::new();
    for member in members {
        match member {
            Waitable::Task(id) | Waitable::Worker(id) => tasks.push(id),
            Waitable::Run(id) => child_runs.push(id),
        }
    }
    Ok(Executed::Wait {
        spec: WaitSpec::Group {
            all,
            tasks,
            runs: child_runs,
        },
        deadline_ms: deadline,
        effect: Json::Null,
    })
}

/// A member's final value (`Task` for tasks and workers, `RunOutcome` for runs), None
/// while it is open. A member that no longer exists ends the wait with an error.
async fn member<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    member: &Waitable,
) -> Result<Option<Json>> {
    match member {
        Waitable::Task(id) | Waitable::Worker(id) => tasks::group_member(app, ctx, id).await,
        Waitable::Run(id) => match runs::ended(runs, id).await {
            None => Ok(None),
            Some(Outcome::Value(value)) => Ok(Some(value)),
            Some(Outcome::Error(error)) => Err(anyhow!(error)),
        },
    }
}

/// `wait_any`: the first ended member as `struct(index, value)`; `wait_all`: every value
/// in order once all ended.
async fn settle<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    members: &[Waitable],
    all: bool,
) -> Result<Checked> {
    let mut values = Vec::with_capacity(members.len());
    for (index, waitable) in members.iter().enumerate() {
        let value = match member(app, runs, ctx, waitable).await {
            Ok(value) => value,
            Err(error) => return Ok(Checked::Ready(Outcome::Error(format!("{error:#}")))),
        };
        match (value, all) {
            (Some(value), false) => {
                return Ok(Checked::Ready(Outcome::Value(
                    json!({"index": index, "value": value}),
                )));
            }
            (Some(value), true) => values.push(value),
            (None, true) => return Ok(Checked::Pending),
            (None, false) => {}
        }
    }
    Ok(if all {
        Checked::Ready(Outcome::Value(Json::Array(values)))
    } else {
        Checked::Pending
    })
}

// ── Events ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct EventArgs {
    trigger: TriggerSpec,
    #[serde(default)]
    timeout: Option<String>,
}

/// Waits for the next matching event of the run's project: one appended after now.
async fn wait_event(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: EventArgs = decode(call)?;
    if !matches!(args.trigger, TriggerSpec::Event { .. }) {
        bail!("wait_event takes an event trigger (card.moved(), task.finished(), ...)");
    }
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let events = Arc::clone(&app.services.flow_events.workspace);
    let board = Arc::clone(&app.services.flow_events.board);
    let (after_workspace, after_board) =
        tokio::task::spawn_blocking(move || anyhow::Ok((events.last_seq()?, board.last_seq()?)))
            .await??;
    Ok(Executed::Wait {
        spec: WaitSpec::Event {
            trigger: args.trigger,
            after_board,
            after_workspace,
        },
        deadline_ms: deadline,
        effect: Json::Null,
    })
}

/// Whether `event` satisfies an event wait of the run's project.
fn wanted(
    ctx: &RunContext,
    trigger: &TriggerSpec,
    after_board: i64,
    after_workspace: i64,
    event: &WorkspaceEvent,
) -> bool {
    let after = match event.outbox {
        Outbox::Board => after_board,
        Outbox::Workspace => after_workspace,
    };
    event.seq > after
        && event.project == ctx.project
        && crate::flows::filter::matches(trigger, event)
}

/// The first matching event after the wait's positions, reading both outboxes.
async fn first_match(
    app: &Application,
    ctx: &RunContext,
    trigger: &TriggerSpec,
    after_board: i64,
    after_workspace: i64,
) -> Result<Option<WorkspaceEvent>> {
    let sources: [(Arc<dyn EventSource>, i64); 2] = [
        (app.services.flow_events.board.clone(), after_board),
        (app.services.flow_events.workspace.clone(), after_workspace),
    ];
    for (source, after) in sources {
        let (ctx, trigger) = (ctx.clone(), trigger.clone());
        let found = tokio::task::spawn_blocking(move || {
            let mut position = after;
            loop {
                let page = source.read_after(position, PAGE)?;
                let Some(last) = page.last() else {
                    return anyhow::Ok(None);
                };
                position = last.seq;
                if let Some(event) = page
                    .into_iter()
                    .find(|event| wanted(&ctx, &trigger, after_board, after_workspace, event))
                {
                    return Ok(Some(event));
                }
            }
        })
        .await??;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

/// A workspace event as a flow reads it, its subjects read now (a removed subject keeps
/// what the event named). The run's read scope applies as it does to `card.get` and
/// `task.get`: a card event shows its card and details only when the run may read that
/// board, and a task the run may not read stays a bare ID.
pub(crate) async fn event_value(
    app: &Application,
    ctx: &RunContext,
    event: &WorkspaceEvent,
) -> Result<values::Event> {
    let card = card_of(&event.kind);
    let sees_card = card.is_none_or(|card| {
        ctx.permissions.board_access >= BoardAccess::Read
            && ctx.permissions.sees_board(&card.board, Some(&ctx.project))
    });
    let mut value = values::Event {
        seq: event.seq,
        source: match event.outbox {
            Outbox::Board => "board",
            Outbox::Workspace => "workspace",
        }
        .to_owned(),
        kind: event.kind.name().to_owned(),
        project: event.project.clone(),
        actor: event.actor.label(),
        details: if sees_card {
            serde_json::to_value(&event.kind)?
        } else {
            Json::Object(serde_json::Map::new())
        },
        ..values::Event::default()
    };
    if let Some(card) = card.filter(|_| sees_card) {
        let read = match Boards::open(app, ctx, BoardAccess::Read).await {
            Ok(boards) => boards
                .cards(app, std::slice::from_ref(&card.id))
                .await
                .ok()
                .map(|mut places| places.remove(0).value()),
            Err(_) => None,
        };
        value.card = Some(read.unwrap_or_else(|| values::Card {
            id: card.id.clone(),
            key: card.key.clone(),
            project: card.board.clone(),
            ..values::Card::default()
        }));
    }
    match &event.kind {
        EventKind::TaskSent { task, .. }
        | EventKind::TaskStatus { task, .. }
        | EventKind::TaskFinished { task, .. }
        | EventKind::TaskRemoved { task } => {
            let found = app.sessions.task_store().task_any_async(task).await?;
            value.task = Some(match found.filter(|found| tasks::readable(ctx, found)) {
                Some(found) => tasks::value_of(app, &found, found.hold_gate).await,
                None => values::Task {
                    id: task.clone(),
                    ..values::Task::default()
                },
            });
        }
        EventKind::WorktreeCreated { worktree, name }
        | EventKind::WorktreeRemoved { worktree, name } => {
            value.worktree = Some(values::Worktree {
                id: worktree.clone(),
                name: name.clone(),
                project: event.project.clone(),
                ..values::Worktree::default()
            });
        }
        EventKind::WorktreeLanded { worktree, tip, .. }
        | EventKind::WorktreeRebased {
            worktree,
            head: tip,
            ..
        } => {
            value.worktree = Some(values::Worktree {
                id: worktree.clone(),
                project: event.project.clone(),
                head: tip.clone(),
                ..values::Worktree::default()
            });
        }
        EventKind::CheckFinished {
            run,
            worktree,
            passed,
            ..
        } => {
            value.check = Some(values::CheckResult {
                passed: *passed,
                runs: vec![run.clone()],
                ..values::CheckResult::default()
            });
            value.worktree = Some(values::Worktree {
                id: worktree.clone(),
                project: event.project.clone(),
                ..values::Worktree::default()
            });
        }
        _ => {}
    }
    Ok(value)
}

fn card_of(kind: &EventKind) -> Option<&crate::flows::events::CardRef> {
    match kind {
        EventKind::CardCreated { card, .. }
        | EventKind::CardMoved { card, .. }
        | EventKind::CardAssigned { card, .. }
        | EventKind::CardLabeled { card, .. }
        | EventKind::CardCommented { card, .. }
        | EventKind::CardChecked { card, .. }
        | EventKind::CardLinked { card, .. }
        | EventKind::CardUpdated { card, .. }
        | EventKind::CardArchived { card, .. }
        | EventKind::CardRemoved { card } => Some(card),
        _ => None,
    }
}

#[derive(Deserialize)]
struct SleepArgs {
    duration: String,
}

/// Parks until the deadline; the engine ends it there.
fn sleep(ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: SleepArgs = decode(call)?;
    let until = deadline(ctx, Some(&args.duration))?;
    Ok(Executed::Wait {
        spec: WaitSpec::Sleep,
        deadline_ms: until,
        effect: Json::Null,
    })
}

// ── Re-checks ──────────────────────────────────────────────────────────

/// Re-checks `spec`. `call` is the waiting call when the caller knows it; it shapes task
/// and run results and orders group results.
pub(super) async fn check<R: ChildRuns, I: Inbox>(
    app: &Application,
    runs: &R,
    inbox: &I,
    ctx: &RunContext,
    call: Option<&Call>,
    spec: &WaitSpec,
    event: Option<&WorkspaceEvent>,
) -> Result<Checked> {
    match spec {
        WaitSpec::Task { task, gated } => tasks::check(app, call, task, *gated).await,
        WaitSpec::Group {
            all,
            tasks,
            runs: children,
        } => {
            let members = match call.map(GroupArgs::members) {
                Some(Ok(members)) => members,
                _ => tasks
                    .iter()
                    .cloned()
                    .map(Waitable::Task)
                    .chain(children.iter().cloned().map(Waitable::Run))
                    .collect(),
            };
            settle(app, runs, ctx, &members, *all).await
        }
        WaitSpec::Check { runs: ids } => worktrees::check_runs(app, ids).await,
        WaitSpec::Decision { decision } => inbox::check(inbox, decision).await,
        WaitSpec::CardColumn { cards, column } => {
            board::check_column(app, ctx, cards, column).await
        }
        WaitSpec::Event {
            trigger,
            after_board,
            after_workspace,
        } => {
            // The engine passes the event that woke the wait; only the tick after a
            // restart comes without one, and then one catch-up scan from the wait's
            // positions finds what was appended while the engine was down.
            let found = match event {
                Some(event) => wanted(ctx, trigger, *after_board, *after_workspace, event)
                    .then(|| event.clone()),
                None => first_match(app, ctx, trigger, *after_board, *after_workspace).await?,
            };
            match found {
                Some(event) => {
                    let value = event_value(app, ctx, &event).await?;
                    Ok(Checked::Ready(Outcome::Value(serde_json::to_value(value)?)))
                }
                None => Ok(Checked::Pending),
            }
        }
        WaitSpec::Run { run } => Ok(runs::check(runs, call, run).await),
        // Only the deadline ends a sleep; the engine records it.
        WaitSpec::Sleep => Ok(Checked::Pending),
    }
}

impl GroupArgs {
    fn members(call: &Call) -> Result<Vec<Waitable>> {
        let args: Self = decode(call)?;
        Waitable::list(&args.of)
    }
}

#[cfg(test)]
#[path = "waits_tests.rs"]
mod tests;
