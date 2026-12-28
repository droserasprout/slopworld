//! Start, list and cancel project check runs. Owns the run records' lock, the slot that
//! serialises runs across the host (SW-469: parallel builds ran it out of memory), and the
//! background task of each run: wait for the slot, snapshot the worktree, run the check in
//! its headless sandbox, then judge it against a second snapshot.
//!
//! `checks/` owns the record types, the runner and the Git reads; `sandbox::prepare_check`
//! the plan. A request returns once its runs are queued: no caller ever waits on a check
//! (agent tool timeouts would kill a long wait), and land never runs one.

use super::{Application, flow_events};
use crate::checks::runner::{self, Ended, Job};
use crate::checks::store::Store;
use crate::checks::{CheckRun, RunStatus, TAIL_BYTES, Trigger, tree};
use crate::config::{CheckCfg, ProjectCfg, expand};
use crate::flows::events::{Actor, EventKind};
use crate::worktrees::{Worktree, WorktreePhase};
use anyhow::{Result, anyhow, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore, watch};

/// Concurrent check runs per host. SW-509 later shares these slots with other heavy work.
const CHECK_SLOTS: usize = 1;

/// How much of a log one read returns.
pub(crate) const LOG_READ_BYTES: usize = 1024 * 1024;

/// How a run's process starts. Tests run the command unsandboxed: nested sandboxes are
/// not available everywhere tests run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Launch {
    Sandbox,
    #[cfg(test)]
    Plain,
}

/// Daemon-wide check state. Lock order: `store`, then `cancels`; neither is held across a
/// run, Git or the sandbox build.
pub(crate) struct CheckState {
    store: Mutex<Store>,
    slots: Arc<Semaphore>,
    cancels: Mutex<HashMap<String, Unfinished>>,
    /// Counts ended runs, so a waiter wakes when any run ends.
    ended: watch::Sender<u64>,
    launch: Launch,
}

/// An unfinished run, as [`Checks`] cancels it.
struct Unfinished {
    /// `true` cancels the run.
    cancel: watch::Sender<bool>,
    /// Who started it, or queued it again after a restart.
    actor: Actor,
}

impl CheckState {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self::with(Store::empty(path))
    }

    /// Reads `checks.json`; runs an earlier daemon left unfinished become interrupted.
    pub(crate) async fn load(path: PathBuf) -> Result<Self> {
        Ok(Self::with(Store::load(path).await?))
    }

    fn with(store: Store) -> Self {
        Self {
            store: Mutex::new(store),
            slots: Arc::new(Semaphore::new(CHECK_SLOTS)),
            cancels: Mutex::default(),
            ended: watch::Sender::new(0),
            launch: Launch::Sandbox,
        }
    }

    #[cfg(test)]
    pub(crate) fn plain(path: PathBuf) -> Self {
        Self {
            launch: Launch::Plain,
            ..Self::new(path)
        }
    }
}

/// What to check. `only_worktree` confines a worker to its own worktree.
pub(crate) struct StartRequest {
    pub project: String,
    pub worktree: String,
    /// One check by name, run even when not needed; empty starts every needed check.
    pub check: String,
    pub trigger: Trigger,
    pub only_worktree: Option<String>,
    /// Who asked, resolved at admission; the daemon for its own rounds (the finish gate).
    /// `check.finished` records it, so a run's checks carry the run as their cause.
    pub actor: Actor,
}

#[derive(Debug, Default)]
pub(crate) struct Started {
    pub runs: Vec<CheckRun>,
    pub not_needed: Vec<String>,
}

/// The worktree a run checks, as selected when it was queued.
#[derive(Clone)]
struct Target {
    project: ProjectCfg,
    worktree: Worktree,
}

pub(crate) struct Checks {
    app: Application,
}

impl Checks {
    pub(crate) fn new(app: &Application) -> Self {
        Self { app: app.clone() }
    }

    fn state(&self) -> &CheckState {
        &self.app.services.checks
    }

    /// Queues the needed checks (or the named one) and returns at once. Owned: a request
    /// dropped while its run is saved would leave the run queued with no task to run or
    /// cancel it, and its worktree could not move until the next start of the daemon.
    pub(crate) async fn start(&self, request: StartRequest) -> Result<Started> {
        let checks = Self::new(&self.app);
        Box::pin(
            self.app
                .sessions
                .owned_staged_operation(async move { checks.start_owned(request).await }),
        )
        .await
    }

    async fn start_owned(&self, request: StartRequest) -> Result<Started> {
        let target = self.select(&request.project, &request.worktree).await?;
        if let Some(own) = &request.only_worktree
            && *own != target.worktree.id
        {
            bail!("a worker runs checks only on the worktree it is attached to");
        }
        let checks = &target.project.checks;
        if checks.is_empty() {
            bail!(
                "project {} has no checks; add them in the project's settings",
                target.project.name
            );
        }
        let named = (!request.check.is_empty()).then_some(request.check.as_str());
        if let Some(name) = named
            && !checks.iter().any(|check| check.name == name)
        {
            bail!("project {} has no check {name}", target.project.name);
        }
        let changed = tree::changed_paths(
            Path::new(&expand(&target.project.dir)),
            Path::new(&target.worktree.path),
        )
        .await?;
        let inputs_changed = crate::checks::inputs_changed(&changed);
        // The worktree may have moved during the Git reads. From here until its runs end it
        // stays: moves hold this guard and refuse a worktree with unfinished runs.
        let _mutation = self.app.workspace.worktrees.mutation.lock().await;
        let target = self.target(target.project, &target.worktree.id)?;
        let checks = &target.project.checks;
        let mut started = Started::default();
        for check in checks {
            if named.is_some_and(|name| name != check.name) {
                continue;
            }
            if named.is_none() && !crate::checks::needed(&check.paths, &changed) {
                started.not_needed.push(check.name.clone());
                continue;
            }
            let round = started.runs.first().map(|run| run.id.as_str());
            let run = match self
                .queue(
                    &target,
                    check,
                    round,
                    request.trigger,
                    inputs_changed,
                    &request.actor,
                )
                .await
            {
                Ok(run) => run,
                Err(error) => {
                    for run in &started.runs {
                        self.cancel(&run.id).await;
                    }
                    return Err(error);
                }
            };
            started.runs.push(run);
        }
        Ok(started)
    }

    /// Newest first; `worktree` empty lists the whole project.
    pub(crate) async fn list(&self, project: &str, worktree: &str) -> Result<Vec<CheckRun>> {
        let config = self.app.config_authority.read_config().await;
        let project = config
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?
            .clone();
        drop(config);
        let id = if worktree.is_empty() {
            None
        } else {
            let store = self.app.workspace.configuration.records.worktrees();
            Some(crate::worktrees::resolution::selected_id(
                &store, &project, worktree,
            )?)
        };
        Ok(self
            .state()
            .store
            .lock()
            .await
            .list(&project.id, id.as_deref()))
    }

    /// One worktree's runs, newest first: what land judges a tree by.
    pub(crate) async fn worktree_runs(&self, project_id: &str, worktree_id: &str) -> Vec<CheckRun> {
        self.state()
            .store
            .lock()
            .await
            .list(project_id, Some(worktree_id))
    }

    /// The names of the checks queued or running on a worktree.
    pub(crate) async fn unfinished(&self, worktree: &Worktree) -> Vec<String> {
        self.worktree_runs(&worktree.project_id, &worktree.id)
            .await
            .into_iter()
            .filter(|run| !run.status.is_terminal())
            .map(|run| run.check)
            .collect()
    }

    /// A finished run recorded as if it had run, for tests of what runs vouch for.
    #[cfg(test)]
    pub(crate) async fn record(&self, run: CheckRun) {
        self.state().store.lock().await.insert(run).await.unwrap();
    }

    pub(crate) async fn get(&self, id: &str) -> Option<CheckRun> {
        self.state().store.lock().await.get(id).cloned()
    }

    /// The end of the run's log; `true` when earlier output was left out.
    pub(crate) async fn log(&self, id: &str) -> Result<(String, bool)> {
        let path = {
            let store = self.state().store.lock().await;
            store.get(id).ok_or_else(|| anyhow!("no check run {id}"))?;
            store.log_path(id)
        };
        runner::tail(&path, LOG_READ_BYTES).await
    }

    /// Wakes when any run ends; read the runs again after each change.
    pub(crate) fn ended(&self) -> watch::Receiver<u64> {
        self.state().ended.subscribe()
    }

    /// Cancels a queued or running run; `false` when it already ended.
    pub(crate) async fn cancel(&self, id: &str) -> bool {
        self.state()
            .cancels
            .lock()
            .await
            .get(id)
            .is_some_and(|run| run.cancel.send(true).is_ok())
    }

    /// Cancels every unfinished run `actor` started.
    pub(crate) async fn cancel_started_by(&self, actor: &Actor) {
        for run in self.state().cancels.lock().await.values() {
            if run.actor == *actor {
                run.cancel.send_replace(true);
            }
        }
    }

    async fn select(&self, project: &str, selector: &str) -> Result<Target> {
        let config = self.app.config_authority.read_config().await;
        let project = config
            .project(project)
            .ok_or_else(|| anyhow!("no project {project}"))?
            .clone();
        drop(config);
        self.target(project, selector)
    }

    /// The ready worktree `selector` names in `project`.
    fn target(&self, project: ProjectCfg, selector: &str) -> Result<Target> {
        let store = self.app.workspace.configuration.records.worktrees();
        let id = crate::worktrees::resolution::selected_id(&store, &project, selector)?;
        if id == "main" || id.is_empty() {
            bail!("checks run on worktrees; name one");
        }
        let worktree = store
            .worktrees
            .into_iter()
            .find(|w| w.id == id && w.project_id == project.id && !project.id.is_empty())
            .ok_or_else(|| anyhow!("no worktree {selector} in project {}", project.name))?;
        if worktree.phase != WorktreePhase::Ready {
            bail!("worktree {} is {}", worktree.name, worktree.phase);
        }
        Ok(Target { project, worktree })
    }

    /// Records the run as queued, then starts its task. `round` is the request's first run,
    /// unless this is it.
    async fn queue(
        &self,
        target: &Target,
        check: &CheckCfg,
        round: Option<&str>,
        trigger: Trigger,
        inputs_changed: bool,
        actor: &Actor,
    ) -> Result<CheckRun> {
        let run = {
            let mut store = self.state().store.lock().await;
            let id = crate::storage_id::allocate(|id| Ok(store.get(id).is_some()))?;
            let run = CheckRun {
                round: round.unwrap_or(&id).to_owned(),
                id,
                project_id: target.project.id.clone(),
                worktree_id: target.worktree.id.clone(),
                check: check.name.clone(),
                command_sha: crate::checks::command_sha(&check.command),
                trigger,
                status: RunStatus::Queued,
                queued_ms: crate::clock::unix_ms(),
                inputs_changed,
                ..CheckRun::default()
            };
            store.insert(run.clone()).await?;
            self.spawn_run(&run.id, target.clone(), check.clone(), actor.clone())
                .await;
            run
        };
        Ok(run)
    }

    /// Queues an interrupted run again under its own ID, so whoever waits on it goes on
    /// waiting: a run an earlier daemon left unfinished gave no verdict. The check runs as it
    /// is configured now. Answers the run as it stands after; one that is not interrupted
    /// (another waiter requeued it, or it was pruned) stays as it is. The inner error says
    /// why it cannot run again; the outer one is a failed write, to try again.
    /// An expired wait leaves the run interrupted.
    pub(crate) async fn requeue(
        &self,
        run: &CheckRun,
        actor: &Actor,
        deadline_ms: Option<u64>,
    ) -> Result<Result<Option<CheckRun>, String>> {
        let id = run.id.as_str();
        // As in `start`: the worktree stays where it is found.
        let _mutation = self.app.workspace.worktrees.mutation.lock().await;
        let (target, check) = match self.interrupted_target(run).await {
            Ok(found) => found,
            Err(error) => return Ok(Err(format!("{error:#}"))),
        };
        let mut store = self.state().store.lock().await;
        let before = match store.get(id).cloned() {
            Some(run) if run.status == RunStatus::Interrupted => run,
            other => return Ok(Ok(other)),
        };
        let queued_ms = crate::clock::unix_ms();
        if deadline_ms.is_some_and(|at| queued_ms >= at) {
            return Ok(Ok(Some(before)));
        }
        let queued = CheckRun {
            command_sha: crate::checks::command_sha(&check.command),
            status: RunStatus::Queued,
            queued_ms,
            head: String::new(),
            tree: String::new(),
            exit: None,
            started_ms: 0,
            ended_ms: 0,
            tail: String::new(),
            detail: String::new(),
            ..before.clone()
        };
        if let Err(error) = store.update(id, |run| run.clone_from(&queued)).await {
            // Nothing will run it: it is interrupted still, for the next attempt.
            drop(store.update(id, |run| *run = before).await);
            return Err(error);
        }
        self.spawn_run(id, target, check, actor.clone()).await;
        Ok(Ok(Some(queued)))
    }

    /// The worktree and the configured check an interrupted run was for.
    async fn interrupted_target(&self, run: &CheckRun) -> Result<(Target, CheckCfg)> {
        let project = {
            let config = self.app.config_authority.read_config().await;
            let found = config.projects.iter().find(|p| p.id == run.project_id);
            found.cloned()
        }
        .ok_or_else(|| anyhow!("its project is gone"))?;
        let target = self.target(project, &run.worktree_id)?;
        let check = target
            .project
            .checks
            .iter()
            .find(|check| check.name == run.check)
            .cloned()
            .ok_or_else(|| anyhow!("project {} has no check {}", target.project.name, run.check))?;
        Ok((target, check))
    }

    /// Starts a queued run's task, which owns the run from here. The caller holds the store,
    /// so nothing sees the run queued before it can be cancelled.
    async fn spawn_run(&self, id: &str, target: Target, check: CheckCfg, actor: Actor) {
        let (cancel, receiver) = watch::channel(false);
        let unfinished = Unfinished {
            cancel,
            actor: actor.clone(),
        };
        self.state()
            .cancels
            .lock()
            .await
            .insert(id.to_owned(), unfinished);
        let task = RunTask {
            app: self.app.clone(),
            id: id.to_owned(),
            target,
            check,
            cancel: receiver,
            actor,
        };
        tokio::spawn(task.run());
    }
}

/// One run's background task: it alone updates its record after queueing.
struct RunTask {
    app: Application,
    id: String,
    target: Target,
    check: CheckCfg,
    cancel: watch::Receiver<bool>,
    /// Who started the run, for `check.finished`.
    actor: Actor,
}

impl RunTask {
    async fn run(self) {
        let state = &self.app.services.checks;
        let (status, exit, detail) = match self.execute().await {
            Ok(verdict) => verdict,
            Err(error) => (RunStatus::Failed, None, format!("{error:#}")),
        };
        let log = state.store.lock().await.log_path(&self.id);
        let tail = runner::tail(&log, TAIL_BYTES)
            .await
            .map(|(text, _)| text)
            .unwrap_or_default();
        let saved = state
            .store
            .lock()
            .await
            .update(&self.id, |run| {
                run.status = status;
                run.exit = exit;
                run.detail = detail;
                run.tail = tail;
                run.ended_ms = crate::clock::unix_ms();
            })
            .await;
        match saved {
            Ok(true) => self.finished(status).await,
            // The record was pruned meanwhile: nothing final to announce.
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(run = %self.id, "saving the check run failed: {error:#}");
            }
        }
        state.cancels.lock().await.remove(&self.id);
        state
            .ended
            .send_modify(|ended| *ended = ended.wrapping_add(1));
    }

    /// Appends `check.finished` once the final status is saved, attributed to whoever
    /// started the run.
    async fn finished(&self, status: RunStatus) {
        let finished = EventKind::CheckFinished {
            run: self.id.clone(),
            worktree: self.target.worktree.id.clone(),
            check: self.check.name.clone(),
            status: status.as_str().to_owned(),
            passed: status == RunStatus::Passed,
        };
        self.app
            .services
            .flow_events
            .workspace
            .record_async(flow_events::event(
                self.target.project.id.clone(),
                self.actor.clone(),
                finished,
            ))
            .await;
    }

    /// Waits for the slot, then runs the check: `(status, exit, detail)`.
    async fn execute(&self) -> Result<(RunStatus, Option<i32>, String)> {
        let state = &self.app.services.checks;
        let mut cancel = self.cancel.clone();
        let slots = state.slots.clone();
        let _slot = tokio::select! {
            // A canceled run never takes a slot that is free at the same time.
            biased;
            _ = cancel.wait_for(|canceled| *canceled) => {
                return Ok((RunStatus::Canceled, None, "canceled while queued".into()));
            }
            slot = slots.acquire_owned() => slot?,
        };
        let worktree = PathBuf::from(&self.target.worktree.path);
        let before = tree::snapshot(&worktree).await?;
        let job = self.job(&worktree).await?;
        state
            .store
            .lock()
            .await
            .update(&self.id, |run| {
                run.status = RunStatus::Running;
                run.started_ms = crate::clock::unix_ms();
                run.head.clone_from(&before.head);
                run.tree = before.tree.clone().unwrap_or_default();
            })
            .await?;
        let ended = runner::execute(job, self.cancel.clone()).await?;
        let after = if matches!(ended, Ended::Exited(_)) {
            tree::snapshot(&worktree).await.ok()
        } else {
            None
        };
        Ok(crate::checks::judge(ended, &before, after.as_ref()))
    }

    async fn job(&self, worktree: &Path) -> Result<Job> {
        let log = self
            .app
            .services
            .checks
            .store
            .lock()
            .await
            .log_path(&self.id);
        let timeout = Duration::from_secs(self.check.timeout_s);
        match self.app.services.checks.launch {
            Launch::Sandbox => {
                let config = self.app.config_authority.read_config().await.clone();
                let resolved = self
                    .app
                    .sessions
                    .resolve_worktree(&self.target.project, &self.target.worktree.id)
                    .await?;
                let state_id = format!("checks-{}", self.target.project.id);
                let session = crate::sandbox::check_session(
                    &resolved,
                    &state_id,
                    &self.check.command,
                    self.check.network,
                );
                let worktrees = self.app.workspace.configuration.records.worktrees();
                let plan =
                    crate::sandbox::prepare_check(&config, &resolved, worktrees, session).await?;
                Ok(Job {
                    argv: plan.lower(),
                    secrets: plan.secrets,
                    cwd: worktree.to_owned(),
                    log,
                    timeout,
                })
            }
            #[cfg(test)]
            Launch::Plain => Ok(Job {
                argv: vec!["/bin/sh".into(), "-c".into(), self.check.command.clone()],
                secrets: None,
                cwd: worktree.to_owned(),
                log,
                timeout,
            }),
        }
    }
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
