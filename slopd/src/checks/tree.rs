//! Git around a check run, read with the inspection restrictions: the snapshot taken before
//! and after (a check must leave HEAD and the tracked files alone, and only a clean
//! worktree's tree counts), and the paths a worktree changes, which decide what is needed.

use crate::worktrees::land::GitLog;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// HEAD, the tracked files' state, and the tree when nothing at all was changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub head: String,
    /// `git status --porcelain=v2 --untracked-files=no`: with `contents`, what a check
    /// must not change. This format names the staged blobs and the file modes.
    pub tracked: Vec<u8>,
    /// A hash of the changed tracked files: rewriting one leaves its status as it was.
    pub contents: String,
    /// `HEAD^{tree}` when the worktree had no changes, untracked files included.
    pub tree: Option<String>,
}

pub(crate) async fn snapshot(worktree: &Path) -> Result<Snapshot> {
    let mut log = GitLog::default();
    let head = log
        .read(worktree, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?;
    let tracked = log
        .read_raw(
            worktree,
            &[
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=no",
                "--ignore-submodules=none",
            ],
        )
        .await?;
    let changed: Vec<PathBuf> = changed_files(&tracked)
        .into_iter()
        .map(|path| worktree.join(path))
        .collect();
    let contents = tokio::task::spawn_blocking(move || hash_files(&changed)).await??;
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
        contents,
        tree,
    })
}

/// The paths of a `status --porcelain=v2 -z` listing, as the bytes Git printed.
fn changed_files(status: &[u8]) -> Vec<&OsStr> {
    let mut paths = Vec::new();
    let mut entries = status
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty());
    while let Some(entry) = entries.next() {
        // The path is the last field, after a count that depends on the entry's type.
        let fields = match entry.first() {
            Some(b'1') => 9,
            Some(b'2') => {
                // A rename or copy is followed by its source path.
                entries.next();
                10
            }
            Some(b'u') => 11,
            _ => continue,
        };
        let path = entry.splitn(fields, |&byte| byte == b' ').nth(fields - 1);
        paths.extend(path.map(OsStr::from_bytes));
    }
    paths
}

/// One hash over the files' contents and the links' targets; a path that is neither (a
/// deleted file, a submodule) counts as nothing. The status covers the rest.
fn hash_files(paths: &[PathBuf]) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut all = Sha256::new();
    for path in paths {
        let mut one = Sha256::new();
        let kind = std::fs::symlink_metadata(path).map(|metadata| metadata.file_type());
        if kind.as_ref().is_ok_and(|kind| kind.is_file()) {
            // The worktree's owner may swap the file meanwhile: never follow a link or
            // wait on a pipe.
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(path)?;
            std::io::copy(&mut file, &mut one)?;
        } else if kind.is_ok_and(|kind| kind.is_symlink()) {
            one.update(std::fs::read_link(path)?.as_os_str().as_bytes());
        }
        all.update(one.finalize());
    }
    Ok(all
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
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
