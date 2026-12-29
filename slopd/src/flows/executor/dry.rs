//! Dry runs (`FlowMode::DryRun`): a write touches nothing and answers a placeholder of the
//! type the call returns, carrying what would have happened under `"$dry_run"` (records
//! ignore unknown keys, so the script reads the placeholder as the real type). Placeholder
//! IDs start with [`PREFIX`]; a wait on one is satisfied at once (`waits`).
//!
//! A placeholder task keeps its declared result in its ID (`…:fields=BASE64`), so
//! `worker.result` on it answers a value of each declared field (the first choice, `""`,
//! `0`, `false`) and the script's reads of them still typecheck at run time.
use anyhow::{Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Serialize;
use serde_json::{Map, Value as Json, json};

use super::board::Boards;
use super::refs::{self, AgentRef};
use crate::application::Application;
use crate::config::BoardAccess;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::exec::{Executed, RunContext};
use crate::flows::store::Outcome;
use crate::tasks::result::{FieldKind, ResultField, declaration_from_json};

pub(super) const PREFIX: &str = "dry-run:";
const FIELDS: &str = ":fields=";
const NOTE: &str = "$dry_run";

pub(super) fn is_placeholder(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn id(ctx: &RunContext) -> String {
    format!("{PREFIX}{}:{}", ctx.run, ctx.index)
}

/// A value with what would have happened.
fn noted(value: impl Serialize, note: String) -> Result<Executed> {
    let mut value = serde_json::to_value(value)?;
    match &mut value {
        Json::Object(map) => {
            map.insert(NOTE.to_owned(), Json::String(note));
        }
        Json::Array(items) => {
            for item in items.iter_mut().filter_map(Json::as_object_mut) {
                item.insert(NOTE.to_owned(), Json::String(note.clone()));
            }
        }
        _ => {}
    }
    Ok(Executed::Done(Outcome::Value(value)))
}

/// A call that returns nothing: only the note.
fn note(note: &str) -> Result<Executed> {
    Ok(Executed::Done(Outcome::Value(json!({ NOTE: note }))))
}

fn text<'a>(call: &'a Call, key: &str) -> &'a str {
    call.args
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
}

/// The answer to a write in a dry run, after the checks the real call makes first: a dry
/// run fails where the real run would (a refused permission, an unlisted host command).
pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let namespace = call
        .name
        .split_once('.')
        .map_or("", |(namespace, _)| namespace);
    match namespace {
        "card" => super::board::authorize(app, ctx, call).await?,
        "task" | "worker" => super::tasks::authorize(app, ctx, call).await?,
        "agent" => super::agents::authorize(app, ctx, call).await?,
        "worktree" | "checks" => super::worktrees::authorize(ctx, call)?,
        "host" => super::host::authorize(ctx, call)?,
        "ask" | "notify" => super::inbox::authorize(app, ctx, call).await?,
        _ => {}
    }
    match namespace {
        "card" => card_write(app, ctx, call).await,
        "task" | "worker" | "flows" | "agent" => agent_write(ctx, call),
        "worktree" | "checks" => worktree_write(app, ctx, call).await,
        _ => host_write(ctx, call),
    }
}

/// Board writes: the cards as they would read after the edit.
async fn card_write(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args = &call.args;
    match call.name.as_str() {
        "card.create" => {
            let column = Some(text(call, "column"))
                .filter(|c| !c.is_empty())
                .unwrap_or("backlog");
            let title = text(call, "title").trim();
            crate::application::boards::check_title(title)?;
            let card = values::Card {
                id: id(ctx),
                key: format!("DRY-{}", ctx.index),
                title: title.to_owned(),
                column: column.to_owned(),
                column_name: column.to_owned(),
                assignee: agent_name(&args["assignee"]),
                labels: labels(args),
                priority: None,
                project: ctx.project.clone(),
            };
            let note = format!("would create card {:?} in {column}", card.title);
            noted(card, note)
        }
        "card.update" => {
            let mut cards = cards(app, ctx, &args["cards"]).await?;
            for card in &mut cards {
                if let Some(column) = args["column"].as_str() {
                    column.clone_into(&mut card.column);
                    column.clone_into(&mut card.column_name);
                }
                if let Some(name) = agent_name(&args["assignee"]) {
                    card.assignee = Some(name);
                }
                card.labels.extend(labels(args));
            }
            let keys: Vec<&str> = cards.iter().map(|card| card.key.as_str()).collect();
            let note = format!("would update {}", keys.join(", "));
            noted(cards, note)
        }
        "card.comment" | "card.check_add" | "card.link" => {
            let what = call.name.trim_start_matches("card.").replace('_', " ");
            note(&format!(
                "would {what} on {}",
                refs::cards(&args["cards"])?.join(", ")
            ))
        }
        other => Err(anyhow!("{other} has no dry-run placeholder")),
    }
}

/// Task, worker, flow and agent writes: placeholders that read as the real ones would.
fn agent_write(ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args = &call.args;
    match call.name.as_str() {
        "task.cancel" => note(&format!("would cancel task {}", text(call, "task"))),
        "task.send" => {
            let declared = declaration(&args["result"])?;
            let to = agent_name(&args["to"]).unwrap_or_default();
            let task = task(ctx, &declared, &to, args["wait"].as_bool().unwrap_or(false));
            noted(task, format!("would send a task to {to}"))
        }
        "task.followup" => {
            let mut task = values::Task {
                id: text(call, "task").to_owned(),
                status: "queued".to_owned(),
                sender: ctx.actor.label(),
                fields: Json::Object(Map::new()),
                error: "not finished: queued".to_owned(),
                ..values::Task::default()
            };
            if args["wait"].as_bool().unwrap_or(false) {
                "done".clone_into(&mut task.status);
                task.ok = true;
                task.error.clear();
                // A task this dry run sent declared its fields; a real one's are unknown here.
                if let Some(fields) = fields(&task.id) {
                    task.fields = fields;
                }
            }
            let note = format!("would follow up on task {}", task.id);
            noted(task, note)
        }
        "worker.spawn" => {
            let declared = declaration(&args["result"])?;
            let template = text(call, "template");
            let name = Some(text(call, "name"))
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("{template}-dry-run"), str::to_owned);
            let worker = values::Worker {
                agent: values::Agent {
                    id: id(ctx),
                    name: name.clone(),
                    template: Some(template.to_owned()),
                },
                task: task(
                    ctx,
                    &declared,
                    &name,
                    args["wait"].as_bool().unwrap_or(false),
                ),
            };
            noted(worker, format!("would spawn a {template} worker"))
        }
        "flows.start" => {
            let run = values::Run {
                id: id(ctx),
                flow: text(call, "flow").to_owned(),
                status: "running".to_owned(),
            };
            let note = format!("would start flow {}", run.flow);
            noted(run, note)
        }
        "agent.prompt" | "agent.stop" => {
            let agent = agent_name(&args["agent"]).unwrap_or_default();
            let what = if call.name == "agent.stop" {
                "stop"
            } else {
                "prompt"
            };
            note(&format!("would {what} {agent}"))
        }
        other => Err(anyhow!("{other} has no dry-run placeholder")),
    }
}

/// Worktree writes: successful results that changed nothing.
async fn worktree_write(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args = &call.args;
    match call.name.as_str() {
        "worktree.create" => {
            let name = text(call, "name").to_owned();
            let worktree = values::Worktree {
                id: id(ctx),
                project: ctx.project.clone(),
                branch: name.clone(),
                base: text(call, "base").to_owned(),
                cards: cards(app, ctx, &args["cards"]).await?,
                name,
                ..values::Worktree::default()
            };
            let note = format!("would create worktree {}", worktree.name);
            noted(worktree, note)
        }
        "worktree.rebase" => noted(
            values::RebaseResult {
                ok: true,
                ..values::RebaseResult::default()
            },
            format!(
                "would rebase worktree {} onto {}",
                text(call, "worktree"),
                text(call, "onto")
            ),
        ),
        "worktree.land" => noted(
            values::LandResult {
                ok: true,
                ..values::LandResult::default()
            },
            format!("would land worktree {}", text(call, "worktree")),
        ),
        "worktree.remove" => noted(
            values::OpResult {
                ok: true,
                ..values::OpResult::default()
            },
            format!("would remove worktree {}", text(call, "worktree")),
        ),
        "checks.run" => noted(
            values::CheckResult {
                passed: true,
                ..values::CheckResult::default()
            },
            format!(
                "would run the checks on worktree {}",
                text(call, "worktree")
            ),
        ),
        other => Err(anyhow!("{other} has no dry-run placeholder")),
    }
}

/// The host's inbox and commands: the default answer and an empty successful run.
fn host_write(ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args = &call.args;
    match call.name.as_str() {
        "ask.host" => {
            let choice = Some(text(call, "default"))
                .filter(|choice| !choice.is_empty())
                .or_else(|| args["choices"].get(0).and_then(|c| c["key"].as_str()))
                .unwrap_or_default();
            // Each item as asked: its default tick and no text.
            let items = args["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| values::ItemAnswer {
                    key: item["key"].as_str().unwrap_or_default().to_owned(),
                    checked: item["checked"].as_bool().unwrap_or(true),
                    text: String::new(),
                })
                .collect();
            let answer = values::Answer {
                decision: id(ctx),
                choice: choice.to_owned(),
                by: "dry_run".to_owned(),
                items,
                ..values::Answer::default()
            };
            noted(answer, format!("would ask: {}", text(call, "text")))
        }
        "notify.host" => note(&format!("would notify: {}", text(call, "text"))),
        "host.run" => {
            let command = text(call, "command");
            let words: Vec<&str> = args["args"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect();
            noted(
                values::CommandResult {
                    ok: true,
                    ..values::CommandResult::default()
                },
                format!("would run {command} {}", words.join(" ")),
            )
        }
        other => Err(anyhow!("{other} has no dry-run placeholder")),
    }
}

fn labels(args: &Json) -> Vec<String> {
    args["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_owned)
        .collect()
}

fn agent_name(value: &Json) -> Option<String> {
    match AgentRef::parse(value).ok()? {
        AgentRef::Host => Some(crate::tasks::HOST.to_owned()),
        AgentRef::Agent { name, .. } => Some(name),
    }
}

fn declaration(value: &Json) -> Result<Vec<ResultField>> {
    match value {
        Json::Null => Ok(Vec::new()),
        value => declaration_from_json(value),
    }
}

/// The cards a write names, as they are (a read), placeholders as themselves.
async fn cards(app: &Application, ctx: &RunContext, value: &Json) -> Result<Vec<values::Card>> {
    let references = refs::cards(value)?;
    let (placeholders, real): (Vec<String>, Vec<String>) =
        references.into_iter().partition(|id| is_placeholder(id));
    let mut cards: Vec<values::Card> = placeholders.iter().map(|id| placeholder_card(id)).collect();
    if !real.is_empty() {
        let boards = Boards::open(app, ctx, BoardAccess::Read).await?;
        cards.extend(
            boards
                .cards(app, &real)
                .await?
                .iter()
                .map(|place| place.value()),
        );
    }
    Ok(cards)
}

fn placeholder_card(id: &str) -> values::Card {
    values::Card {
        id: id.to_owned(),
        key: id
            .rsplit(':')
            .next()
            .map_or_else(String::new, |n| format!("DRY-{n}")),
        ..values::Card::default()
    }
}

/// A placeholder card when the references name one (`card.wait_column` on a card the dry
/// run created).
pub(super) fn card(references: &[String]) -> Option<values::Card> {
    references
        .iter()
        .find(|id| is_placeholder(id))
        .map(|id| placeholder_card(id))
}

/// A sent task; `wait` answers it finished, as the wait on it would be at once.
fn task(ctx: &RunContext, declared: &[ResultField], to: &str, wait: bool) -> values::Task {
    let mut id = id(ctx);
    if !declared.is_empty()
        && let Ok(json) = serde_json::to_vec(declared)
    {
        id.push_str(FIELDS);
        id.push_str(&URL_SAFE_NO_PAD.encode(json));
    }
    let mut task = values::Task {
        id,
        status: "queued".to_owned(),
        sender: ctx.actor.label(),
        recipient: to.to_owned(),
        fields: Json::Object(Map::new()),
        error: "not finished: queued".to_owned(),
        ..values::Task::default()
    };
    if wait {
        task = finished(&task.id).unwrap_or(task);
    }
    task
}

/// The placeholder task `id` as a satisfied wait finds it: done, its fields filled.
pub(super) fn finished(id: &str) -> Option<values::Task> {
    is_placeholder(id).then(|| values::Task {
        id: id.to_owned(),
        status: "done".to_owned(),
        fields: fields(id).unwrap_or_else(|| Json::Object(Map::new())),
        ok: true,
        ..values::Task::default()
    })
}

/// A value for each field the placeholder task declared.
pub(super) fn fields(id: &str) -> Option<Json> {
    let encoded = id.split_once(FIELDS)?.1;
    let declared: Vec<ResultField> =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    Some(Json::Object(
        declared
            .into_iter()
            .map(|field| {
                let value = match field.kind {
                    FieldKind::Text => Json::String(String::new()),
                    FieldKind::Int => Json::from(0),
                    FieldKind::Bool => Json::Bool(false),
                    FieldKind::Choice => {
                        Json::String(field.choices.first().cloned().unwrap_or_default())
                    }
                };
                (field.name, value)
            })
            .collect(),
    ))
}

/// A placeholder child run as it ends.
pub(super) fn run_outcome(id: &str) -> Option<values::RunOutcome> {
    is_placeholder(id).then(|| values::RunOutcome {
        id: id.to_owned(),
        status: "done".to_owned(),
        ok: true,
        ..values::RunOutcome::default()
    })
}

/// A placeholder worktree's ID never reaches Git or a record.
pub(super) fn worktree(id: &str) -> Result<()> {
    if is_placeholder(id) {
        return Err(anyhow!(
            "worktree {id} exists only in this dry run; reads of it are not available"
        ));
    }
    Ok(())
}
