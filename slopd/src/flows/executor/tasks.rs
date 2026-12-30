//! `task.*` and `worker.*`: tasks the run sends, follows up on, cancels and waits for, and
//! workers it spawns. The run is a task participant under its label (`flow:NAME#RUN`, also
//! its identity) and the parent of its workers. Recipients are bounded like an agent
//! caller's: the run's own workers, or agents its `followup` scope reaches.
//!
//! `wait=True` holds the task to the recipient project's finish gate
//! (`TaskOptions::hold_gate`; a follow-up holds before it delivers) and parks on a task wait.
//! Every read of a held task (`get`, `.wait()`, groups, events) says `ok` only for a done task
//! whose gate passed, or any done task when the gate's project has no checks; an unheld task
//! is `ok` when done. A `wait=True` call resumes on any end: a task that did not pass
//! (failed, cancelled, checks exhausted or skipped) is a value with `ok` false, never an
//! error. Reads keep to the run's read scope (`readable`).
use std::collections::HashSet;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use super::args::decode;
use super::board::Boards;
use super::refs::{AgentRef, Subject};
use super::waits::Member;
use super::{deadline, done, dry, nothing, project, require};
use crate::application::Application;
use crate::application::workers::{RunCaller, WorkerCheckout, WorkerRequest, Workers};
use crate::config::{BoardAccess, SessionCfg};
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Checked, Executed, RunContext};
use crate::flows::store::{Outcome, WaitSpec};
use crate::shared::wire;
use crate::tasks::result::{declaration_from_json, fields_json};
use crate::tasks::{Participant, Status, Task, TaskOptions, TaskProjects, Writer};

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "task.send" => send(app, ctx, call).await,
        "task.followup" => Box::pin(followup(app, ctx, call)).await,
        "task.cancel" => cancel(app, ctx, call).await,
        "task.get" => get(app, ctx, call).await,
        "task.wait" | "worker.result" => wait(app, ctx, call).await,
        "worker.spawn" => spawn(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

// ── Values ─────────────────────────────────────────────────────────────

/// A task as a flow reads it. `gated`: `ok` also needs the gate to have passed. A recorded
/// gate verdict is final, whatever the configuration says now; without a record (the
/// recipient's project did not gate the finish), `has_checks` decides. Fields show once the
/// task is done.
pub(super) fn task_value(task: &Task, gated: bool, has_checks: bool) -> values::Task {
    let done = task.status == Status::Done;
    let passed = match &task.gate {
        Some(gate) => gate.passed,
        None => !has_checks,
    };
    let ok = done && (!gated || passed);
    values::Task {
        id: task.id.clone(),
        status: task.status.name().to_owned(),
        sender: task.from.clone(),
        recipient: task.to.clone(),
        note: task.note.clone(),
        fields: task
            .fields
            .as_ref()
            .filter(|_| done)
            .map_or_else(|| Json::Object(Map::new()), fields_json),
        ok,
        error: if ok {
            String::new()
        } else {
            one_line(&not_ok(task))
        },
    }
}

/// `text` on one line: its lines trimmed and joined by single spaces, blank ones dropped.
fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why a task is not `ok` (one line once [`one_line`] flattens a multiline skip reason).
/// A failure states its reason: where the gate recorded one (checks that could not start, a
/// worker that exited while they failed), the gate's verdict follows the worker's own note
/// in the task's note, and that verdict wins over the note.
fn not_ok(task: &Task) -> String {
    match (task.status, &task.gate) {
        // A failure the gate recorded states the gate's reason. The note is only for a
        // failure without one: it may carry the worker's kept result, and a restore after an
        // untaken follow-up rewrites it.
        (Status::Failed, Some(gate)) if !gate.reason.is_empty() => {
            format!("failed: {}", gate.reason)
        }
        (Status::Failed, _) => task
            .note
            .as_deref()
            .and_then(|note| note.lines().map(str::trim).find(|line| !line.is_empty()))
            .map_or_else(|| "failed".to_owned(), |note| format!("failed: {note}")),
        (Status::Canceled, _) => "cancelled".to_owned(),
        (Status::Done, Some(gate)) if !gate.skipped.is_empty() => {
            format!("gate skipped: {}", gate.skipped)
        }
        // `attempts` counts the rounds handed back; the final failed round is one more,
        // as the finish gate's verdict counts it.
        (Status::Done, Some(gate)) => {
            let rounds = gate.attempts.saturating_add(1);
            format!(
                "checks failed after {rounds} attempt{}",
                if rounds == 1 { "" } else { "s" }
            )
        }
        (Status::Done, None) => "checks did not pass".to_owned(),
        (status, _) => format!("not finished: {}", status.name()),
    }
}

/// The run as a task participant: its label is its identity.
fn participant(ctx: &RunContext) -> Participant {
    let label = ctx.actor.label();
    Participant {
        name: label.clone(),
        identity: label,
    }
}

async fn task(app: &Application, id: &str) -> Result<Task> {
    app.sessions
        .task_store()
        .task_any_async(id)
        .await?
        .ok_or_else(|| anyhow!("no task {id}"))
}

/// Whether the run may read `task`: one it sent or received, or one of its project.
pub(super) fn readable(ctx: &RunContext, task: &Task) -> bool {
    let label = ctx.actor.label();
    task.from_id == label
        || task.to_id == label
        || (!task.project_id.is_empty() && task.project_id == ctx.project)
}

/// Whether `task`'s finish gate has checks to run: those of the project the gate ran in,
/// else of the recipient's project (as `finish_gate` picks it), not the run's. A recipient
/// without a project (the host, a removed session) has none.
async fn gate_checks(app: &Application, task: &Task) -> bool {
    let gate_project = task
        .gate
        .as_ref()
        .map(|gate| gate.project_id.clone())
        .filter(|id| !id.is_empty());
    let recipient_project = match gate_project {
        Some(_) => None,
        None => app
            .sessions
            .session_cfg_by_identity(&task.to_id)
            .await
            .map(|session| session.project),
    };
    let config = app.config_authority.read_config().await;
    let project = match (&gate_project, &recipient_project) {
        (Some(id), _) => config.projects.iter().find(|project| project.id == *id),
        (None, Some(name)) => config.project(name),
        (None, None) => None,
    };
    project.is_some_and(|project| !project.checks.is_empty())
}

/// [`task_value`] with the gate's checks read for `task`.
pub(super) async fn value_of(app: &Application, task: &Task, gated: bool) -> values::Task {
    task_value(task, gated, gate_checks(app, task).await)
}

// ── Recipients ─────────────────────────────────────────────────────────

/// Whether the run may direct work at `session`, whose project ID is `session_project`: its
/// own worker, or an agent its `followup` scope reaches (the permission an agent
/// caller needs for another's session). The run's project is its stable ID, never a name
/// looked up again, so renaming a project or reusing its name moves no authorization.
fn reaches(
    ctx: &RunContext,
    session: &SessionCfg,
    session_project: &str,
    permission: &str,
) -> Result<()> {
    let own = session.worker && session.parent_id == ctx.actor.label();
    let same_project = !session_project.is_empty() && session_project == ctx.project;
    let scope = match permission {
        "cancel" => ctx.permissions.cancel,
        "terminal" => ctx.permissions.terminal,
        "lifecycle" => ctx.permissions.lifecycle,
        _ => ctx.permissions.followup,
    };
    require(scope.allows(own, same_project), permission)
}

/// `reaches`, resolving the session's project name to its ID in the configuration read
/// now (the run's project must still exist); answers that ID, empty for no project.
pub(super) async fn reaches_session(
    app: &Application,
    ctx: &RunContext,
    session: &SessionCfg,
    permission: &str,
) -> Result<String> {
    let config = app.config_authority.read_config().await.clone();
    if !config
        .projects
        .iter()
        .any(|project| project.id == ctx.project)
    {
        bail!("the run's project {} no longer exists", ctx.project);
    }
    let session_project = config
        .project(&session.project)
        .map(|project| project.id.clone())
        .unwrap_or_default();
    reaches(ctx, session, &session_project, permission)?;
    Ok(session_project)
}

/// An agent's session by stable identity (when known), else by name.
pub(super) async fn session(app: &Application, agent: &AgentRef) -> Result<Option<SessionCfg>> {
    Ok(match agent {
        AgentRef::Host => None,
        AgentRef::Agent { id: Some(id), name } => {
            match app.sessions.session_cfg_by_identity(id).await {
                Some(session) => Some(session),
                None => bail!("agent {name} no longer exists"),
            }
        }
        AgentRef::Agent { id: None, name } => Some(
            app.sessions
                .session_cfg(name)
                .await
                .ok_or_else(|| anyhow!("no agent {name}"))?,
        ),
    })
}

/// The recipient `to` names, after `run reassign`'s override: it replaces an agent given by
/// value (the run's `agent` input is one), never `host` or a name string.
/// A task recipient the run was authorized to reach.
struct Recipient {
    participant: Participant,
    /// The project ID the agent was in when it was authorized (empty: in none); `None` for
    /// the host.
    project: Option<String>,
}

/// Authorizes under the session boundary, so no rename, name reuse or move lands between
/// reading the session and resolving its project.
async fn recipient(app: &Application, ctx: &RunContext, to: &Json) -> Result<Recipient> {
    let agent = match &ctx.agent_override {
        Some(replacement) if AgentRef::by_value(to) => AgentRef::parse(replacement)?,
        _ => AgentRef::parse(to)?,
    };
    let (app, ctx) = (app.clone(), ctx.clone());
    app.sessions
        .clone()
        .owned_session_read_operation(async move {
            let Some(session) = session(&app, &agent).await? else {
                return Ok(Recipient {
                    participant: Participant {
                        name: crate::tasks::HOST.to_owned(),
                        identity: crate::tasks::HOST.to_owned(),
                    },
                    project: None,
                });
            };
            let in_project = reaches_session(&app, &ctx, &session, "followup").await?;
            if session.state_id.is_empty() {
                bail!("agent {} has no stable identity", session.name);
            }
            Ok(Recipient {
                participant: Participant {
                    name: session.name,
                    identity: session.state_id,
                },
                project: Some(in_project),
            })
        })
        .await
}

/// Sends the task under the session boundary, held through its commit, so no agent moves
/// in between: the recipient must still be in the project it was authorized in. One that
/// moved since (while cards were looked up) is refused as out of reach, with no task and no
/// event. The task is in that project, otherwise the run's.
async fn create(
    app: &Application,
    ctx: &RunContext,
    to: Recipient,
    text: String,
    mut options: TaskOptions,
) -> Result<Task> {
    let sessions = app.sessions.clone();
    let sender = participant(ctx);
    options.projects.sender.clone_from(&ctx.project);
    app.sessions
        .owned_session_read_operation(async move {
            if let Some(authorized) = &to.project {
                let now = sessions.participant_project(&to.participant.identity).await;
                require(now.as_ref() == Some(authorized), "followup")?;
                options.projects.recipient.clone_from(authorized);
            }
            sessions
                .create_task_with(sender, to.participant, text, None, options)
                .await
        })
        .await
}

/// The cards a task is linked to: given cards, and the cards linking a given worktree.
/// Tasks and runs have no board link to a task; they are refused.
async fn link_cards(
    app: &Application,
    ctx: &RunContext,
    link: &Json,
) -> Result<Option<(Boards, Vec<String>)>> {
    let subjects = Subject::list(link)?;
    if subjects.is_empty() {
        return Ok(None);
    }
    let boards = Boards::open(app, ctx, BoardAccess::Write).await?;
    let mut cards: Vec<String> = Vec::new();
    for subject in subjects {
        match subject {
            Subject::Card(card) => {
                cards.extend(
                    boards
                        .cards(app, &[card])
                        .await?
                        .iter()
                        .map(|place| place.value().id),
                );
            }
            Subject::Worktree(id) => {
                let linking = boards.linking(app, ctx, "worktree", &id).await?;
                cards.extend(linking.iter().map(|place| place.value().id));
            }
            Subject::Task(_) | Subject::Run(_) => {
                bail!("a task links to cards or worktrees, not to tasks or runs")
            }
        }
    }
    // A worktree's cards may include one also given: each card is linked once.
    let mut seen = HashSet::new();
    cards.retain(|card| seen.insert(card.clone()));
    Ok(Some((boards, cards)))
}

// ── Calls ──────────────────────────────────────────────────────────────

/// The checks a task or worker write makes before its effect, for a dry run to fail where
/// the real call would. Placeholders a dry run made earlier (tasks, agents) pass.
pub(super) async fn authorize(app: &Application, ctx: &RunContext, call: &Call) -> Result<()> {
    let placeholder = |key: &str| {
        call.args
            .get(key)
            .and_then(Json::as_str)
            .is_some_and(dry::is_placeholder)
    };
    match call.name.as_str() {
        "task.send" => {
            let args: SendArgs = decode(call)?;
            let to_placeholder = args
                .to
                .get("id")
                .and_then(Json::as_str)
                .is_some_and(dry::is_placeholder);
            if !to_placeholder {
                recipient(app, ctx, &args.to).await?;
            }
            if !Subject::list(&args.link)?.is_empty() {
                Boards::open(app, ctx, BoardAccess::Write).await?;
            }
        }
        "task.followup" if !placeholder("task") => {
            let args: FollowupArgs = decode(call)?;
            followable(app, ctx, &args.task).await?;
        }
        "task.cancel" if !placeholder("task") => {
            let args: TaskArgs = decode(call)?;
            cancellable(app, ctx, &args.task).await?;
        }
        "worker.spawn" => {
            decode::<SpawnArgs>(call)?;
            require(ctx.permissions.spawn.allowed(), "spawn")?;
        }
        _ => {}
    }
    Ok(())
}

#[derive(Deserialize)]
struct SendArgs {
    to: Json,
    text: String,
    #[serde(default)]
    link: Json,
    #[serde(default)]
    result: Json,
    #[serde(default)]
    wait: bool,
    #[serde(default)]
    timeout: Option<String>,
}

async fn send(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: SendArgs = decode(call)?;
    // Validate everything before the task exists, so a refusal sends nothing.
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let result = match &args.result {
        Json::Null => Vec::new(),
        declared => declaration_from_json(declared)?,
    };
    let to = recipient(app, ctx, &args.to).await?;
    let linked = link_cards(app, ctx, &args.link).await?;
    let options = TaskOptions {
        result,
        hold_gate: args.wait,
        ..TaskOptions::default()
    };
    let task = create(app, ctx, to, args.text, options).await?;
    if let Some((boards, cards)) = linked {
        boards.link_task(app, ctx, &cards, &task.id).await?;
    }
    let value = value_of(app, &task, args.wait).await;
    if !args.wait {
        return done(value);
    }
    Ok(Executed::Wait {
        spec: WaitSpec::Task {
            task: task.id.clone(),
            gated: true,
        },
        deadline_ms: deadline,
        effect: serde_json::to_value(value)?,
    })
}

#[derive(Deserialize)]
struct FollowupArgs {
    task: String,
    text: String,
    #[serde(default)]
    wait: bool,
    #[serde(default)]
    timeout: Option<String>,
}

/// A task the run may follow up on: one it sent, whose live recipient its `followup` scope
/// reaches.
async fn followable(app: &Application, ctx: &RunContext, id: &str) -> Result<Task> {
    let task = task(app, id).await?;
    if task.from_id != ctx.actor.label() {
        bail!(
            "a run follows up only on tasks it sent; task {} is not one",
            task.id
        );
    }
    let recipient = app
        .sessions
        .views()
        .await
        .into_iter()
        .find(|view| view.launch.state_id == task.to_id)
        .ok_or_else(|| anyhow!("the recipient of task {} no longer exists", task.id))?;
    let session = app
        .sessions
        .session_cfg(&recipient.name)
        .await
        .ok_or_else(|| anyhow!("the recipient of task {} no longer exists", task.id))?;
    reaches_session(app, ctx, &session, "followup").await?;
    Ok(task)
}

/// Follows up on a task the run sent, reopening it when finished (before the delivery
/// returns), so the next wait does not see the previous result.
async fn followup(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: FollowupArgs = decode(call)?;
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let label = ctx.actor.label();
    followable(app, ctx, &args.task).await?;
    // `wait=True` holds the task before the reopen and the delivery: a recipient finishing
    // right after the text arrives is then already gated. A failed delivery leaves the hold,
    // which only gates the sender's own task more.
    if args.wait {
        let by = Writer::from(&participant(ctx));
        let id = args.task.clone();
        app.sessions
            .task_store()
            .run(move |tasks| tasks.hold_gate(&id, by))
            .await?;
    }
    // Root delivery under the run's name: the checks above are the run's authority, and the
    // run sent the task, as a reopen needs.
    crate::application::worker_tasks::followup(
        app,
        &crate::credentials::Cap::Root,
        Some(app.config_authority.root_generation()),
        Some(label),
        args.task.clone(),
        args.text,
    )
    .await
    .map_err(|error| anyhow!("{}", error.message))?;
    let task = self::task(app, &args.task).await?;
    let value = value_of(app, &task, args.wait || task.hold_gate).await;
    if !args.wait {
        return done(value);
    }
    Ok(Executed::Wait {
        spec: WaitSpec::Task {
            task: task.id.clone(),
            gated: true,
        },
        deadline_ms: deadline,
        effect: serde_json::to_value(value)?,
    })
}

#[derive(Deserialize)]
struct TaskArgs {
    task: String,
    #[serde(default)]
    timeout: Option<String>,
}

/// A task the run may cancel: its recipient within the `cancel` scope, or one the run sent
/// to the host.
async fn cancellable(app: &Application, ctx: &RunContext, id: &str) -> Result<Task> {
    let task = task(app, id).await?;
    if !(task.from_id == ctx.actor.label() && task.to_id == crate::tasks::HOST) {
        let session = app
            .sessions
            .session_cfg_by_identity(&task.to_id)
            .await
            .ok_or_else(|| anyhow!("the run may not cancel task {}", task.id))?;
        reaches_session(app, ctx, &session, "cancel").await?;
    }
    Ok(task)
}

/// Cancels a task whose recipient the run's `cancel` scope reaches (as an agent caller
/// supervises its workers), or a task the run sent to the host.
async fn cancel(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: TaskArgs = decode(call)?;
    let task = cancellable(app, ctx, &args.task).await?;
    let label = ctx.actor.label();
    let by = Writer::from(&participant(ctx));
    let ids = vec![task.id.clone()];
    let result = app
        .sessions
        .task_store()
        .run(move |tasks| tasks.cancel_supervised(&label, by, &ids, false, &ids))
        .await?;
    if let Some(failure) = result.failed.first() {
        bail!("{}", failure.error);
    }
    nothing()
}

async fn get(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: TaskArgs = decode(call)?;
    let task = task(app, &args.task).await?;
    if !readable(ctx, &task) {
        bail!("no task {}", args.task);
    }
    done(value_of(app, &task, task.hold_gate).await)
}

/// `task.wait` (a task's or a worker's `.wait()`) and `worker.result`: at once when the task
/// already ended, else a plain task wait.
async fn wait(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: TaskArgs = decode(call)?;
    if dry::is_placeholder(&args.task) {
        return Ok(Executed::Done(ended(call, &args.task)?));
    }
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let task = task(app, &args.task).await?;
    if !readable(ctx, &task) {
        bail!("no task {}", args.task);
    }
    if task.status.is_terminal() {
        return Ok(Executed::Done(
            shape(app, call, &task, task.hold_gate, None).await?,
        ));
    }
    Ok(Executed::Wait {
        spec: WaitSpec::Task {
            task: task.id.clone(),
            gated: false,
        },
        deadline_ms: deadline,
        effect: Json::Null,
    })
}

#[derive(Deserialize)]
struct SpawnArgs {
    template: String,
    task: String,
    #[serde(default)]
    worktree: Option<String>,
    #[serde(default)]
    one_shot: bool,
    #[serde(default)]
    result: Json,
    #[serde(default)]
    wait: bool,
    #[serde(default)]
    timeout: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

async fn spawn(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: SpawnArgs = decode(call)?;
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    let result = match &args.result {
        Json::Null => Vec::new(),
        declared => declaration_from_json(declared)?,
    };
    let project = project(app, ctx).await?;
    let worktree = args.worktree.unwrap_or_default();
    dry::worktree(&worktree)?;
    let run = RunCaller {
        label: ctx.actor.label(),
        project: project.name.clone(),
        project_id: project.id.clone(),
        flow: ctx.flow.clone(),
        limits: ctx.limits.clone(),
        permissions: ctx.permissions.clone(),
    };
    let request = WorkerRequest {
        name: args.name.unwrap_or_default(),
        caller: run.label.clone(),
        project: project.name.clone(),
        template: args.template.clone(),
        body: args.task,
        durable: !args.one_shot,
        checkout: WorkerCheckout::Existing(worktree),
        options: TaskOptions {
            result,
            hold_gate: args.wait,
            card_text: None,
            raw: false,
            projects: TaskProjects {
                sender: ctx.project.clone(),
                ..TaskProjects::default()
            },
        },
        run: Some(run),
    };
    let spawned = Workers::new(app)
        .spawn(request, None, || async { Ok(()) })
        .await?;
    let agent = app
        .sessions
        .session_cfg(&spawned.session)
        .await
        .map(|session| session.state_id)
        .unwrap_or_default();
    let worker = values::Worker {
        agent: values::Agent {
            id: agent,
            name: spawned.session.clone(),
            template: Some(args.template),
        },
        task: task_value(&spawned.task, args.wait, !project.checks.is_empty()),
    };
    if !args.wait {
        return done(worker);
    }
    Ok(Executed::Wait {
        spec: WaitSpec::Task {
            task: spawned.task.id.clone(),
            gated: true,
        },
        deadline_ms: deadline,
        effect: serde_json::to_value(worker)?,
    })
}

// ── Waits ──────────────────────────────────────────────────────────────

/// The waiting call's result for an ended task: a `Worker` for `worker.spawn`, the fields
/// for `worker.result` (an error unless done), else the `Task`. `timeout` is the error of one
/// that is still open.
async fn shape(
    app: &Application,
    call: &Call,
    task: &Task,
    gated: bool,
    timeout: Option<&str>,
) -> Result<Outcome> {
    let mut value = value_of(app, task, gated).await;
    if let Some(error) = timeout {
        error.clone_into(&mut value.error);
    }
    Ok(match call.name.as_str() {
        "worker.result" if task.status == Status::Done => Outcome::Value(value.fields),
        "worker.result" => Outcome::Error(format!(
            "worker task {} ended {}{}",
            task.id,
            task.status.name(),
            task.note
                .as_deref()
                .map(|note| format!(": {note}"))
                .unwrap_or_default()
        )),
        "worker.spawn" => {
            let agent = app.sessions.session_cfg_by_identity(&task.to_id).await;
            let template = call
                .args
                .get("template")
                .and_then(Json::as_str)
                .map(str::to_owned);
            let worker = values::Worker {
                agent: values::Agent {
                    id: task.to_id.clone(),
                    name: agent.map_or_else(|| task.to.clone(), |agent| agent.name),
                    template,
                },
                task: value,
            };
            Outcome::Value(serde_json::to_value(worker)?)
        }
        _ => Outcome::Value(serde_json::to_value(value)?),
    })
}

/// A gated wait's task that no longer exists: not ok, `task gone`, in the call's shape (a
/// `Worker` for `worker.spawn`, its agent found by the task it was given while it remains).
async fn gone(app: &Application, call: &Call, id: &str) -> Result<Outcome> {
    let task = values::Task {
        id: id.to_owned(),
        fields: Json::Object(Map::new()),
        error: "task gone".to_owned(),
        ..values::Task::default()
    };
    if call.name != "worker.spawn" {
        return Ok(Outcome::Value(serde_json::to_value(task)?));
    }
    let agent = app
        .config_authority
        .read_config()
        .await
        .sessions
        .iter()
        .find(|session| session.task_id == id)
        .map(|session| (session.state_id.clone(), session.name.clone()));
    let (agent_id, name) = agent.unwrap_or_default();
    let worker = values::Worker {
        agent: values::Agent {
            id: agent_id,
            name,
            template: call
                .args
                .get("template")
                .and_then(Json::as_str)
                .map(str::to_owned),
        },
        task,
    };
    Ok(Outcome::Value(serde_json::to_value(worker)?))
}

/// A placeholder task as its satisfied wait answers.
fn ended(call: &Call, id: &str) -> Result<Outcome> {
    let task = dry::finished(id).ok_or_else(|| anyhow!("no task {id}"))?;
    Ok(match call.name.as_str() {
        "worker.result" => Outcome::Value(task.fields),
        "worker.spawn" => Outcome::Value(serde_json::to_value(values::Worker {
            agent: values::Agent {
                id: id.to_owned(),
                ..values::Agent::default()
            },
            task,
        })?),
        _ => Outcome::Value(serde_json::to_value(task)?),
    })
}

/// Re-checks a task wait: pending until the task ends (a held task ends after its gate). Once
/// the wait ran out of time, `timeout` is the error its open task comes back with.
pub(super) async fn check(
    app: &Application,
    call: &Call,
    id: &str,
    gated: bool,
    timeout: Option<&str>,
) -> Result<Checked> {
    if dry::is_placeholder(id) {
        return Ok(Checked::Ready(
            ended(call, id).unwrap_or_else(|error| Outcome::Error(format!("{error:#}"))),
        ));
    }
    let Some(task) = app.sessions.task_store().task_any_async(id).await? else {
        // `wait=True` answers with a value, never an error: a task removed before the wait
        // read it is a task that did not pass. A plain wait keeps its error.
        if gated {
            return Ok(Checked::Ready(gone(app, call, id).await?));
        }
        return Ok(Checked::Ready(Outcome::Error(format!(
            "task {id} no longer exists"
        ))));
    };
    let timeout = timeout.filter(|_| !task.status.is_terminal());
    if !task.status.is_terminal() && timeout.is_none() {
        return Ok(Checked::Pending);
    }
    let gated = gated || task.hold_gate;
    Ok(Checked::Ready(
        shape(app, call, &task, gated, timeout).await?,
    ))
}

/// A task as a group-wait member: its `Task` value once ended, failed when it is gone or
/// the run may not read it. Once the group ran out of time, an open one answers with `timeout`
/// as its error. A failed read is the caller's to retry.
pub(super) async fn group_member(
    app: &Application,
    ctx: &RunContext,
    id: &str,
    timeout: Option<&str>,
) -> Result<Member> {
    if let Some(task) = dry::finished(id) {
        return Ok(Member::Settled(serde_json::to_value(task)?));
    }
    let Some(task) = app
        .sessions
        .task_store()
        .task_any_async(id)
        .await?
        .filter(|task| readable(ctx, task))
    else {
        // One answer for gone and unreadable tasks, as `task.get` gives.
        return Ok(Member::Failed(format!("no task {id}")));
    };
    let mut value = value_of(app, &task, task.hold_gate).await;
    if !task.status.is_terminal() {
        let Some(error) = timeout else {
            return Ok(Member::Open);
        };
        error.clone_into(&mut value.error);
    }
    Ok(Member::Settled(serde_json::to_value(value)?))
}

/// The open tasks the run sent, cancelled (`Executor::cancel`). Agents and worktrees it
/// created stay.
pub(super) async fn cancel_sent(app: &Application, ctx: &RunContext) -> Result<()> {
    let label = ctx.actor.label();
    // The run supervises every task it sent.
    let by = Writer::from(&participant(ctx));
    // Listed and cancelled under one store lock, so no task ends in between.
    let result = app
        .sessions
        .task_store()
        .run(move |tasks| {
            let open: Vec<String> = tasks
                .all()
                .into_iter()
                .filter(|task| task.from_id == label && !task.status.is_terminal())
                .map(|task| task.id)
                .collect();
            cancel_still_open(tasks, &label, by, open)
        })
        .await?;
    match result.failed.first() {
        Some(failure) => bail!("task {}: {}", failure.id, failure.error),
        None => Ok(()),
    }
}

/// Cancels the `listed` tasks that are still open now: one that ended since it was listed
/// keeps its result, and the batch never fails on it.
fn cancel_still_open(
    tasks: &mut crate::tasks::Tasks,
    label: &str,
    by: Writer,
    mut listed: Vec<String>,
) -> Result<crate::tasks::BatchResult> {
    listed.retain(|id| {
        tasks
            .get_any(id)
            .is_some_and(|task| !task.status.is_terminal())
    });
    if listed.is_empty() {
        return Ok(crate::tasks::BatchResult::default());
    }
    tasks.cancel_supervised(label, by, &listed, false, &listed)
}

impl Boards {
    /// Links each card to a task the run sent.
    async fn link_task(
        &self,
        app: &Application,
        ctx: &RunContext,
        cards: &[String],
        task: &str,
    ) -> Result<()> {
        let places = self.cards(app, cards).await?;
        let edits = places
            .iter()
            .map(|place| wire::BoardEdit {
                action: "link".to_owned(),
                kind: "task".to_owned(),
                text: task.to_owned(),
                ..place.card_edit()
            })
            .collect::<Vec<_>>();
        self.apply_all(app, ctx, edits, &mut 0).await
    }
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
