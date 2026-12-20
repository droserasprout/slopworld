//! Rebase's Git effects (SW-693, a flow's `wt.rebase(onto=)`): replay a worktree branch on
//! another commit, or report why not. Every command runs as an inspection (no hooks,
//! fsmonitor or forked helpers) through land's [`GitLog`]. `application/worktrees.rs` owns
//! selecting the record, the guards and the `worktree.rebased` event.
//!
//! Expected failures are outcomes, not errors: a dirty worktree, a detached HEAD, an unknown
//! target and a conflict each return `ok: false` with the reason, and a conflict is aborted
//! so the worktree is left as it was. Commits are rewritten unsigned: a signing helper
//! cannot be forked under the restrictions, and land re-signing is the publisher's choice.
use super::land::GitLog;
use anyhow::Result;
use std::path::Path;
use std::time::Duration;

/// Replaying many commits checks out each; bounded like land's merge.
const REBASE_TIMEOUT: Duration = Duration::from_secs(300);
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

    // Commit: replay the branch; a conflict is aborted before returning.
    let ran = log
        .run(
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
                "rebase",
                "--no-autostash",
                "--no-verify",
                &target,
            ],
            REBASE_TIMEOUT,
            64 * 1024,
        )
        .await?;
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
mod tests;
