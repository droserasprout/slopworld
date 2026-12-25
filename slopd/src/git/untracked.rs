//! Line counts for paths with no blob to diff against: untracked files, and staged additions in
//! a repository with no commit. [`super::numstat`] owns the tracked diff and merges these in.
//!
//! One `git diff --no-index` per file cost a child process each (about 2.5 ms in a release
//! build, more on a busy host), so a few hundred untracked files held every sidebar poll for
//! half a second. A plain regular file is read here instead, with Git's own rules: a NUL in
//! the first 8000 bytes makes it binary, and a final line without a newline still counts.
//! Git stays the authority where its answer can differ from the bytes: a path with a `diff`
//! or `working-tree-encoding` attribute, a symlink, and a file too large to read inline.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use futures::stream::{self, StreamExt};

pub(super) type LineCounts = (Option<u32>, Option<u32>);

/// Git's `buffer_is_binary` looks this far into the content for a NUL byte.
const BINARY_PROBE: usize = 8000;
/// Past this size a file goes to Git, which also decides when a file is too big to diff.
const INLINE_LIMIT: u64 = 16 * 1024 * 1024;
const NO_INDEX_CONCURRENCY: usize = 4;
/// Attributes that change what `diff --no-index` reports for a file's bytes.
const ATTRIBUTES: [&str; 2] = ["diff", "working-tree-encoding"];

/// Counts by path, and whether every path got one.
pub(super) struct Untracked {
    pub(super) by_path: HashMap<String, LineCounts>,
    pub(super) complete: bool,
}

/// Count `paths`, relative to `root`. A path that cannot be read is left out and makes the
/// answer incomplete, as a failed tracked diff does.
pub(super) async fn count(root: &Path, paths: Vec<String>) -> Untracked {
    if paths.is_empty() {
        return Untracked {
            by_path: HashMap::new(),
            complete: true,
        };
    }
    // Plan: one attribute query splits the paths between this process and Git. If the query
    // fails, every path goes to Git so a configured driver is never bypassed.
    let (inline, mut deferred) = match attributed(root, &paths).await {
        Ok(attributed) => paths
            .into_iter()
            .partition::<Vec<_>, _>(|path| !attributed.contains(path.as_str())),
        Err(error) => {
            tracing::debug!(root = %root.display(), %error, "Git attribute query failed");
            (Vec::new(), paths)
        }
    };

    let owned_root = root.to_path_buf();
    let read = tokio::task::spawn_blocking(move || read_all(&owned_root, inline)).await;
    let mut complete = true;
    let mut by_path = HashMap::new();
    match read {
        Ok(read) => {
            complete &= read.complete;
            by_path.extend(read.counted);
            deferred.extend(read.deferred);
        }
        Err(_) => complete = false,
    }

    crate::perf::count("git-no-index-files", deferred.len() as u64);
    let from_git = stream::iter(deferred.into_iter().map(|path| async move {
        let count = super::no_index_numstat(root, &path).await;
        (path, count)
    }))
    .buffer_unordered(NO_INDEX_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;
    for (path, count) in from_git {
        match count {
            Some(count) => {
                by_path.insert(path, count);
            }
            None => complete = false,
        }
    }
    Untracked { by_path, complete }
}

/// Paths with any of [`ATTRIBUTES`] set, unset or given a value.
async fn attributed(root: &Path, paths: &[String]) -> std::io::Result<HashSet<String>> {
    let mut command = super::inspection_command(root);
    command
        .arg("check-attr")
        .arg("-z")
        .args(ATTRIBUTES)
        .arg("--");
    for path in paths {
        command.arg(path);
    }
    let out = command.env("GIT_OPTIONAL_LOCKS", "0").output().await?;
    if !out.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(parse_check_attr(super::git_text(&out.stdout)?))
}

/// `check-attr -z` writes `path NUL attribute NUL value NUL` per path and attribute.
fn parse_check_attr(out: &str) -> HashSet<String> {
    let mut fields = out.split('\0');
    let mut attributed = HashSet::new();
    while let (Some(path), Some(_), Some(value)) = (fields.next(), fields.next(), fields.next()) {
        if value != "unspecified" {
            attributed.insert(path.to_owned());
        }
    }
    attributed
}

struct Inline {
    counted: Vec<(String, LineCounts)>,
    deferred: Vec<String>,
    complete: bool,
}

/// The caller's two-second count budget cannot cancel blocking reads, so stop at our own
/// deadline and report the rest as uncounted.
fn read_all(root: &Path, paths: Vec<String>) -> Inline {
    let deadline = Instant::now() + crate::clock::budget(Duration::from_secs(2));
    let mut read = Inline {
        counted: Vec::new(),
        deferred: Vec::new(),
        complete: true,
    };
    for path in paths {
        if Instant::now() >= deadline {
            read.complete = false;
            break;
        }
        match count_file(&root.join(&path)) {
            Ok(Some(count)) => read.counted.push((path, count)),
            Ok(None) => read.deferred.push(path),
            Err(_) => read.complete = false,
        }
    }
    read
}

/// `None` hands the file to Git: not a regular file, or too large to read here.
fn count_file(path: &Path) -> std::io::Result<Option<LineCounts>> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() || metadata.len() > INLINE_LIMIT {
        return Ok(None);
    }
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    let mut lines = 0u32;
    let mut seen = 0usize;
    let mut last = None;
    loop {
        let size = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => size,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let chunk = buffer.get(..size).unwrap_or_default();
        let probe = chunk
            .get(..BINARY_PROBE.saturating_sub(seen))
            .unwrap_or(chunk);
        if probe.contains(&0) {
            return Ok(Some((None, None)));
        }
        seen = seen.saturating_add(size);
        lines = lines.saturating_add(
            u32::try_from(chunk.iter().filter(|&&byte| byte == b'\n').count()).unwrap_or(u32::MAX),
        );
        last = chunk.last().copied();
    }
    if last.is_some_and(|byte| byte != b'\n') {
        lines = lines.saturating_add(1);
    }
    Ok(Some((Some(lines), Some(0))))
}

#[cfg(test)]
#[path = "untracked_tests.rs"]
mod tests;
