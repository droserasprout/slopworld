//! Recent check runs in `checks.json`: the last [`KEEP`] per worktree, and the rounds a
//! finish gate or a flow may still wait on. The owner holds it under one lock and saves
//! after each change; a run's log lives beside it in `checks/`.

use super::{CheckRun, RunStatus};
use anyhow::{Context, Result};
use std::path::PathBuf;

/// Finished runs kept per worktree; unfinished ones are never pruned.
pub(crate) const KEEP: usize = 20;

/// How long a round stays whole after its last run ended, however many runs it has: its
/// waiter reads every run once all have ended.
const ROUND_GRACE_MS: u64 = 10 * 60 * 1000;

pub(crate) struct Store {
    path: PathBuf,
    runs: Vec<CheckRun>,
}

impl Store {
    /// Reads the runs; a run left queued or running by an earlier daemon is interrupted,
    /// since no process of this daemon runs it. An unreadable file is moved aside.
    pub(crate) async fn load(path: PathBuf) -> Result<Self> {
        let runs = match tokio::fs::read_to_string(&path).await {
            Ok(text) => match serde_json::from_str::<Vec<CheckRun>>(&text) {
                Ok(runs) => runs,
                Err(error) => {
                    let mut aside = path.clone().into_os_string();
                    aside.push(format!(".corrupt-{}", crate::clock::unix_ms()));
                    tokio::fs::rename(&path, &aside).await?;
                    tracing::error!(path = %path.display(), %error, "check runs unreadable; moved aside");
                    Vec::new()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let mut store = Self { path, runs };
        let now = crate::clock::unix_ms();
        let mut changed = false;
        for run in &mut store.runs {
            if !run.status.is_terminal() {
                run.status = RunStatus::Interrupted;
                run.detail = "the daemon stopped during the run".into();
                run.ended_ms = now;
                changed = true;
            }
        }
        if changed {
            store.save().await?;
        }
        Ok(store)
    }

    /// An empty store at `path`, for a daemon that has not read it yet (tests).
    pub(crate) fn empty(path: PathBuf) -> Self {
        Self {
            path,
            runs: Vec::new(),
        }
    }

    pub(crate) fn get(&self, id: &str) -> Option<&CheckRun> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// Newest first.
    pub(crate) fn list(&self, project_id: &str, worktree_id: Option<&str>) -> Vec<CheckRun> {
        let mut runs: Vec<CheckRun> = self
            .runs
            .iter()
            .filter(|run| run.project_id == project_id)
            .filter(|run| worktree_id.is_none_or(|id| run.worktree_id == id))
            .cloned()
            .collect();
        runs.sort_by(|a, b| b.queued_ms.cmp(&a.queued_ms).then_with(|| b.id.cmp(&a.id)));
        runs
    }

    pub(crate) async fn insert(&mut self, run: CheckRun) -> Result<()> {
        let id = run.id.clone();
        self.runs.push(run);
        let pruned = self.prune();
        if let Err(error) = self.save().await {
            // No runner will own this run if queueing it failed. Restore the previous
            // records, including any old runs the insertion would have pruned.
            self.runs.retain(|run| run.id != id);
            self.runs
                .extend(pruned.into_iter().filter(|run| run.id != id));
            return Err(error);
        }
        self.remove_logs(pruned);
        Ok(())
    }

    /// Applies `change` to the run and saves; `false` when the run is gone.
    pub(crate) async fn update(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut CheckRun),
    ) -> Result<bool> {
        let Some(run) = self.runs.iter_mut().find(|run| run.id == id) else {
            return Ok(false);
        };
        change(run);
        let pruned = self.prune();
        self.remove_logs(pruned);
        self.save().await?;
        Ok(true)
    }

    /// The run's whole output, beside `checks.json`.
    pub(crate) fn log_path(&self, id: &str) -> PathBuf {
        self.path.with_file_name("checks").join(format!("{id}.log"))
    }

    /// Drops the oldest finished runs of each worktree beyond [`KEEP`], except those of a
    /// round that still runs or ended within [`ROUND_GRACE_MS`]. The caller removes their
    /// logs once it accepts the new set of records.
    fn prune(&mut self) -> Vec<CheckRun> {
        let settled_before = crate::clock::unix_ms().saturating_sub(ROUND_GRACE_MS);
        let waited: std::collections::HashSet<String> = self
            .runs
            .iter()
            .filter(|run| !run.status.is_terminal() || run.ended_ms > settled_before)
            .map(|run| run.round.clone())
            .filter(|round| !round.is_empty())
            .collect();
        self.runs
            .sort_by(|a, b| b.queued_ms.cmp(&a.queued_ms).then_with(|| b.id.cmp(&a.id)));
        let mut seen: std::collections::HashMap<(String, String), usize> = Default::default();
        self.runs
            .extract_if(.., |run| {
                let count = seen
                    .entry((run.project_id.clone(), run.worktree_id.clone()))
                    .or_default();
                *count += 1;
                *count > KEEP && run.status.is_terminal() && !waited.contains(&run.round)
            })
            .collect()
    }

    fn remove_logs(&self, pruned: Vec<CheckRun>) {
        for run in pruned {
            let log = self.log_path(&run.id);
            if let Err(error) = std::fs::remove_file(&log)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(log = %log.display(), "removing an old check log: {error}");
            }
        }
    }

    async fn save(&self) -> Result<()> {
        crate::paths::write_atomic_async(
            &self.path,
            &serde_json::to_string(&self.runs)?,
            Some(0o600),
        )
        .await
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
