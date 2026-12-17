//! Recent check runs in `checks.json`: the last [`KEEP`] per worktree. The owner holds it
//! under one lock and saves after each change; a run's log lives beside it in `checks/`.

use super::{CheckRun, RunStatus};
use anyhow::{Context, Result};
use std::path::PathBuf;

/// Finished runs kept per worktree; unfinished ones are never pruned.
pub(crate) const KEEP: usize = 20;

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
        self.runs.push(run);
        self.prune();
        self.save().await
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
        self.prune();
        self.save().await?;
        Ok(true)
    }

    /// The run's whole output, beside `checks.json`.
    pub(crate) fn log_path(&self, id: &str) -> PathBuf {
        self.path.with_file_name("checks").join(format!("{id}.log"))
    }

    /// Drops the oldest finished runs of each worktree beyond [`KEEP`], with their logs.
    fn prune(&mut self) {
        self.runs
            .sort_by(|a, b| b.queued_ms.cmp(&a.queued_ms).then_with(|| b.id.cmp(&a.id)));
        let logs = self.path.with_file_name("checks");
        let mut seen: std::collections::HashMap<(String, String), usize> = Default::default();
        self.runs.retain(|run| {
            let count = seen
                .entry((run.project_id.clone(), run.worktree_id.clone()))
                .or_default();
            *count += 1;
            let keep = *count <= KEEP || !run.status.is_terminal();
            if !keep {
                let log = logs.join(format!("{}.log", run.id));
                if let Err(error) = std::fs::remove_file(&log)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(log = %log.display(), "removing an old check log: {error}");
                }
            }
            keep
        });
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
