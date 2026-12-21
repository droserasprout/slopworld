//! Bounded child I/O, cancellation, termination, and reaping; callers own command policy.

use std::io;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

pub(crate) struct CaptureLimits {
    pub(crate) stdout: usize,
    pub(crate) stderr: usize,
}

#[derive(Debug)]
pub(crate) struct BoundedOutput {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) stdout_truncated: bool,
    pub(crate) stderr_truncated: bool,
    /// The child closed stdin before taking all input (only with
    /// [`run_bounded_with_stdin_until_exit`]; elsewhere that is an error).
    pub(crate) stdin_broken: bool,
}

#[derive(Debug)]
pub(crate) struct TimedOut;

impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("process timed out")
    }
}

impl std::error::Error for TimedOut {}

/// Start a child with isolated standard streams.
/// Drain both bounded outputs. Reap the child.
/// Callers decide what its exit status and truncation mean to their operation.
pub(crate) async fn run_bounded(
    command: &mut Command,
    timeout: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    run_bounded_with_input(command, None, timeout, limits).await
}

/// Start a child with supplied stdin. Drain both bounded outputs. Reap the child.
/// Write input and drain output concurrently.
/// This prevents deadlock when the child fills stdout while it still consumes stdin.
pub(crate) async fn run_bounded_with_stdin(
    command: &mut Command,
    input: &[u8],
    timeout: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    run_bounded_with_input(command, Some(input), timeout, limits).await
}

/// Like [`run_bounded`], but on timeout first send SIGTERM to the process group and give it
/// `grace` to clean up (lock files, stashes) before SIGKILL. Dropping the future still kills
/// at once; callers that must not be canceled run it in their own task.
pub(crate) async fn run_bounded_graceful(
    command: &mut Command,
    timeout: Duration,
    grace: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    let child = spawn_child(command, false)?;
    capture_child_with_grace(child, None, timeout, Some(grace), limits, false).await
}

/// Like [`run_bounded_with_stdin`], but a child that exits before reading all input is still
/// reaped and reported (`stdin_broken`, with its exit status) instead of failing the call:
/// the caller needs to know how the child died.
pub(crate) async fn run_bounded_with_stdin_until_exit(
    command: &mut Command,
    input: &[u8],
    timeout: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    let child = spawn_child(command, true)?;
    capture_child_with_grace(child, Some(input), timeout, None, limits, true).await
}

async fn run_bounded_with_input(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    let child = spawn_child(command, input.is_some())?;
    capture_child(child, input, timeout, limits).await
}

/// Keep the process group alive as an identity until cleanup or successful reaping.
/// Dropping a canceled capture kills descendants before Tokio drops/reaps the leader.
struct ChildGroup {
    child: tokio::process::Child,
    group: Option<i32>,
}

impl ChildGroup {
    fn terminate(&mut self) {
        if let Some(group) = self.group.take() {
            signal_group(group, nix::libc::SIGKILL);
        }
    }
}

/// Signal a process group whose leader has not been reaped yet, so the ID is still ours.
pub(crate) fn signal_group(group: i32, signal: nix::libc::c_int) {
    // SAFETY: the positive ID was obtained from our child, which starts its
    // own process group. A negative PID signals only that process group.
    let result = unsafe { nix::libc::kill(-group, signal) };
    if result != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(nix::libc::ESRCH) {
            tracing::warn!(%error, group, signal, "could not signal child process group");
        }
    }
}

impl Drop for ChildGroup {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn spawn_child(command: &mut Command, with_input: bool) -> Result<ChildGroup> {
    let child = command
        .process_group(0)
        .kill_on_drop(true)
        .stdin(if with_input {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let group = child.id().and_then(|id| i32::try_from(id).ok());
    Ok(ChildGroup { child, group })
}

async fn capture_child(
    owned: ChildGroup,
    input: Option<&[u8]>,
    timeout: Duration,
    limits: CaptureLimits,
) -> Result<BoundedOutput> {
    capture_child_with_grace(owned, input, timeout, None, limits, false).await
}

/// `grace`: on timeout, SIGTERM the group and keep draining this long before SIGKILL.
async fn capture_child_with_grace(
    mut owned: ChildGroup,
    input: Option<&[u8]>,
    timeout: Duration,
    grace: Option<Duration>,
    limits: CaptureLimits,
    allow_broken_stdin: bool,
) -> Result<BoundedOutput> {
    let group = owned.group;
    let child = &mut owned.child;
    let stdout = child.stdout.take().context("capturing stdout")?;
    let stderr = child.stderr.take().context("capturing stderr")?;
    let stdin = child.stdin.take();
    if input.is_some() && stdin.is_none() {
        owned.terminate();
        drop(owned.child.wait().await);
        anyhow::bail!("capturing stdin");
    }

    // `true` when the child closed stdin early and the caller allows it.
    let write_stdin = async move {
        match (stdin, input) {
            (Some(mut stdin), Some(input)) => match stdin.write_all(input).await {
                Ok(()) => Ok(false),
                Err(error) if allow_broken_stdin && error.kind() == io::ErrorKind::BrokenPipe => {
                    Ok(true)
                }
                Err(error) => Err(anyhow::Error::from(error)),
            },
            (Some(_), None) | (None, None) => Ok(false),
            (None, Some(_)) => anyhow::bail!("capturing stdin"),
        }
    };

    // `reaped`: the leader was waited for, so its group ID may already be reused.
    let (result, reaped) = {
        let collect = async {
            // Stop waiting as soon as any pipe fails; the outer owner terminates and reaps.
            let (stdout, stderr, stdin_broken) = tokio::try_join!(
                async {
                    read_bounded(stdout, limits.stdout)
                        .await
                        .map_err(anyhow::Error::from)
                },
                async {
                    read_bounded(stderr, limits.stderr)
                        .await
                        .map_err(anyhow::Error::from)
                },
                write_stdin,
            )?;
            // Do not reap the leader while descendants still hold the pipes. Keeping
            // its PID reserved makes process-group cleanup safe even after it exits.
            let status = child.wait().await?;
            let (stdout, stdout_truncated) = stdout;
            let (stderr, stderr_truncated) = stderr;
            Ok::<_, anyhow::Error>(BoundedOutput {
                status,
                stdout,
                stderr,
                stdout_truncated,
                stderr_truncated,
                stdin_broken,
            })
        };
        tokio::pin!(collect);
        match tokio::time::timeout(timeout, &mut collect).await {
            Ok(result) => {
                let reaped = result.is_ok();
                (result, reaped)
            }
            Err(_timeout) => {
                let mut reaped = false;
                if let (Some(grace), Some(group)) = (grace, group) {
                    // Let the child and its hooks release locks before the forced kill.
                    signal_group(group, nix::libc::SIGTERM);
                    reaped = matches!(tokio::time::timeout(grace, &mut collect).await, Ok(Ok(_)));
                }
                (Err(anyhow::Error::new(TimedOut)), reaped)
            }
        }
    };
    if reaped {
        // No await between reaping and disarming the now-reusable group identity.
        owned.group = None;
    } else if result.is_err() {
        owned.terminate();
        drop(owned.child.wait().await);
    }
    result
}

/// Read to EOF while retaining only the configured prefix.
/// Continue draining after the prefix to prevent the child's pipe from filling.
/// A full pipe can cause deadlock before `wait` completes.
pub(crate) async fn read_bounded<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::with_capacity(limit.min(4096));
    let mut truncated = false;
    let mut buffer = [0u8; 4096];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let room = limit.saturating_sub(output.len());
        let take = room.min(read);
        output.extend(buffer.iter().take(take).copied());
        if take < read {
            truncated = true;
        }
    }
    Ok((output, truncated))
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;
