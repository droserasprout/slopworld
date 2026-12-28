//! Run one check process: output to its log file, the time limit and cancellation by
//! killing its process group, and the tail kept in the run record. The sandbox plan comes
//! from `sandbox::prepare_check`; tests run plain commands through the same path.

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// What one run executes. `secrets` is the sandbox descriptor file the launcher reads and
/// deletes first; it is written just before the spawn and discarded if the spawn fails.
pub(crate) struct Job {
    pub argv: Vec<String>,
    pub secrets: Option<crate::sandbox::LaunchSecrets>,
    pub cwd: PathBuf,
    pub log: PathBuf,
    pub timeout: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// The exit code; `None` when a signal ended it.
    Exited(Option<i32>),
    TimedOut,
    Canceled,
}

/// Starts the job in its own process group and waits for it, the time limit or `cancel`.
/// On the limit or cancellation the whole group is killed before the leader is reaped. A job
/// canceled while it was prepared never starts.
pub(crate) async fn execute(
    job: Job,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<Ended> {
    let Some((program, args)) = job.argv.split_first() else {
        anyhow::bail!("the check has no command");
    };
    if let Some(parent) = job.log.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let log = std::fs::File::create(&job.log)
        .with_context(|| format!("creating {}", job.log.display()))?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(&job.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .process_group(0)
        .kill_on_drop(true);
    if let Some(secrets) = &job.secrets {
        secrets.write().await?;
    }
    if *cancel.borrow() {
        if let Some(secrets) = &job.secrets {
            secrets.discard();
        }
        return Ok(Ended::Canceled);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            if let Some(secrets) = &job.secrets {
                secrets.discard();
            }
            return Err(error).with_context(|| format!("starting {program}"));
        }
    };
    let group = child.id().and_then(|id| i32::try_from(id).ok());
    let stop = |ended: Ended| {
        if let Some(group) = group {
            crate::process::signal_group(group, nix::libc::SIGKILL);
        }
        ended
    };
    let ended = tokio::select! {
        status = child.wait() => Ended::Exited(status?.code()),
        () = tokio::time::sleep(job.timeout) => stop(Ended::TimedOut),
        // A dropped sender cancels too: nobody is left to want the result.
        _ = cancel.wait_for(|canceled| *canceled) => stop(Ended::Canceled),
    };
    if !matches!(ended, Ended::Exited(_)) {
        child.wait().await?;
    }
    if let Some(secrets) = &job.secrets {
        // The launcher deletes it; this covers a launcher that never ran.
        secrets.discard();
    }
    Ok(ended)
}

/// The last `limit` bytes of the log, decoded lossily (a cut character becomes U+FFFD).
pub(crate) async fn tail(log: &std::path::Path, limit: usize) -> Result<(String, bool)> {
    let mut file = match tokio::fs::File::open(log).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((String::new(), false));
        }
        Err(error) => return Err(error.into()),
    };
    let length = file.metadata().await?.len();
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    let start = length.saturating_sub(limit);
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).await?;
    Ok((String::from_utf8_lossy(&bytes).into_owned(), start > 0))
}

#[cfg(test)]
#[path = "runner_tests.rs"]
mod tests;
