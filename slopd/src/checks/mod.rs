//! Project checks: run records, which checks a change needs, and the runner.
//!
//! A check is a command from the daemon config (never from checkout files) that runs as
//! `sh -c COMMAND` in a headless sandbox over one worktree (`sandbox::prepare_check`).
//! `store.rs` keeps the recent runs, `runner.rs` runs one process with its time limit and
//! verifies afterwards that it left the tracked files alone. `application/checks.rs`
//! coordinates: permissions, the slot that serialises runs, and the background task.
//! A passed run is evidence for one tree, not a security boundary: the branch can edit
//! what the check runs, which `inputs_changed` flags.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) mod runner;
pub(crate) mod store;
pub(crate) mod tree;

/// Why a run started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Trigger {
    #[default]
    Manual,
    Finish,
    Land,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RunStatus {
    #[default]
    Queued,
    Running,
    Passed,
    Failed,
    TimedOut,
    Canceled,
    /// The daemon stopped while the run was queued or running.
    Interrupted,
}

impl RunStatus {
    pub(crate) fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }

    /// The wire name, as serde writes it.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Canceled => "canceled",
            Self::Interrupted => "interrupted",
        }
    }
}

/// One run of one check against one worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CheckRun {
    pub id: String,
    /// The first run of the request that queued this one: a waiter reads all of them.
    #[serde(default)]
    pub round: String,
    pub project_id: String,
    pub worktree_id: String,
    /// HEAD before the run.
    pub head: String,
    /// `HEAD^{tree}` when the worktree was clean before the run; empty otherwise, so a
    /// dirty run never vouches for a commit.
    pub tree: String,
    pub check: String,
    pub command_sha: String,
    pub trigger: Trigger,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    pub queued_ms: u64,
    #[serde(default)]
    pub started_ms: u64,
    #[serde(default)]
    pub ended_ms: u64,
    /// The last [`TAIL_BYTES`] of output.
    #[serde(default)]
    pub tail: String,
    #[serde(default)]
    pub inputs_changed: bool,
    /// Why the run failed beyond its exit code.
    #[serde(default)]
    pub detail: String,
}

/// How much output a run record keeps; the whole output stays in the run's log file.
pub(crate) const TAIL_BYTES: usize = 64 * 1024;

pub(crate) fn command_sha(command: &str) -> String {
    Sha256::digest(command.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a change to `changed` needs a check with these path prefixes. A check with no
/// prefixes is needed by any change; an empty change needs nothing.
pub(crate) fn needed(prefixes: &[String], changed: &[String]) -> bool {
    !changed.is_empty()
        && (prefixes.is_empty()
            || changed.iter().any(|path| {
                prefixes
                    .iter()
                    .any(|prefix| path.starts_with(prefix.trim_start_matches("./")))
            }))
}

/// The branch changed what checks run: the justfile, `just/` recipes, or a manifest.
pub(crate) fn inputs_changed(changed: &[String]) -> bool {
    changed.iter().any(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        matches!(
            name,
            "justfile" | "Justfile" | "Cargo.toml" | "package.json"
        ) || path.starts_with("just/")
    })
}

/// Whether a check vouches for a tree that land would publish.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CheckState {
    Passed,
    /// Needed, with no passed run on this tree and command.
    Missing,
    NotNeeded,
}

/// One check judged against a tree: a passed run counts only with the same worktree, the
/// same tree (recorded only for clean runs) and the same command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Verdict {
    pub name: String,
    pub state: CheckState,
    /// The passed run, else the newest run of the check on this worktree.
    pub run: String,
    /// That run's status; empty when the check never ran here.
    pub run_status: String,
}

/// `runs` are the worktree's runs, newest first.
pub(crate) fn verdicts(
    checks: &[crate::config::CheckCfg],
    changed: &[String],
    tree: &str,
    runs: &[CheckRun],
) -> Vec<Verdict> {
    checks
        .iter()
        .map(|check| {
            let sha = command_sha(&check.command);
            let mine = || runs.iter().filter(|run| run.check == check.name);
            let passed = mine().find(|run| {
                run.status == RunStatus::Passed
                    && !tree.is_empty()
                    && run.tree == tree
                    && run.command_sha == sha
            });
            let shown = passed.or_else(|| mine().next());
            let state = if !needed(&check.paths, changed) {
                CheckState::NotNeeded
            } else if passed.is_some() {
                CheckState::Passed
            } else {
                CheckState::Missing
            };
            Verdict {
                name: check.name.clone(),
                state,
                run: shown.map(|run| run.id.clone()).unwrap_or_default(),
                run_status: shown.map_or("", |run| run.status.as_str()).to_owned(),
            }
        })
        .collect()
}

/// The verdict on a run that ended: a passing exit still fails when the check moved HEAD
/// or changed tracked files, so a check cannot fix (or hide) what it was asked to judge.
pub(crate) fn judge(
    ended: runner::Ended,
    before: &tree::Snapshot,
    after: Option<&tree::Snapshot>,
) -> (RunStatus, Option<i32>, String) {
    use runner::Ended;
    match ended {
        Ended::TimedOut => (
            RunStatus::TimedOut,
            None,
            "the check ran out of time".into(),
        ),
        Ended::Canceled => (RunStatus::Canceled, None, String::new()),
        Ended::Exited(exit) => {
            let changed = match after {
                None => Some("could not read the worktree after the check"),
                Some(after) if after.head != before.head => Some("check moved HEAD"),
                Some(after)
                    if after.tracked != before.tracked || after.contents != before.contents =>
                {
                    Some("check changed tracked files")
                }
                Some(_) => None,
            };
            match (exit, changed) {
                (_, Some(detail)) => (RunStatus::Failed, exit, detail.into()),
                (Some(0), None) => (RunStatus::Passed, exit, String::new()),
                (Some(code), None) => (RunStatus::Failed, exit, format!("exit {code}")),
                (None, None) => (RunStatus::Failed, None, "killed by a signal".into()),
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
