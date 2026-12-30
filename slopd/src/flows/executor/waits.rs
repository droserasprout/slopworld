//! The core waits (`wait_any`, `wait_all`, `wait_event`, `sleep`) and the re-check of every
//! [`WaitSpec`]. A check reads state, not just the event that woke it: a task that already
//! ended, a card already in its column. An event wait matches the event the engine passes;
//! without one (every maintenance tick) it scans the outboxes incrementally (`scans`).
//!
//! Group waits answer in the order the script listed its operands, read from the waiting
//! call's `of`.
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::args::decode;
use super::board::Boards;
use super::refs::Waitable;
use super::scans::{Positions, ScanPositions};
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
    if let Checked::Ready(outcome) = settle(app, runs, ctx, &members, all, None).await? {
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

/// Where one member of a group wait stands.
pub(super) enum Member {
    Open,
    /// Its value: `Task` for tasks and workers, `RunOutcome` for runs. Final, or with the
    /// timeout as its error when the group ran out of time first.
    Settled(Json),
    /// It no longer exists, the run may not read it, or the child run failed: the group
    /// ends with this error.
    Failed(String),
}

/// A member as it stands now, never `Open` with a `timeout`. An `Err` failed to read it and is
/// retried.
async fn member<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    member: &Waitable,
    timeout: Option<&str>,
) -> Result<Member> {
    match member {
        Waitable::Task(id) | Waitable::Worker(id) => {
            tasks::group_member(app, ctx, id, timeout).await
        }
        Waitable::Run(id) => Ok(match runs::ended(runs, ctx, id).await {
            None => match timeout {
                Some(error) => Member::Settled(runs::unfinished(id, error)?),
                None => Member::Open,
            },
            Some(Outcome::Value(value)) => Member::Settled(value),
            Some(Outcome::Error(error)) => Member::Failed(error),
        }),
    }
}

/// `wait_any`: the first ended member as `struct(index, value)`; `wait_all`: every value
/// in order once all ended, or once the group ran out of time (`timeout`, its error).
async fn settle<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    members: &[Waitable],
    all: bool,
    timeout: Option<&str>,
) -> Result<Checked> {
    let mut values = Vec::with_capacity(members.len());
    for (index, waitable) in members.iter().enumerate() {
        match (member(app, runs, ctx, waitable, timeout).await?, all) {
            (Member::Failed(error), _) => return Ok(Checked::Ready(Outcome::Error(error))),
            (Member::Settled(value), false) => {
                return Ok(Checked::Ready(Outcome::Value(
                    json!({"index": index, "value": value}),
                )));
            }
            (Member::Settled(value), true) => values.push(value),
            (Member::Open, true) => return Ok(Checked::Pending),
            (Member::Open, false) => {}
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

/// The first matching event after `from`, reading both outboxes, and how far the scan
/// read (its new positions when nothing matched). `after_*` are the wait's own start.
async fn first_match(
    app: &Application,
    ctx: &RunContext,
    trigger: &TriggerSpec,
    (after_board, after_workspace): (i64, i64),
    from: Positions,
) -> Result<(Option<WorkspaceEvent>, Positions)> {
    let sources: [(Arc<dyn EventSource>, i64); 2] = [
        (app.services.flow_events.board.clone(), from.board),
        (app.services.flow_events.workspace.clone(), from.workspace),
    ];
    let mut reached = [from.board, from.workspace];
    for (slot, (source, after)) in sources.into_iter().enumerate() {
        let (ctx, trigger) = (ctx.clone(), trigger.clone());
        let (found, position) = tokio::task::spawn_blocking(move || {
            let mut position = after;
            loop {
                let page = source.read_after(position, PAGE)?;
                let Some(last) = page.last() else {
                    return anyhow::Ok((None, position));
                };
                position = last.seq;
                if let Some(event) = page
                    .into_iter()
                    .find(|event| wanted(&ctx, &trigger, after_board, after_workspace, event))
                {
                    return Ok((Some(event), position));
                }
            }
        })
        .await??;
        if found.is_some() {
            return Ok((found, from));
        }
        if let Some(reached) = reached.get_mut(slot) {
            *reached = position;
        }
    }
    let [board, workspace] = reached;
    Ok((None, Positions { board, workspace }))
}

/// A workspace event as a flow reads it, its subjects read now (a removed subject keeps
/// what the event named). The run's read scope applies as it does to `card.get` and
/// `task.get`: a card event shows its card and details only when the run may read that
/// board, and a task the run may not read stays a bare ID in both the task and the details.
pub(crate) async fn event_value(
    app: &Application,
    ctx: &RunContext,
    event: &WorkspaceEvent,
) -> Result<values::Event> {
    let card = event.kind.card();
    let sees_card = card.is_none_or(|card| {
        ctx.permissions.board_access >= BoardAccess::Read
            && ctx.permissions.sees_board(&card.board, Some(&ctx.project))
    });
    // A task event's subject, read now when the run may read it; otherwise its details
    // (status, parties) are withheld like the task itself.
    let task = match event.kind.task() {
        Some(id) => {
            let found = app.sessions.task_store().task_any_async(id).await?;
            Some((id, found.filter(|found| tasks::readable(ctx, found))))
        }
        None => None,
    };
    let sees_task = task.as_ref().is_none_or(|(_, found)| found.is_some());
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
        details: match &task {
            _ if !sees_card => Json::Object(serde_json::Map::new()),
            Some((id, _)) if !sees_task => serde_json::json!({ "task": id }),
            _ => serde_json::to_value(&event.kind)?,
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
    if let Some((id, found)) = task {
        value.task = Some(match found {
            Some(found) => tasks::value_of(app, &found, found.hold_gate).await,
            None => values::Task {
                id: id.clone(),
                ..values::Task::default()
            },
        });
    }
    match &event.kind {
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

/// Re-checks `spec`. `call` is the waiting call; it shapes task and run results and orders
/// group results.
pub(super) async fn check<R: ChildRuns>(
    app: &Application,
    runs: &R,
    scans: &ScanPositions,
    ctx: &RunContext,
    call: &Call,
    spec: &WaitSpec,
    event: Option<&WorkspaceEvent>,
) -> Result<Checked> {
    match spec {
        WaitSpec::Task { task, gated } => tasks::check(app, call, task, *gated, None).await,
        WaitSpec::Group {
            all,
            tasks,
            runs: children,
        } => {
            let members = GroupArgs::members(call, tasks, children);
            settle(app, runs, ctx, &members, *all, None).await
        }
        WaitSpec::Check { runs: ids } => worktrees::check_runs(app, ctx, ids).await,
        WaitSpec::Decision { decision } => inbox::check(app, decision).await,
        WaitSpec::CardColumn { cards, column, .. } => {
            board::check_column(app, ctx, cards, column).await
        }
        WaitSpec::Event {
            trigger,
            after_board,
            after_workspace,
        } => {
            // A waking event is checked alone. The tick (no event) scans from where this
            // wait's last scan stopped (after a restart: from the wait's own start), so each
            // event is read once per wait.
            let found = match event {
                Some(event) => wanted(ctx, trigger, *after_board, *after_workspace, event)
                    .then(|| event.clone()),
                None => {
                    let from = scans.start(
                        &ctx.run,
                        ctx.index,
                        Positions {
                            board: *after_board,
                            workspace: *after_workspace,
                        },
                    );
                    let start = (*after_board, *after_workspace);
                    let (found, reached) = first_match(app, ctx, trigger, start, from).await?;
                    if found.is_none() {
                        scans.record(&ctx.run, ctx.index, reached, ctx.now_ms);
                    }
                    found
                }
            };
            match found {
                Some(event) => {
                    scans.forget(&ctx.run, ctx.index);
                    let value = event_value(app, ctx, &event).await?;
                    Ok(Checked::Ready(Outcome::Value(serde_json::to_value(value)?)))
                }
                None => Ok(Checked::Pending),
            }
        }
        WaitSpec::Run { run } => Ok(runs::check(runs, ctx, call, run).await),
        // Only the deadline ends a sleep; the engine records it.
        WaitSpec::Sleep => Ok(Checked::Pending),
    }
}

/// A wait that returns on a timeout ran out of time: its task, or every member of its group,
/// as it stands now. `wait_any` has no value for that, and no other wait takes the option.
pub(super) async fn expire<R: ChildRuns>(
    app: &Application,
    runs: &R,
    ctx: &RunContext,
    call: &Call,
    spec: &WaitSpec,
    error: &str,
) -> Result<Checked> {
    match spec {
        WaitSpec::Task { task, gated } => tasks::check(app, call, task, *gated, Some(error)).await,
        WaitSpec::Group {
            all: true,
            tasks,
            runs: children,
        } => {
            let members = GroupArgs::members(call, tasks, children);
            settle(app, runs, ctx, &members, true, Some(error)).await
        }
        _ => Ok(Checked::Pending),
    }
}

impl GroupArgs {
    /// The members in the call's own order; a call that no longer decodes (it always should)
    /// falls back to the spec's: tasks, then runs.
    fn members(call: &Call, tasks: &[String], runs: &[String]) -> Vec<Waitable> {
        let listed = decode(call).and_then(|args: Self| Waitable::list(&args.of));
        listed.unwrap_or_else(|_| {
            let tasks = tasks.iter().cloned().map(Waitable::Task);
            tasks
                .chain(runs.iter().cloned().map(Waitable::Run))
                .collect()
        })
    }
}

#[cfg(test)]
#[path = "waits_tests.rs"]
mod tests;
