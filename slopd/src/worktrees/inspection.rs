//! Checkout observations and revision verification; application owns listing assembly.
use super::{Worktree, WorktreePhase, git};
use anyhow::Result;
use std::path::Path;

/// Removal needs only an empty/nonempty answer, not a retained inventory of paths.
/// Collapse untracked directories and drain status with constant capture space;
/// ignored files still block deletion, and Git failures never imply cleanliness.
pub(super) async fn has_local_files(path: &Path) -> Result<bool> {
    let mut command = tokio::process::Command::from(super::repository_command(path, None));
    command.args([
        "status",
        "--porcelain=v1",
        "--untracked-files=normal",
        "--ignored",
        "--ignore-submodules=none",
    ]);
    let output = crate::process::run_bounded(
        &mut command,
        std::time::Duration::from_secs(30),
        crate::process::CaptureLimits {
            stdout: 1,
            stderr: 8192,
        },
    )
    .await?;
    anyhow::ensure!(
        output.status.success(),
        "Git status: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    anyhow::ensure!(
        !output.stderr_truncated,
        "Git status error output exceeded limit"
    );
    Ok(!output.stdout.is_empty())
}

pub(crate) async fn resolve_commit(path: &Path, revision: &str) -> Result<String> {
    git(
        path,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!(
                "{}^{{commit}}",
                if revision.is_empty() {
                    "HEAD"
                } else {
                    revision
                }
            ),
        ],
    )
    .await
}

/// Stream fixed-width index modes rather than retaining paths from a potentially huge index.
/// Keep the restricted Git command, deadline, and child cleanup through pipe failures.
pub(super) async fn contains_submodules(path: &Path) -> Result<bool> {
    use anyhow::{Context, bail};
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, BufReader};

    let mut command = tokio::process::Command::from(super::repository_command(path, None));
    let mut child = command
        .args(["ls-files", "--format=%(objectmode)"])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().context("capturing Git index modes")?;
    let stderr = child.stderr.take().context("capturing Git index errors")?;
    let collected = tokio::time::timeout(Duration::from_secs(30), async {
        let scan = async {
            let mut reader = BufReader::new(stdout);
            let mut mode = [0; 7];
            let mut found = false;
            while reader.read(&mut mode[..1]).await? != 0 {
                reader.read_exact(&mut mode[1..]).await?;
                anyhow::ensure!(mode[6] == b'\n', "invalid Git index mode");
                found |= &mode == b"160000\n";
            }
            Ok::<_, anyhow::Error>(found)
        };
        let (found, (stderr, truncated), status) = tokio::try_join!(
            scan,
            async { Ok(crate::process::read_bounded(stderr, 8192).await?) },
            async { Ok(child.wait().await?) },
        )?;
        if !status.success() {
            bail!("Git ls-files: {}", String::from_utf8_lossy(&stderr).trim());
        }
        anyhow::ensure!(!truncated, "Git output exceeded limit");
        Ok::<_, anyhow::Error>(found)
    })
    .await
    .unwrap_or_else(|_| Err(crate::process::TimedOut.into()));
    if collected.is_err() {
        drop(child.kill().await);
        drop(child.wait().await);
    }
    collected
}

/// Project observed failures without changing the durable record.
pub(crate) async fn inspect(w: &mut Worktree) -> (String, String) {
    // Startup recovery settles every persisted `Allocating` record, so one seen at run
    // time is a creation still in progress: its directory and Git metadata may not
    // exist yet, and neither is a failure. Git would walk up from its empty directory
    // and report the enclosing checkout's HEAD, so do not ask it.
    if w.phase == WorktreePhase::Allocating {
        return (String::new(), String::new());
    }
    let path = Path::new(&w.path);
    // Boxed so joining both children does not double every caller's future.
    let (head, branch) = tokio::join!(
        Box::pin(git(path, &["rev-parse", "--verify", "HEAD"])),
        Box::pin(git(path, &["symbolic-ref", "--quiet", "--short", "HEAD"])),
    );
    let (head, branch) = (head.unwrap_or_default(), branch.unwrap_or_default());
    if w.phase == WorktreePhase::Relocating {
        // The persisted error includes both source and destination; preserve it.
    } else if w.phase == WorktreePhase::Removing {
        // Its removal deletes the checkout outside every guard; the directory going is expected.
    } else if !path.is_dir() {
        w.phase = WorktreePhase::Error;
        w.error =
            "The checkout directory is missing. Retry manual removal to reconcile its record."
                .into();
    } else if w.managed && path.file_name().and_then(|s| s.to_str()) != Some(&w.name) {
        w.phase = WorktreePhase::Error;
        w.error = "The managed checkout path does not match its recorded name.".into();
    }
    (branch, head)
}

#[cfg(test)]
#[path = "inspection_tests.rs"]
mod tests;
