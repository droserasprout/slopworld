//! One `git check-ignore` question for paths below a folder. The Files listing
//! (`files/browse.rs`) asks about one folder's entries, and the checkout watcher
//! (`git/watch.rs`) asks about folders below the checkout root. Both share the input
//! encoding, the exit-status rule and the output parsing here, so they cannot drift apart.

use std::path::Path;
use std::time::Duration;

/// The paths Git ignores among `paths`, each relative to `dir` and returned as it was given,
/// or `None` when Git cannot tell: Git missing, `dir` outside a repository, a timeout,
/// output that overflowed or does not parse. A partial answer is never returned, since
/// applying one could hide entries that are not ignored.
///
/// A trailing slash on a path lets folder-only rules match a folder that is gone.
pub(crate) async fn ignored<'a>(
    dir: &Path,
    paths: impl IntoIterator<Item = &'a [u8]>,
    timeout: Duration,
) -> Option<Vec<Vec<u8>>> {
    let mut input = Vec::new();
    for path in paths {
        // check-ignore reads its input as pathspecs: a leading colon would be pathspec
        // magic, so `:(top)x` would name a path at the repository root and an unsupported
        // `:!x` would fail the whole question.
        input.extend_from_slice(PREFIX);
        input.extend_from_slice(path);
        input.push(0);
    }
    if input.is_empty() {
        return Some(Vec::new());
    }

    let mut command = super::inspection_command(dir);
    command
        .args(["check-ignore", "--stdin", "-z"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdout(std::process::Stdio::piped());
    let output = crate::process::run_bounded_with_stdin(
        &mut command,
        &input,
        timeout,
        crate::process::CaptureLimits {
            // `check-ignore -z` echoes a subset of the request, so retaining at most the
            // whole request is enough while the helper drains an unexpectedly verbose Git.
            stdout: input.len(),
            stderr: 16 * 1024,
        },
    )
    .await
    .ok()?;
    // Exit status 1 means that nothing matched.
    if !matches!(output.status.code(), Some(0 | 1))
        || output.stdout_truncated
        || output.stderr_truncated
    {
        return None;
    }
    parse(&output.stdout)
}

const PREFIX: &[u8] = b"./";

/// Split the NUL-terminated echo and take back the prefix each path was sent with.
fn parse(stdout: &[u8]) -> Option<Vec<Vec<u8>>> {
    if stdout.is_empty() {
        return Some(Vec::new());
    }
    stdout
        .strip_suffix(&[0])?
        .split(|&byte| byte == 0)
        .map(|echo| echo.strip_prefix(PREFIX).map(<[u8]>::to_vec))
        .collect()
}

#[cfg(test)]
#[path = "ignore_tests.rs"]
mod tests;
