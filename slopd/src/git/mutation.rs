//! Execute explicit user mutations with literal repository-relative arguments.
use crate::shared::wire::{GitSelection, git_mutation_req::Operation};
use anyhow::{Context, Result, ensure};
use std::{path::Path, time::Duration};

/// Which renames also act on their old path. Values index the porcelain status pair.
#[derive(Clone, Copy, PartialEq)]
enum RenameSources {
    Staged = 0,
    Worktree = 1,
}

async fn selected(
    root: &Path,
    selection: &GitSelection,
    sources: Option<RenameSources>,
) -> Result<Vec<String>> {
    let path = &selection.path;
    ensure!(
        !path.is_empty() && path.split('/').all(|p| !matches!(p, "" | "." | "..")),
        "invalid relative Git path"
    );
    let (rows, truncated) = super::status_rows(root).await?;
    let mut matched = false;
    let mut paths = vec![path.clone()];
    for row in rows {
        let relevant = match &selection.status {
            Some(status) => row.path == *path && row.status == *status,
            None => Path::new(&row.path).starts_with(path) && row.path != *path,
        };
        if relevant {
            matched = true;
            if sources.is_some_and(|side| row.status.as_bytes().get(side as usize) == Some(&b'R'))
                && let Some(source) = row.source
            {
                paths.push(source);
            }
        }
    }
    ensure!(matched, "Git status changed. Review the selection again.");
    ensure!(
        !(sources == Some(RenameSources::Staged) && truncated && selection.status.is_none()),
        "Select individual files to unstage in a truncated tree."
    );
    Ok(paths)
}

/// How long a mutation may run, and how long git and its hooks get to clean up after SIGTERM.
/// Commits run the repository's hooks (linters, tests, signing), so they get minutes.
#[derive(Clone, Copy, Debug)]
struct Deadline {
    timeout: Duration,
    grace: Duration,
}

impl Deadline {
    fn for_operation(operation: &Operation) -> Self {
        let timeout = match operation {
            Operation::Commit(_) => Duration::from_secs(15 * 60),
            // `git add` and `git reset` walk the whole tree in large checkouts.
            _ => Duration::from_secs(3 * 60),
        };
        Self {
            timeout,
            grace: Duration::from_secs(10),
        }
    }
}

/// Hook output reaches git's stderr; keep enough of it to explain a rejected commit.
const STDERR_LIMIT: usize = 16 * 1024;

pub(crate) async fn execute(dir: &Path, expected: &str, operation: Operation) -> Result<()> {
    let deadline = Deadline::for_operation(&operation);
    execute_within(dir, expected, operation, deadline).await
}

async fn execute_within(
    dir: &Path,
    expected: &str,
    operation: Operation,
    deadline: Deadline,
) -> Result<()> {
    let root = super::toplevel(dir)
        .await?
        .context("checkout is not a repository")?;
    ensure!(root == Path::new(expected), "repository root changed");
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C")
        .arg(&root)
        .arg("--literal-pathspecs")
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(test)]
    crate::test_support::isolate_git(cmd.as_std_mut());
    match operation {
        Operation::StageAll(_) => {
            cmd.args(["add", "--all"]);
        }
        Operation::Stage(row) => {
            cmd.args(["add", "--"])
                .args(selected(&root, &row, Some(RenameSources::Worktree)).await?);
        }
        Operation::Unstage(_) | Operation::UnstageAll(_) => {
            let paths = if let Operation::Unstage(row) = operation {
                selected(&root, &row, Some(RenameSources::Staged)).await?
            } else {
                vec![".".into()]
            };
            if super::head_exists(&root).await? {
                cmd.arg("reset");
            } else {
                cmd.args(["rm", "--cached", "-rf"]);
            }
            cmd.arg("--").args(paths);
        }
        Operation::Commit(message) => {
            ensure!(!message.trim().is_empty(), "empty commit message");
            cmd.args(["commit", "-m", &message, "--"]);
        }
        Operation::Discard(row) => {
            let status = row.status.as_deref().context("discard requires a file")?;
            ensure!(
                status == "??"
                    || matches!(
                        status.as_bytes(),
                        [
                            b' ' | b'M' | b'A' | b'R' | b'C' | b'T' | b'D',
                            b'M' | b'D' | b'T'
                        ]
                    ) && !matches!(status, "DD"),
                "cannot discard this status"
            );
            let paths = selected(&root, &row, None).await?;
            ensure!(
                !root
                    .join(&row.path)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir()),
                "cannot discard a directory"
            );
            if status == "??" {
                // Exclude directories at the selected depth even if a file becomes
                // a directory between inspection and Git walking the path.
                let directory_pattern = "/*".repeat(row.path.split('/').count()) + "/";
                cmd.args(["clean", "-f", "-e", &directory_pattern]);
            } else {
                cmd.args(["restore", "--worktree"]);
            }
            cmd.arg("--").args(paths);
        }
    }
    let out = crate::process::run_bounded_graceful(
        &mut cmd,
        deadline.timeout,
        deadline.grace,
        crate::process::CaptureLimits {
            stdout: 4096,
            stderr: STDERR_LIMIT,
        },
    )
    .await
    .map_err(|error| {
        if error.is::<crate::process::TimedOut>() {
            error.context(format!(
                "Git did not finish within {} s; it was stopped",
                deadline.timeout.as_secs()
            ))
        } else {
            error
        }
    })?;
    ensure!(
        out.status.success(),
        "Git failed: {}{}",
        String::from_utf8_lossy(&out.stderr).trim(),
        if out.stderr_truncated { " …" } else { "" }
    );
    Ok(())
}

#[cfg(test)]
#[path = "mutation_tests.rs"]
mod tests;
