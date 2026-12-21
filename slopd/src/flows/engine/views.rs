//! Reads of runs for the routes: a run with its current wait and position, and the whole
//! timeline. Engine-side records; the handlers project them onto the wire.

use anyhow::Result;
use serde_json::{Value as Json, json};

use super::host::FlowEntry;
use super::meta;
use super::runs::{self, JournalEntry, LogLine, RunFilter, RunRow, Wait};
use super::service::Engine;
use super::starts::StartError;
use super::step::uncertain_wait;
use crate::flows::api::call::Call;
use crate::flows::exec::{Executed, Executor};
use crate::flows::store::{Outcome, WaitSpec};

/// Most runs one list returns, newest first.
pub(crate) const LIST_LIMIT: usize = 500;

/// A run as a list shows it.
#[derive(Clone, Debug)]
pub(crate) struct RunView {
    pub(crate) row: RunRow,
    pub(crate) wait: Option<Wait>,
    /// Journal entries so far.
    pub(crate) calls: usize,
    /// Source line of the current (last) call.
    pub(crate) line: Option<u32>,
}

impl RunView {
    /// The flow's inputs without the engine's meta record.
    pub(crate) fn inputs(&self) -> Json {
        meta::split(&self.row.inputs).0
    }

    /// The decision the run waits on: its own `ask.host`, or an uncertain call's.
    pub(crate) fn decision(&self) -> Option<&str> {
        match self.wait.as_ref().map(|wait| &wait.spec) {
            Some(WaitSpec::Decision { decision }) => Some(decision),
            _ => None,
        }
    }

    /// What the run waits on, readably.
    pub(crate) fn waiting_on(&self) -> String {
        let Some(wait) = &self.wait else {
            return String::new();
        };
        if uncertain_wait(wait) {
            return "your decision on an uncertain call".to_owned();
        }
        match &wait.spec {
            WaitSpec::Task { task, .. } => format!("task {task} finished"),
            WaitSpec::Group { all, tasks, runs } => format!(
                "{} of {} tasks and runs",
                if *all { "all" } else { "any" },
                tasks.len() + runs.len()
            ),
            WaitSpec::Check { runs } => format!("{} check runs", runs.len()),
            WaitSpec::Decision { .. } => "your decision".to_owned(),
            WaitSpec::CardColumn { cards, column } => {
                format!("{} in {column}", cards.join(", "))
            }
            WaitSpec::Event { trigger, .. } => match trigger {
                crate::flows::api::decl::TriggerSpec::Event { kind, .. } => {
                    format!("event {kind}")
                }
                _ => "an event".to_owned(),
            },
            WaitSpec::Run { run } => format!("run {run} finished"),
            WaitSpec::Sleep => "sleep".to_owned(),
        }
    }
}

/// A run with its timeline and log.
#[derive(Clone, Debug)]
pub(crate) struct RunDetailView {
    pub(crate) view: RunView,
    pub(crate) journal: Vec<JournalEntry>,
    pub(crate) log: Vec<LogLine>,
}

impl RunDetailView {
    /// What the run created (agents, worktrees, tasks, child runs), from its recorded results.
    pub(crate) fn created(&self) -> Vec<Json> {
        let mut created = Vec::new();
        for entry in &self.journal {
            let creates = matches!(
                entry.call.name.as_str(),
                "worker.spawn" | "worktree.create" | "task.send" | "task.followup" | "flows.start"
            );
            if let (true, Some(Outcome::Value(value))) = (creates, &entry.outcome) {
                created.extend(references(value));
            }
        }
        created
    }
}

/// The typed values in a recorded result, as references (`{"$ref", "id", "label"}`): a
/// worker gives its agent and task.
pub(crate) fn references(value: &Json) -> Vec<Json> {
    if value.get("$type").and_then(Json::as_str) == Some("Worker") {
        return ["agent", "task"]
            .iter()
            .filter_map(|field| value.get(*field))
            .flat_map(references)
            .collect();
    }
    if value.get("$type").and_then(Json::as_str) == Some("Answer")
        && let Some(id) = value.get("decision").and_then(Json::as_str)
    {
        return vec![json!({"$ref": "decision", "id": id, "label": id})];
    }
    if let Some(reference) = super::starts::reference(value) {
        return vec![reference];
    }
    match value {
        Json::Array(items) => items.iter().flat_map(references).collect(),
        _ => Vec::new(),
    }
}

impl<X: Executor + 'static> Engine<X> {
    /// A saved flow, for the routes' permission checks.
    pub(crate) async fn flow(&self, project: &str, name: &str) -> Result<Option<FlowEntry>> {
        self.host.flow(project, name).await
    }

    pub(crate) async fn runs(&self, filter: RunFilter) -> Result<Vec<RunView>> {
        self.db(move |db| {
            runs::list_runs(db, &filter)?
                .into_iter()
                .map(|row| view(db, row))
                .collect()
        })
        .await
    }

    pub(crate) async fn run_view(&self, run: &str) -> Result<Option<RunView>> {
        let id = run.to_owned();
        self.db(move |db| {
            runs::load_run(db, &id)?
                .map(|row| view(db, row))
                .transpose()
        })
        .await
    }

    pub(crate) async fn run_detail(&self, run: &str) -> Result<Option<RunDetailView>> {
        let id = run.to_owned();
        self.db(move |db| {
            let Some(row) = runs::load_run(db, &id)? else {
                return Ok(None);
            };
            let journal = runs::load_journal(db, &id)?;
            let log = runs::read_log(db, &id)?;
            Ok(Some(RunDetailView {
                view: view(db, row)?,
                journal,
                log,
            }))
        })
        .await
    }

    /// An agent by name, read in `run`'s scope, for `run reassign`. Outside the run's lane,
    /// so it only reads the grant: failing the run (wall time, owner gone) is the lane's.
    pub(crate) async fn resolve_agent(&self, row: &RunRow, name: &str) -> Result<Json, StartError> {
        if !row.status.is_live() {
            return Err(StartError::Refused(format!("run {} has ended", row.id)));
        }
        let grant = self
            .host
            .grant(&row.project, &row.flow)
            .await
            .map_err(|error| StartError::Unavailable(format!("{error:#}")))?
            .map_err(|gone| StartError::Refused(gone.message()))?;
        let ctx = super::step::context(row, grant, self.host.now_ms());
        let call = Call {
            name: "agent.get".to_owned(),
            args: json!({"name": name}),
        };
        match self.executor.execute(&ctx, &call).await {
            Executed::Done(Outcome::Value(agent)) => Ok(agent),
            Executed::Done(Outcome::Error(error)) => Err(StartError::Invalid(error)),
            Executed::Wait { .. } => Err(StartError::Internal(anyhow::anyhow!(
                "reading an agent waited"
            ))),
        }
    }

    /// The run row, for the routes' permission checks.
    pub(crate) async fn run_row(&self, run: &str) -> Result<Option<RunRow>> {
        let id = run.to_owned();
        self.db(move |db| runs::load_run(db, &id)).await
    }
}

fn view(db: &rusqlite::Connection, row: RunRow) -> Result<RunView> {
    let wait = runs::load_wait(db, &row.id)?;
    let last = runs::last_entry(db, &row.id)?;
    Ok(RunView {
        calls: last.as_ref().map_or(0, |entry| entry.idx + 1),
        line: last.and_then(|entry| entry.line),
        wait,
        row,
    })
}
