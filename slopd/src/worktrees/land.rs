//! Land's Git effects: the readiness reads, the fast-forward of the original checkout's
//! branch, and the sweep of ignored output before removal. Every command runs as an
//! inspection (no hooks, fsmonitor or forked helpers) and is recorded in a `GitLog`, so a
//! failed land can be read without a host shell. `application/landing.rs` owns policy and
//! the board and session steps; `checkout.rs` owns the removal that follows.
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// Reads are short; the fast-forward checks out the changed files of a large tree.
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const MERGE_TIMEOUT: Duration = Duration::from_secs(120);
/// After a merge timeout, how long Git gets to remove its lock files before the forced kill.
const MERGE_GRACE: Duration = Duration::from_secs(5);
/// The commits a reply lists; the count is reported separately.
pub(crate) const COMMIT_LIMIT: usize = 100;
/// Dirty paths a blocker names.
pub(crate) const PATH_LIMIT: usize = 20;
const STDERR_TAIL: usize = 2048;

/// One Git command land ran. `exit` is -1 when Git did not start or was stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct GitCall {
    pub cwd: String,
    pub argv: Vec<String>,
    pub exit: i32,
    pub stderr_tail: String,
}

/// The Git commands of one land step, in order.
#[derive(Debug, Default)]
pub(crate) struct GitLog {
    calls: Vec<GitCall>,
}

/// `stdout` is text with undecodable bytes replaced, unless the caller asked for `Vec<u8>`.
pub(super) struct Ran<T = String> {
    pub(super) exit: i32,
    pub(super) stdout: T,
    pub(super) truncated: bool,
}

impl GitLog {
    pub(crate) fn take(&mut self) -> Vec<GitCall> {
        std::mem::take(&mut self.calls)
    }

    /// The stderr tail of the last command, for an error message.
    pub(super) fn last_stderr(&self) -> String {
        self.calls
            .last()
            .map(|call| call.stderr_tail.clone())
            .unwrap_or_default()
    }

    /// Run Git in `cwd` under the inspection restrictions.
    pub(super) async fn run(
        &mut self,
        cwd: &Path,
        args: &[&str],
        timeout: Duration,
        stdout_limit: usize,
    ) -> Result<Ran> {
        self.run_with_grace(cwd, args, timeout, None, stdout_limit)
            .await
    }

    /// [`run`](Self::run); with `grace`, a timeout first sends SIGTERM and waits that long,
    /// so Git removes its lock files before the forced kill.
    pub(super) async fn run_with_grace(
        &mut self,
        cwd: &Path,
        args: &[&str],
        timeout: Duration,
        grace: Option<Duration>,
        stdout_limit: usize,
    ) -> Result<Ran> {
        let ran = self
            .run_raw(cwd, args, timeout, grace, stdout_limit)
            .await?;
        Ok(Ran {
            exit: ran.exit,
            stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
            truncated: ran.truncated,
        })
    }

    async fn run_raw(
        &mut self,
        cwd: &Path,
        args: &[&str],
        timeout: Duration,
        grace: Option<Duration>,
        stdout_limit: usize,
    ) -> Result<Ran<Vec<u8>>> {
        let mut call = GitCall {
            cwd: cwd.to_string_lossy().into_owned(),
            argv: std::iter::once("git")
                .chain(args.iter().copied())
                .map(str::to_owned)
                .collect(),
            exit: -1,
            stderr_tail: String::new(),
        };
        let result = async {
            let mut command = tokio::process::Command::from(super::repository_command(cwd));
            command.args(args).env("GIT_MERGE_AUTOEDIT", "no");
            let limits = crate::process::CaptureLimits {
                stdout: stdout_limit,
                stderr: 16 * 1024,
            };
            match grace {
                Some(grace) => {
                    crate::process::run_bounded_graceful(&mut command, timeout, grace, limits).await
                }
                None => crate::process::run_bounded(&mut command, timeout, limits).await,
            }
        }
        .await;
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                call.stderr_tail = format!("{error:#}");
                self.calls.push(call);
                return Err(error);
            }
        };
        call.exit = output.status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let skip = stderr.chars().count().saturating_sub(STDERR_TAIL);
        call.stderr_tail = stderr.chars().skip(skip).collect();
        self.calls.push(call);
        Ok(Ran {
            exit: output.status.code().unwrap_or(-1),
            stdout: output.stdout,
            truncated: output.stdout_truncated,
        })
    }

    /// A read that must succeed; its output without the trailing newline.
    pub(crate) async fn read(&mut self, cwd: &Path, args: &[&str]) -> Result<String> {
        let output = self.read_raw(cwd, args).await?;
        let text = String::from_utf8_lossy(&output);
        Ok(text.trim_end_matches('\n').to_owned())
    }

    /// [`read`](Self::read) byte for byte, for paths that are opened: a file name may not be
    /// UTF-8, and its decoded form names another file or none.
    pub(crate) async fn read_raw(&mut self, cwd: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let ran = self
            .run_raw(cwd, args, READ_TIMEOUT, None, 1024 * 1024)
            .await?;
        let stderr = self
            .calls
            .last()
            .map(|call| call.stderr_tail.clone())
            .unwrap_or_default();
        ensure!(
            ran.exit == 0,
            "git {}: {stderr}",
            args.first().copied().unwrap_or("")
        );
        ensure!(!ran.truncated, "Git output exceeded limit");
        Ok(ran.stdout)
    }

    /// A yes/no question Git answers with exit 0 or 1, such as `merge-base --is-ancestor`.
    pub(super) async fn test(&mut self, cwd: &Path, args: &[&str]) -> Result<bool> {
        let ran = self.run(cwd, args, READ_TIMEOUT, 4096).await?;
        match ran.exit {
            0 => Ok(true),
            1 => Ok(false),
            _ => bail!(
                "git {}: {}",
                args.first().copied().unwrap_or(""),
                self.calls
                    .last()
                    .map(|call| call.stderr_tail.as_str())
                    .unwrap_or("")
            ),
        }
    }

    /// Changed tracked and untracked paths (ignored files excluded), at most `PATH_LIMIT`,
    /// and whether there are more.
    pub(super) async fn dirty(&mut self, cwd: &Path) -> Result<(Vec<String>, bool)> {
        let ran = self
            .run(
                cwd,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=normal",
                    "--ignore-submodules=none",
                ],
                READ_TIMEOUT,
                64 * 1024,
            )
            .await?;
        ensure!(
            ran.exit == 0,
            "git status failed in {}: {}. Land runs Git without hooks or helpers, so a \
             repository that needs filter or LFS drivers must be merged by hand.",
            cwd.display(),
            self.calls
                .last()
                .map(|call| call.stderr_tail.as_str())
                .unwrap_or("")
        );
        let mut paths = Vec::new();
        let mut entries = ran.stdout.split('\0').filter(|entry| !entry.is_empty());
        while let Some(entry) = entries.next() {
            // A rename or copy, staged or not, is followed by its source path, which is not
            // a new entry.
            let mut status = entry.bytes().take(2);
            if status.any(|state| matches!(state, b'R' | b'C')) {
                entries.next();
            }
            paths.push(entry.get(3..).unwrap_or(entry).to_owned());
        }
        let more = ran.truncated || paths.len() > PATH_LIMIT;
        paths.truncate(PATH_LIMIT);
        Ok((paths, more))
    }
}

/// The branch land moves: the one the original checkout has checked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    /// `refs/heads/main`.
    pub reference: String,
    /// `main`.
    pub name: String,
    /// Its commit when land read it.
    pub old: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct LandCommit {
    pub sha: String,
    pub subject: String,
    pub signed: bool,
}

/// What Git says about a worktree and its target. Read with no guard held: the
/// fast-forward rechecks the two commits it depends on.
#[derive(Clone, Debug, Default)]
pub(crate) struct Observation {
    /// `None`: the original checkout is detached, so there is no branch to land on.
    pub target: Option<Target>,
    /// The worktree's HEAD commit.
    pub tip: String,
    /// The worktree's checked-out branch; `None` when it is detached.
    pub branch: Option<String>,
    pub dirty: (Vec<String>, bool),
    pub target_dirty: (Vec<String>, bool),
    /// Another linked checkout that has the target branch checked out.
    pub target_elsewhere: Option<String>,
    /// The target is an ancestor of the tip.
    pub fast_forward: bool,
    /// The tip is already contained in the target.
    pub contained: bool,
    pub ahead: u32,
    pub behind: u32,
    /// The commits the fast-forward adds, newest first, at most `COMMIT_LIMIT`.
    pub commits: Vec<LandCommit>,
}

/// Read everything readiness needs. `checkout` is the original checkout, `worktree` the
/// linked checkout being landed; both must share `repository`.
pub(crate) async fn observe(
    log: &mut GitLog,
    checkout: &Path,
    worktree: &Path,
    repository: &Path,
) -> Result<Observation> {
    let common = log
        .read(
            checkout,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
    ensure!(
        Path::new(&common).canonicalize()? == repository.canonicalize()?,
        "the worktree belongs to another repository than the project's checkout"
    );
    let tip = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    let branch = symbolic_head(log, worktree).await?;
    let dirty = log.dirty(worktree).await?;
    let mut observation = Observation {
        tip: tip.clone(),
        branch,
        dirty,
        ..Observation::default()
    };
    let Some(reference) = symbolic_head(log, checkout).await? else {
        return Ok(observation);
    };
    let old = log
        .read(
            checkout,
            &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
        )
        .await?;
    observation.target_dirty = log.dirty(checkout).await?;
    observation.target_elsewhere = checked_out_elsewhere(log, checkout, &reference).await?;
    observation.contained = log
        .test(checkout, &["merge-base", "--is-ancestor", &tip, &old])
        .await?;
    observation.fast_forward = log
        .test(checkout, &["merge-base", "--is-ancestor", &old, &tip])
        .await?;
    observation.ahead = count(log, checkout, &format!("{old}..{tip}")).await?;
    observation.behind = count(log, checkout, &format!("{tip}..{old}")).await?;
    if observation.fast_forward && !observation.contained {
        observation.commits = commits(log, checkout, &old, &tip).await?;
    }
    observation.target = Some(Target {
        name: reference
            .strip_prefix("refs/heads/")
            .unwrap_or(&reference)
            .to_owned(),
        reference,
        old,
    });
    Ok(observation)
}

/// How many commits `tip` has that `pinned` lacks; `None` when `pinned` is no longer an
/// ancestor (the branch was rewritten since it was pinned).
pub(crate) async fn commits_since(
    log: &mut GitLog,
    checkout: &Path,
    pinned: &str,
    tip: &str,
) -> Result<Option<u32>> {
    if !log
        .test(
            checkout,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{pinned}^{{commit}}"),
            ],
        )
        .await?
        || !log
            .test(checkout, &["merge-base", "--is-ancestor", pinned, tip])
            .await?
    {
        return Ok(None);
    }
    Ok(Some(
        count(log, checkout, &format!("{pinned}..{tip}")).await?,
    ))
}

pub(super) async fn symbolic_head(log: &mut GitLog, path: &Path) -> Result<Option<String>> {
    let ran = log
        .run(
            path,
            &["symbolic-ref", "--quiet", "HEAD"],
            READ_TIMEOUT,
            4096,
        )
        .await?;
    Ok(match ran.exit {
        0 => Some(ran.stdout.trim().to_owned()).filter(|r| r.starts_with("refs/heads/")),
        1 => None,
        _ => bail!("git symbolic-ref failed in {}", path.display()),
    })
}

async fn count(log: &mut GitLog, path: &Path, range: &str) -> Result<u32> {
    log.read(path, &["rev-list", "--count", range])
        .await?
        .parse()
        .context("git rev-list --count")
}

/// The range's commits with their subjects and whether a signature header is present.
/// Reading the header needs no gpg or ssh helper, which inspection could not start.
async fn commits(log: &mut GitLog, path: &Path, old: &str, tip: &str) -> Result<Vec<LandCommit>> {
    let listing = log
        .read(
            path,
            &[
                "rev-list",
                "--header",
                &format!("--max-count={COMMIT_LIMIT}"),
                &format!("{old}..{tip}"),
            ],
        )
        .await?;
    Ok(listing
        .split('\0')
        .filter(|record| !record.trim().is_empty())
        .map(parse_commit)
        .collect())
}

/// One `rev-list --header` record: the SHA, the raw headers, a blank line, then the
/// message indented by four spaces.
fn parse_commit(record: &str) -> LandCommit {
    let mut lines = record.trim_start_matches('\n').lines();
    let sha = lines.next().unwrap_or_default().trim().to_owned();
    let mut signed = false;
    for line in lines.by_ref() {
        if line.is_empty() {
            break;
        }
        signed |= line.starts_with("gpgsig ") || line.starts_with("gpgsig-sha256 ");
    }
    let subject = lines
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned();
    LandCommit {
        sha,
        subject,
        signed,
    }
}

async fn checked_out_elsewhere(
    log: &mut GitLog,
    checkout: &Path,
    reference: &str,
) -> Result<Option<String>> {
    let listing = log
        .read(checkout, &["worktree", "list", "--porcelain", "-z"])
        .await?;
    let own = checkout.canonicalize()?;
    let mut path = None;
    for field in listing.split('\0') {
        if let Some(value) = field.strip_prefix("worktree ") {
            path = Some(value.to_owned());
        } else if field.strip_prefix("branch ") == Some(reference)
            && let Some(path) = &path
            && Path::new(path).canonicalize().ok().as_deref() != Some(own.as_path())
        {
            return Ok(Some(path.clone()));
        }
    }
    Ok(None)
}

/// The last reads before [`fast_forward`]: the target still points at `old`, the checkout
/// still has it checked out, and the worktree's HEAD is still `tip`. Apart from the merge,
/// so the caller can admit the land once they are done.
pub(crate) async fn recheck(
    log: &mut GitLog,
    checkout: &Path,
    worktree: &Path,
    target: &Target,
    tip: &str,
) -> Result<()> {
    let head = symbolic_head(log, checkout).await?;
    ensure!(
        head.as_deref() == Some(target.reference.as_str()),
        "the original checkout no longer has {} checked out; run land again",
        target.name
    );
    let now = log
        .read(checkout, &["rev-parse", "--verify", &target.reference])
        .await?;
    ensure!(
        now == target.old,
        "{} moved while land was checking it; run land again",
        target.name
    );
    let current = log
        .read(worktree, &["rev-parse", "--verify", "HEAD"])
        .await?;
    ensure!(
        current == tip,
        "the worktree's HEAD moved while land was checking it; run land again"
    );
    Ok(())
}

/// Fast-forward the original checkout's branch to `tip`, right after [`recheck`]. Its first
/// command is `merge --ff-only`, which refuses to overwrite local changes or a commit the
/// target gained since. Hooks, fsmonitor, auto-stash and auto-gc are off and helpers cannot
/// be forked, so a filter or LFS driver fails the merge instead of running.
pub(crate) async fn fast_forward(log: &mut GitLog, checkout: &Path, tip: &str) -> Result<()> {
    fast_forward_within(log, checkout, tip, MERGE_TIMEOUT).await
}

/// [`fast_forward`] with the merge bounded by `timeout`.
async fn fast_forward_within(
    log: &mut GitLog,
    checkout: &Path,
    tip: &str,
    timeout: Duration,
) -> Result<()> {
    let ran = log
        .run_with_grace(
            checkout,
            &[
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "merge.autoStash=false",
                "merge",
                "--ff-only",
                "--no-stat",
                "--no-edit",
                tip,
            ],
            timeout,
            Some(MERGE_GRACE),
            64 * 1024,
        )
        .await;
    let ran = match ran {
        Ok(ran) => ran,
        // Git removed its locks but restores no files, and the checkout may hold the user's
        // ignored ones: say what happened and leave the tree to them.
        Err(error) if error.is::<crate::process::TimedOut>() => bail!(
            "git merge --ff-only timed out after {}s. {} may be partly updated: look at \
             `git status` there and restore it before you land again.",
            timeout.as_secs(),
            checkout.display()
        ),
        Err(error) => return Err(error),
    };
    if ran.exit != 0 {
        let stderr = log
            .calls
            .last()
            .map(|call| call.stderr_tail.clone())
            .unwrap_or_default();
        bail!(
            "git merge --ff-only failed: {stderr}. Land runs Git without hooks or helpers, so a \
             repository that needs filter or LFS drivers must be merged by hand."
        );
    }
    let landed = log
        .read(checkout, &["rev-parse", "--verify", "HEAD"])
        .await?;
    ensure!(
        landed == tip,
        "after the merge HEAD is {landed}, not {tip}; check the checkout"
    );
    Ok(())
}

/// Delete the worktree's ignored files (build output), which removal otherwise counts as
/// local files. Tracked and untracked files stay.
pub(crate) async fn sweep_ignored(log: &mut GitLog, worktree: &Path) -> Result<()> {
    let ran = log
        .run(worktree, &["clean", "-fdX"], MERGE_TIMEOUT, 64 * 1024)
        .await?;
    ensure!(
        ran.exit == 0,
        "git clean: {}",
        log.calls
            .last()
            .map(|call| call.stderr_tail.as_str())
            .unwrap_or("")
    );
    Ok(())
}

#[cfg(test)]
#[path = "land_tests.rs"]
pub(crate) mod tests;
