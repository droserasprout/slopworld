//! Rebase's Git effects (SW-693, a flow's `wt.rebase(onto=)`): replay a worktree branch on
//! another commit, or report why not. Every command runs as an inspection (no hooks,
//! fsmonitor or forked helpers) through land's [`GitLog`]. `application/worktrees.rs` owns
//! selecting the record, the guards and the `worktree.rebased` event.
//!
//! Expected failures are outcomes, not errors: a dirty worktree, a detached HEAD, an unknown
//! target, a conflict and a timeout each return `ok: false` with the reason, and a stopped
//! replay is aborted so the worktree is left as it was (a timeout first lets Git remove its
//! lock files, and the files its stopped checkout had begun to add are removed). Commits are
//! rewritten unsigned: a signing helper cannot be forked under the restrictions, and
//! re-signing on land is the publisher's choice.
use super::land::GitLog;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;

/// Replaying many commits checks out each; bounded like land's merge.
const REBASE_TIMEOUT: Duration = Duration::from_secs(300);
/// After a timeout, how long Git gets to remove its lock files before the forced kill.
const REBASE_GRACE: Duration = Duration::from_secs(5);
/// Conflicting paths a refusal names.
const CONFLICT_LIMIT: usize = 20;

/// What a rebase did. `head` is the branch tip afterwards (unchanged when refused).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rebased {
    pub ok: bool,
    /// False when the branch already contained the target, or when refused.
    pub moved: bool,
    pub error: String,
    pub head: String,
}

impl Rebased {
    fn refused(head: String, error: impl Into<String>) -> Self {
        Self {
            ok: false,
            moved: false,
            error: error.into(),
            head,
        }
    }
}

/// Rebases the branch checked out in `worktree` onto `onto` (a branch, tag or commit as
/// the worktree's repository resolves it). Errors only when Git itself cannot run.
pub(crate) async fn rebase(log: &mut GitLog, worktree: &Path, onto: &str) -> Result<Rebased> {
    rebase_within(log, worktree, onto, REBASE_TIMEOUT).await
}

/// [`rebase`] with the replay bounded by `timeout`.
async fn rebase_within(
    log: &mut GitLog,
    worktree: &Path,
    onto: &str,
    timeout: Duration,
) -> Result<Rebased> {
    // Prepare: the tip, the branch and a clean tree.
    let head = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    if onto.is_empty() || onto.starts_with('-') {
        return Ok(Rebased::refused(
            head,
            format!("invalid rebase target {onto:?}"),
        ));
    }
    if super::land::symbolic_head(log, worktree).await?.is_none() {
        return Ok(Rebased::refused(head, "the worktree is not on a branch"));
    }
    let (dirty, more) = log.dirty(worktree).await?;
    if !dirty.is_empty() {
        let more = if more { ", ..." } else { "" };
        return Ok(Rebased::refused(
            head,
            format!(
                "the worktree has uncommitted changes: {}{more}",
                dirty.join(", ")
            ),
        ));
    }
    let target = format!("{onto}^{{commit}}");
    let resolved = log
        .run(
            worktree,
            &["rev-parse", "--verify", "--quiet", &target],
            Duration::from_secs(15),
            4096,
        )
        .await?;
    if resolved.exit != 0 {
        return Ok(Rebased::refused(
            head,
            format!("no commit {onto} to rebase onto"),
        ));
    }
    let target = resolved.stdout.trim().to_owned();

    // Validate: nothing to do when the branch already contains the target.
    if log
        .test(worktree, &["merge-base", "--is-ancestor", &target, &head])
        .await?
    {
        return Ok(Rebased {
            ok: true,
            moved: false,
            error: String::new(),
            head,
        });
    }

    replay(log, worktree, onto, &target, head, timeout).await
}

/// Commit: replays the branch at `head` onto `target` (the commit `onto` names); a conflict
/// or a timeout is aborted before returning.
async fn replay(
    log: &mut GitLog,
    worktree: &Path,
    onto: &str,
    target: &str,
    head: String,
    timeout: Duration,
) -> Result<Rebased> {
    let ran = log
        .run_with_grace(
            worktree,
            &[
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "rebase.autoStash=false",
                "-c",
                "core.editor=true",
                // Only the worktree's branch moves: with updateRefs Git would also move
                // other branches pointing into the replayed range, which the operation
                // neither selected nor reports.
                "-c",
                "rebase.updateRefs=false",
                "rebase",
                "--no-autostash",
                "--no-verify",
                target,
            ],
            timeout,
            Some(REBASE_GRACE),
            64 * 1024,
        )
        .await;
    let ran = match ran {
        Ok(ran) => ran,
        // Stopped mid-replay: the worktree may be detached with the rebase state left.
        Err(error) if error.is::<crate::process::TimedOut>() => {
            abort(log, worktree).await;
            remove_partial_checkout(log, worktree, &head, target).await;
            return Ok(Rebased::refused(
                head,
                format!(
                    "git rebase onto {onto} timed out after {}s",
                    timeout.as_secs()
                ),
            ));
        }
        Err(error) => {
            abort(log, worktree).await;
            return Err(error);
        }
    };
    if ran.exit != 0 {
        let stderr = log.last_stderr();
        let conflicts = conflicts(log, worktree).await;
        abort(log, worktree).await;
        let error = if conflicts.is_empty() {
            format!("git rebase onto {onto} failed: {stderr}")
        } else {
            format!("rebase onto {onto} conflicts in {}", conflicts.join(", "))
        };
        return Ok(Rebased::refused(head, error));
    }
    let after = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    Ok(Rebased {
        ok: true,
        moved: after != head,
        error: String::new(),
        head: after,
    })
}

/// Unmerged paths of a stopped rebase, at most `CONFLICT_LIMIT`.
async fn conflicts(log: &mut GitLog, worktree: &Path) -> Vec<String> {
    let listed = log
        .read(worktree, &["diff", "--name-only", "--diff-filter=U", "-z"])
        .await
        .unwrap_or_default();
    listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .take(CONFLICT_LIMIT)
        .map(str::to_owned)
        .collect()
}

/// After a replay stopped mid-checkout: files the target adds that Git had begun to write
/// and the abort left behind (they are untracked on the branch). The worktree was clean
/// before the rebase, so an untracked file at such a path is the stopped checkout's. A
/// failure is logged and leaves the file.
async fn remove_partial_checkout(log: &mut GitLog, worktree: &Path, head: &str, target: &str) {
    let added = log
        .read(
            worktree,
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--diff-filter=A",
                head,
                target,
            ],
        )
        .await;
    let untracked = log
        .read(
            worktree,
            &["ls-files", "-z", "--others", "--exclude-standard"],
        )
        .await;
    let (Ok(added), Ok(untracked)) = (added, untracked) else {
        tracing::warn!(worktree = %worktree.display(), "listing a stopped rebase's files failed");
        return;
    };
    let added: std::collections::HashSet<&str> =
        added.split('\0').filter(|path| !path.is_empty()).collect();
    for path in untracked.split('\0').filter(|path| added.contains(path)) {
        let file = worktree.join(path);
        if let Err(error) = std::fs::remove_file(&file) {
            tracing::warn!(file = %file.display(), "removing a stopped rebase's file: {error}");
            continue;
        }
        // Directories the checkout created for it, while empty.
        let mut parent = file.parent();
        while let Some(dir) = parent.filter(|dir| *dir != worktree) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
            parent = dir.parent();
        }
    }
}

/// Leaves the worktree as it was before the rebase. A failure is logged: the stopped
/// rebase stays for a person to resolve, and the next rebase refuses the dirty tree.
async fn abort(log: &mut GitLog, worktree: &Path) {
    let aborted = log
        .run(worktree, &["rebase", "--abort"], REBASE_TIMEOUT, 4096)
        .await;
    match aborted {
        Ok(ran) if ran.exit == 0 => {}
        Ok(_) => tracing::warn!(
            worktree = %worktree.display(),
            "git rebase --abort failed: {}",
            log.last_stderr()
        ),
        Err(error) => tracing::warn!(
            worktree = %worktree.display(),
            "git rebase --abort did not run: {error:#}"
        ),
    }
}

#[cfg(test)]
#[path = "rebase_tests.rs"]
pub(super) mod tests;
