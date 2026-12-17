//! Git around a check run, read with the inspection restrictions: the snapshot taken before
//! and after (a check must leave HEAD and the tracked files alone, and only a clean
//! worktree's tree counts), and the paths a worktree changes, which decide what is needed.

use crate::worktrees::land::GitLog;
use anyhow::Result;
use std::path::Path;

/// HEAD, the tracked-file status, and the tree when nothing at all was changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub head: String,
    /// `git status --porcelain --untracked-files=no`: what a check must not change.
    pub tracked: String,
    /// `HEAD^{tree}` when the worktree had no changes, untracked files included.
    pub tree: Option<String>,
}

pub(crate) async fn snapshot(worktree: &Path) -> Result<Snapshot> {
    let mut log = GitLog::default();
    let head = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    let tracked = log
        .read(
            worktree,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=none",
            ],
        )
        .await?;
    let untracked = log
        .read(
            worktree,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
        )
        .await?;
    let tree = if untracked.is_empty() {
        Some(
            log.read(worktree, &["rev-parse", "--verify", "HEAD^{tree}"])
                .await?,
        )
    } else {
        None
    };
    Ok(Snapshot {
        head,
        tracked,
        tree,
    })
}

/// The paths the worktree changes against the checkout's branch: the commits since their
/// merge base, then uncommitted and untracked files.
pub(crate) async fn changed_paths(checkout: &Path, worktree: &Path) -> Result<Vec<String>> {
    let mut log = GitLog::default();
    let tip = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    let target = log
        .read(checkout, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    let base = log.read(checkout, &["merge-base", &target, &tip]).await?;
    let mut paths: Vec<String> = log
        .read(
            checkout,
            &["diff", "--name-only", "-z", "--no-renames", &base, &tip],
        )
        .await?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    let status = log
        .read(
            worktree,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
            ],
        )
        .await?;
    for entry in status.split('\0').filter(|entry| !entry.is_empty()) {
        paths.push(entry.get(3..).unwrap_or(entry).to_owned());
    }
    paths.sort();
    paths.dedup();
    Ok(paths)
}
