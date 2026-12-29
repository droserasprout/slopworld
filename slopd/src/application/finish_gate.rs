//! The finish gate (SW-518): a recipient's `task finish` in a gated project's worktree
//! runs the project's needed checks before the task settles. Owns the decision to gate a
//! finish, the watcher of each round, the verdict, and handing a failure back to the same
//! worker as its next input.
//!
//! `tasks/service.rs` owns the transitions (`update_gated`, `set_gate_runs`,
//! `settle_gate`) and refuses a stale round; `application/checks.rs` owns the runs;
//! `session/delivery.rs` the follow-up path. No caller waits on a round: `task finish`
//! returns once the checks are queued, as agent tool timeouts would kill a long wait.

use super::checks::{Checks, StartRequest};
use super::one_shot::until_ok;
use super::{Application, Configuration};
use crate::checks::{CheckRun, RunStatus, Trigger};
use crate::flows::events::Actor;
use crate::session::{DeliveryTarget, FollowupNotReady};
use crate::tasks::{Gate, GateSettle, Status, Task, Writer};
use anyhow::{Context, Result};
use std::time::Duration;

/// Lines of a failed run's output a round hands back, and the bytes they may take in all.
const FAILURE_LINES: usize = 80;
const FAILURE_BYTES: usize = 8 * 1024;

/// How often a watcher rereads its task, so a cancel or a fail stops its runs.
const TASK_POLL: Duration = Duration::from_secs(2);

/// Where a gated finish runs its checks.
#[derive(Clone, Debug)]
struct Gated {
    project: String,
    project_id: String,
    /// The recipient's worktree ID; empty for the original checkout.
    worktree: String,
    retries: u32,
}

pub(crate) struct FinishGates {
    app: Application,
}

impl FinishGates {
    pub(crate) fn new(app: &Application) -> Self {
        Self { app: app.clone() }
    }

    /// Answers a recipient's finish when its project gates it; `None` when it does not,
    /// and the caller records the finish as usual. A revised finish of a settled task is
    /// never gated. Owned: once the task is `checking`, a dropped request cannot leave it
    /// without the round that settles it.
    pub(crate) async fn finish(
        &self,
        who: &crate::tasks::Participant,
        id: &str,
        note: Option<String>,
        skip: Option<String>,
        fields: Option<crate::tasks::result::Fields>,
    ) -> Result<Option<Task>> {
        let gates = Self::new(&self.app);
        let (who, id) = (crate::tasks::Participant::clone(who), id.to_owned());
        Box::pin(self.app.sessions.owned_staged_operation(async move {
            gates.finish_owned(&who, &id, note, skip, fields).await
        }))
        .await
    }

    async fn finish_owned(
        &self,
        who: &crate::tasks::Participant,
        id: &str,
        note: Option<String>,
        skip: Option<String>,
        fields: Option<crate::tasks::result::Fields>,
    ) -> Result<Option<Task>> {
        let store = || self.app.sessions.task_store();
        let Some(task) = store().task_any_async(id).await? else {
            return Ok(None);
        };
        if task.status.is_terminal() || !task.recipient_is(&who.identity) {
            return Ok(None);
        }
        let Some(gated) = self.gated(&task).await else {
            return Ok(None);
        };
        let attempts = task.gate.as_ref().map_or(0, |gate| gate.attempts);
        let skipped = match (skip, matches!(gated.worktree.as_str(), "" | "main")) {
            (Some(reason), _) => Some(reason),
            (None, true) => Some("no worktree".to_owned()),
            (None, false) => None,
        };
        let (identity, by, id) = (who.identity.clone(), Writer::from(who), id.to_owned());
        if let Some(reason) = skipped {
            let verdict = format!("Checks skipped: {reason}.");
            let note = Some(joined(note.as_deref(), &verdict));
            let gate = Gate {
                attempts,
                skipped: reason,
                ..Gate::default()
            };
            let task = store()
                .run(move |tasks| {
                    tasks.update_gated(&identity, by, &id, Status::Done, note, Some(gate), fields)
                })
                .await?;
            self.publish(&task, &verdict).await;
            return Ok(Some(task));
        }
        let gate = Gate {
            round: crate::storage_id::allocate(|_| Ok(false))?,
            attempts,
            finish_note: note.unwrap_or_default(),
            project_id: gated.project_id.clone(),
            worktree_id: gated.worktree.clone(),
            ..Gate::default()
        };
        let running = Some(
            "Checks running. A failure arrives as your next input; stay idle until then."
                .to_owned(),
        );
        let task = store()
            .run(move |tasks| {
                tasks.update_gated(
                    &identity,
                    by,
                    &id,
                    Status::Checking,
                    running,
                    Some(gate),
                    fields,
                )
            })
            .await?;
        #[cfg(test)]
        crate::test_support::pause_at(&self.app.sessions.finish_round_pause).await;
        self.app.sessions.notify_task(&task).await;
        self.round(task, Some(gated)).await.map(Some)
    }

    /// Restarts the rounds a stopped daemon left in `checking`, keeping their attempts, and
    /// sends the failures it had not delivered yet.
    pub(crate) async fn rearm(&self) {
        let tasks = match self.app.sessions.task_store().all_tasks_async().await {
            Ok(tasks) => tasks,
            Err(error) => {
                tracing::warn!("could not read tasks to restart finish gates: {error:#}");
                return;
            }
        };
        for task in tasks {
            super::worker_turn::rearm(&self.app, &task);
            let undelivered = task
                .gate
                .as_ref()
                .is_some_and(|gate| task.owes_hand_back(&gate.round));
            if undelivered {
                // Not awaited: the worker may need this daemon's API to become ready.
                let app = self.app.clone();
                tokio::spawn(async move { deliver_failure(&app, &task).await });
                continue;
            }
            if task.status != Status::Checking {
                continue;
            }
            self.restart(task).await;
        }
    }

    /// Runs a `checking` task's round again, uncounted: its daemon stopped, or a follow-up
    /// that was not delivered had ended it.
    pub(crate) async fn restart(&self, task: Task) {
        let gated = self.recover_gate(&task).await;
        let id = task.id.clone();
        if let Err(error) = self.round(task, gated).await {
            tracing::warn!(task = %id, "could not restart the finish gate: {error:#}");
        }
    }

    /// The recipient's project gate, when it is on, or when the sender holds the task to
    /// it (`hold_gate`) and the project has checks to run.
    async fn gated(&self, task: &Task) -> Option<Gated> {
        let session = self
            .app
            .sessions
            .session_cfg_by_identity(&task.to_id)
            .await?;
        let config = self.app.config_authority.read_config().await;
        let project = config.project(&session.project)?;
        gate_on(project, task).then(|| Gated {
            project: project.name.clone(),
            project_id: project.id.clone(),
            worktree: session.worktree.clone(),
            retries: project.finish_gate.retries,
        })
    }

    /// Persisted rounds belong to the original checkout, even after a temporary
    /// worker disappears. Legacy rounds can recover only from a surviving session.
    async fn recover_gate(&self, task: &Task) -> Option<Gated> {
        let gate = task.gate.as_ref()?;
        if gate.project_id.is_empty() {
            return self.gated(task).await;
        }
        let config = self.app.config_authority.read_config().await;
        let project = config.projects.iter().find(|p| p.id == gate.project_id)?;
        gate_on(project, task).then(|| Gated {
            project: project.name.clone(),
            project_id: project.id.clone(),
            worktree: gate.worktree_id.clone(),
            retries: project.finish_gate.retries,
        })
    }

    /// Starts one round's runs and its watcher; settles at once when nothing runs.
    async fn round(&self, task: Task, gated: Option<Gated>) -> Result<Task> {
        let started = if let Some(gated) = &gated {
            Checks::new(&self.app)
                .start(StartRequest {
                    project: gated.project.clone(),
                    worktree: gated.worktree.clone(),
                    check: String::new(),
                    trigger: Trigger::Finish,
                    only_worktree: None,
                    actor: Actor::Daemon,
                })
                .await
        } else {
            Err(anyhow::anyhow!(
                "the recipient or its project's gate is gone"
            ))
        };
        let Gate {
            runs: stale, round, ..
        } = task.gate.clone().unwrap_or_default();
        let (status, verdict) = match started {
            Err(error) => (Status::Failed, format!("Checks did not run: {error:#}.")),
            Ok(started) if started.runs.is_empty() => {
                let verdict = format!("Checks not needed: {}.", started.not_needed.join(", "));
                let settle = GateSettle::Passed(verdict);
                return Ok(self.settle(task, round, stale, settle).await);
            }
            Ok(started) => {
                let runs: Vec<String> = started.runs.into_iter().map(|run| run.id).collect();
                let (id, recorded) = (task.id.clone(), runs.clone());
                let on = round.clone();
                let armed = self
                    .app
                    .sessions
                    .task_store()
                    .run(move |tasks| {
                        if !on_round(tasks, &id, &on) {
                            return Ok(None);
                        }
                        tasks.set_gate_runs(&id, recorded)
                    })
                    .await;
                let armed = match armed {
                    Ok(armed) => armed,
                    Err(error) => {
                        cancel_runs(&self.app, &runs).await;
                        let verdict = format!("Checks did not run: {error:#}.");
                        let settle = GateSettle::Settle(Status::Failed, verdict);
                        return Ok(self.settle(task, round, stale, settle).await);
                    }
                };
                let Some(armed) = armed else {
                    // The task left this round meanwhile: nothing waits for these runs.
                    cancel_runs(&self.app, &runs).await;
                    let id = task.id.clone();
                    let now = self.app.sessions.task_store().task_any_async(&id).await?;
                    return Ok(now.unwrap_or(task));
                };
                let watcher = Watcher {
                    app: self.app.clone(),
                    task: armed.id.clone(),
                    round,
                    runs,
                    retries: gated.as_ref().map_or(0, |gate| gate.retries),
                };
                tokio::spawn(watcher.watch());
                return Ok(armed);
            }
        };
        let settle = GateSettle::Settle(status, verdict);
        Ok(self.settle(task, round, stale, settle).await)
    }

    /// Settles a round that has no watcher. When the write fails, the task is answered as it
    /// stands, still `checking`, and a task of its own goes on trying: nothing else would
    /// settle it before the next start of the daemon.
    async fn settle(
        &self,
        task: Task,
        round: String,
        runs: Vec<String>,
        settle: GateSettle,
    ) -> Task {
        match settle_round(&self.app, &task.id, &round, &runs, settle.clone()).await {
            Ok(settled) => settled.unwrap_or(task),
            Err(error) => {
                tracing::warn!(task = %task.id, "settling a finish failed, trying again: {error:#}");
                let (app, id) = (self.app.clone(), task.id.clone());
                tokio::spawn(async move {
                    until_ok("settling a finish", || {
                        settle_round(&app, &id, &round, &runs, settle.clone())
                    })
                    .await
                });
                task
            }
        }
    }

    async fn publish(&self, task: &Task, verdict: &str) {
        publish(&self.app, task, verdict).await;
    }
}

/// Watches one round's runs, then settles it. Holds no lock while it waits.
struct Watcher {
    app: Application,
    task: String,
    round: String,
    runs: Vec<String>,
    retries: u32,
}

impl Watcher {
    async fn watch(self) {
        let Some(ended) = self.wait().await else {
            return;
        };
        // No event comes after the runs' end, so a failed write is made again here until the
        // round is settled or the task leaves it.
        let owed = until_ok("settling a checked finish", async || {
            if !self.current().await {
                return Ok(None);
            }
            self.conclude(&ended).await
        })
        .await;
        if let Some(task) = owed {
            deliver_failure(&self.app, &task).await;
        }
    }

    /// The round's runs once all have ended; `None` when the task left this round, after
    /// canceling what still runs.
    async fn wait(&self) -> Option<Vec<CheckRun>> {
        let checks = Checks::new(&self.app);
        let mut ended = checks.ended();
        loop {
            if !self.current().await {
                cancel_runs(&self.app, &self.runs).await;
                return None;
            }
            let mut runs = Vec::new();
            for id in &self.runs {
                runs.extend(checks.get(id).await);
            }
            if runs.len() < self.runs.len() {
                // A run record was pruned: count it as failed rather than wait forever.
                return Some(runs);
            }
            if runs.iter().all(|run| run.status.is_terminal()) {
                return Some(runs);
            }
            tokio::select! {
                _changed = ended.changed() => {}
                () = tokio::time::sleep(TASK_POLL) => {}
            }
        }
    }

    /// Whether the task still waits on this round.
    async fn current(&self) -> bool {
        let task = self
            .app
            .sessions
            .task_store()
            .task_any_async(&self.task)
            .await
            .ok()
            .flatten();
        task.is_some_and(|task| {
            task.status == Status::Checking && task.gate.is_some_and(|gate| gate.runs == self.runs)
        })
    }

    /// Settles the round by its ended runs. Returns the task when it now owes its worker the
    /// failure.
    async fn conclude(&self, runs: &[CheckRun]) -> Result<Option<Task>> {
        let failed: Vec<&CheckRun> = runs
            .iter()
            .filter(|run| run.status != RunStatus::Passed)
            .collect();
        if failed.is_empty() && runs.len() == self.runs.len() {
            let verdict = format!("Checks passed: {}.", passed_summary(runs));
            return self.settle(GateSettle::Passed(verdict)).await;
        }
        let task = self
            .app
            .sessions
            .task_store()
            .task_any_async(&self.task)
            .await?
            .context("the task is gone")?;
        let gate = task.gate.clone().unwrap_or_default();
        let summary = failed_summary(&failed, runs.len() < self.runs.len());
        let output = failure_output(&failed);
        if gate.worker_exited {
            let verdict = format!("Worker exited; checks failed: {summary}.{output}");
            return self
                .settle(GateSettle::Settle(Status::Failed, verdict))
                .await;
        }
        if gate.attempts >= self.retries {
            let rounds = gate.attempts.saturating_add(1);
            let verdict = format!("Checks failed after {rounds} rounds: {summary}.{output}");
            return self.settle(GateSettle::Settle(Status::Done, verdict)).await;
        }
        let attempt = gate.attempts.saturating_add(1);
        let headline = format!(
            "Checks failed (attempt {attempt} of {}): {summary}.",
            self.retries
        );
        let hand_back = format!(
            "{headline}{output}\n\nFix it, then run `slopctl task finish --id {} \"result\"` again.",
            self.task
        );
        let retry = GateSettle::Retry {
            note: headline,
            hand_back,
        };
        settle_round(&self.app, &self.task, &self.round, &self.runs, retry).await
    }

    async fn settle(&self, settle: GateSettle) -> Result<Option<Task>> {
        settle_round(&self.app, &self.task, &self.round, &self.runs, settle).await?;
        Ok(None)
    }
}

/// Sends a failed round's text to the worker, then forgets it; a worker that cannot get it
/// fails the task. A daemon that stops first sends it again (`rearm`), also when it stops
/// between the two: a worker told twice still finishes, one never told waits forever.
/// `task` is a snapshot and the wait for the worker is long: a failure the task no longer
/// owes by then is dropped, and never touches the record of a later finish. Either outcome is
/// written until it is saved, without sending the text again: both writes change nothing once
/// the task stops owing the failure.
pub(crate) async fn deliver_failure(app: &Application, task: &Task) {
    let Some(gate) = &task.gate else {
        return;
    };
    if let Err(error) = hand_back(app, task, gate).await {
        let error = format!("{error:#}");
        until_ok("failing a task whose worker is unreachable", || {
            unreachable(app, task, &gate.round, &error)
        })
        .await;
        return;
    }
    until_ok("recording a delivered check failure", || {
        let (id, round) = (task.id.clone(), gate.round.clone());
        app.sessions
            .task_store()
            .run(move |tasks| tasks.handed_back(&id, &round))
    })
    .await;
}

/// Sends a failed round to the worker as its next input, as a follow-up would be, unless
/// the task no longer owes it. A busy worker (at work on another task, or held by a dialog)
/// is not a gone one: the wait goes on while its run lives and the task owes the failure.
async fn hand_back(app: &Application, task: &Task, gate: &Gate) -> Result<()> {
    let name = app
        .sessions
        .session_cfg_by_identity(&task.to_id)
        .await
        .map(|session| session.name)
        .context("the worker is gone")?;
    let target = Configuration::new(app)
        .session_request(async {
            app.sessions
                .prepare_followup_for(&name, &task.to_id, &gate.hand_back)
                .await
        })
        .await?;
    loop {
        let sent = match app.sessions.wait_followup(&target).await {
            Ok(()) => submit_hand_back(app, task, gate, target.clone()).await,
            Err(error) => Err(error),
        };
        match sent {
            Err(error) if error.is::<FollowupNotReady>() => {}
            sent => return sent,
        }
        let current = app.sessions.task_store().task_any_async(&task.id).await?;
        if !current.is_some_and(|task| task.owes_hand_back(&gate.round)) {
            return Ok(());
        }
    }
}

/// Types the failure into the ready worker, unless the task stopped owing it meanwhile.
async fn submit_hand_back(
    app: &Application,
    task: &Task,
    gate: &Gate,
    target: DeliveryTarget,
) -> Result<()> {
    let sessions = app.sessions.clone();
    let (id, round, text) = (task.id.clone(), gate.round.clone(), gate.hand_back.clone());
    Configuration::new(app)
        .session_request(async {
            let delivering = sessions.clone();
            sessions
                .owned_session_operation(async move {
                    // Task changes need the shared boundary, so none lands between this
                    // read and the submission.
                    let current = delivering.task_store().task_any_async(&id).await?;
                    if !current.is_some_and(|task| task.owes_hand_back(&round)) {
                        return Ok(());
                    }
                    delivering.submit_followup(&target, &text).await
                })
                .await
        })
        .await
}

/// The worker could not get its failure: fail the task, unless it moved on already.
async fn unreachable(app: &Application, task: &Task, round: &str, error: &str) -> Result<()> {
    let (id, identity) = (task.id.clone(), task.to_id.clone());
    let round = round.to_owned();
    let note = format!("Checks failed and could not reach the worker: {error}");
    let failed = app
        .sessions
        .task_store()
        .run(move |tasks| {
            let Some(task) = tasks
                .get_any(&id)
                .filter(|task| task.owes_hand_back(&round))
            else {
                return Ok(None);
            };
            // The gate fails this finish: its record keeps why, as a settled round's does.
            let gate = task.gate.map(|gate| Gate {
                reason: Gate::headline(&note),
                hand_back: String::new(),
                ..gate
            });
            tasks
                .update_gated(
                    &identity,
                    Writer::Daemon,
                    &id,
                    Status::Failed,
                    Some(note),
                    gate,
                    None,
                )
                .map(Some)
        })
        .await?;
    if let Some(task) = failed {
        app.sessions.notify_task(&task).await;
    }
    Ok(())
}

/// Whether the task is still on the finish `round`. While a round's checks start, a
/// follow-up can reopen the task and the worker finish it again: that finish has runs of its
/// own, and none recorded yet looks like the older round.
fn on_round(tasks: &crate::tasks::Tasks, id: &str, round: &str) -> bool {
    tasks
        .get_any(id)
        .and_then(|task| task.gate)
        .unwrap_or_default()
        .round
        == round
}

/// Settles a round and tells the sender and the linked cards.
async fn settle_round(
    app: &Application,
    id: &str,
    round: &str,
    runs: &[String],
    settle: GateSettle,
) -> Result<Option<Task>> {
    let verdict = match &settle {
        GateSettle::Retry { note, .. } | GateSettle::Passed(note) | GateSettle::Settle(_, note) => {
            note.clone()
        }
    };
    let (id, round, runs) = (id.to_owned(), round.to_owned(), runs.to_vec());
    let settled = app
        .sessions
        .task_store()
        .run(move |tasks| {
            if !on_round(tasks, &id, &round) {
                return Ok(None);
            }
            tasks.settle_gate(&id, &runs, settle)
        })
        .await?;
    if let Some(task) = &settled {
        publish(app, task, &verdict).await;
    }
    Ok(settled)
}

/// The sender learns through the task's notice; settled verdicts go on the linked cards.
async fn publish(app: &Application, task: &Task, verdict: &str) {
    app.sessions.notify_task(task).await;
    if !task.status.is_terminal() {
        return;
    }
    let headline = verdict.lines().next().unwrap_or_default();
    let text = format!("Finish gate for task {}: {headline}", task.id);
    let projects = super::boards::identities(&*app.config_authority.read_config().await);
    if let Err(error) = app
        .services
        .boards
        .comment_task_cards(projects, task.id.clone(), &Actor::Daemon, &text)
        .await
    {
        tracing::warn!(task = %task.id, "could not comment the gate verdict: {error:#}");
    }
}

pub(crate) async fn cancel_runs(app: &Application, runs: &[String]) {
    let checks = Checks::new(app);
    for id in runs {
        checks.cancel(id).await;
    }
}

/// Whether a finish of `task` in `project` runs the checks: the project's gate is on, or
/// the sender held the task to it and there are checks to run.
fn gate_on(project: &crate::config::ProjectCfg, task: &Task) -> bool {
    project.finish_gate.enabled || (task.hold_gate && !project.checks.is_empty())
}

fn joined(note: Option<&str>, verdict: &str) -> String {
    match note.map(str::trim).filter(|note| !note.is_empty()) {
        Some(note) => format!("{note}\n\n{verdict}"),
        None => verdict.to_owned(),
    }
}

/// `client (3m12s), daemon (41s)`.
fn passed_summary(runs: &[CheckRun]) -> String {
    let named: Vec<String> = runs
        .iter()
        .map(|run| {
            let secs = run.ended_ms.saturating_sub(run.started_ms) / 1000;
            let took = if secs >= 60 {
                format!("{}m{:02}s", secs / 60, secs % 60)
            } else {
                format!("{secs}s")
            };
            format!("{} ({took})", run.check)
        })
        .collect();
    named.join(", ")
}

/// `client exit 101, daemon timed out`.
pub(crate) fn failed_summary(failed: &[&CheckRun], missing: bool) -> String {
    let mut named: Vec<String> = failed
        .iter()
        .map(|run| match (run.status, run.exit) {
            (RunStatus::Failed, Some(code)) => format!("{} exit {code}", run.check),
            (RunStatus::Failed, None) if !run.detail.is_empty() => {
                format!("{} failed ({})", run.check, run.detail)
            }
            (RunStatus::TimedOut, _) => format!("{} timed out", run.check),
            (status, _) => format!("{} {}", run.check, status.as_str()),
        })
        .collect();
    if missing {
        named.push("a run record is gone".to_owned());
    }
    named.join(", ")
}

/// The end of each failed run's output: `FAILURE_LINES` lines, `FAILURE_BYTES` in all.
pub(crate) fn failure_output(failed: &[&CheckRun]) -> String {
    let budget = FAILURE_BYTES / failed.len().max(1);
    let mut text = String::new();
    for run in failed {
        let clean = printable(&run.tail);
        let lines: Vec<&str> = clean.lines().collect();
        let mut tail = lines
            .get(lines.len().saturating_sub(FAILURE_LINES)..)
            .unwrap_or_default()
            .join("\n");
        if tail.len() > budget {
            let cut = tail.len() - budget;
            let start = (cut..=tail.len())
                .find(|&at| tail.is_char_boundary(at))
                .unwrap_or(tail.len());
            tail = tail.split_off(start);
        }
        if tail.trim().is_empty() {
            continue;
        }
        text.push_str(&format!(
            "\n\n--- {} (end of output) ---\n{tail}",
            run.check
        ));
    }
    text
}

/// Output as plain text: escape sequences dropped, other control characters removed,
/// since a follow-up refuses them.
fn printable(output: &str) -> String {
    let mut text = String::with_capacity(output.len());
    let mut chars = output.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ parameters final-byte; other escapes drop their next character.
            if chars.next_if_eq(&'[').is_some() {
                while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
            } else {
                chars.next();
            }
            continue;
        }
        if !c.is_control() || c == '\n' || c == '\t' {
            text.push(c);
        }
    }
    text
}

#[cfg(test)]
#[path = "finish_gate_tests.rs"]
mod tests;
