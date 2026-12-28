//! A status stamp: equal stamps mean a client's rows and line counts are still current, so
//! a poll can be answered without sending or counting them again. The status reply belongs
//! to [`super`]; matching a client's stamp belongs to the HTTP handler.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{Change, Status, run};

/// What line counts depend on besides the changed files.
pub(super) struct Basis {
    /// The commit they compare with; empty before the first commit.
    head: String,
    /// The repository's own attributes file, with symlinks resolved by Git: it can turn a
    /// file's counts off. An edit to a `.gitattributes` shows as a change or moves `HEAD`.
    attributes: PathBuf,
}

/// Hash everything the reply shows, and what its line counts are read from: the [`Basis`] and
/// each changed file's identity, size and times. Counts themselves stay out, so a status-only
/// read can be compared. `None` when the files could not be examined.
pub(super) async fn stamp(status: &Status, basis: Basis) -> Option<String> {
    let mut hasher = DefaultHasher::new();
    status.root.hash(&mut hasher);
    basis.head.hash(&mut hasher);
    status.branch.hash(&mut hasher);
    status.truncated.hash(&mut hasher);
    rows(&status.changes, &mut hasher);
    status.parent.is_some().hash(&mut hasher);
    if let Some(parent) = &status.parent {
        parent.name.hash(&mut hasher);
        parent.merge_base.hash(&mut hasher);
        (parent.ahead, parent.behind, parent.truncated).hash(&mut hasher);
        rows(&parent.changes, &mut hasher);
    }

    let root = status.root.clone();
    let paths: Vec<String> = status.changes.iter().map(|row| row.path.clone()).collect();
    tokio::task::spawn_blocking(move || {
        file(&basis.attributes).hash(&mut hasher);
        for path in &paths {
            file(&root.join(path)).hash(&mut hasher);
        }
        format!("{:016x}", hasher.finish())
    })
    .await
    .ok()
}

pub(super) async fn basis(root: &Path) -> Basis {
    // `--revs-only` leaves an unborn `HEAD` out instead of failing.
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "info/attributes",
        "--revs-only",
        "HEAD",
    ];
    let out = run(root, &args).await.unwrap_or_default();
    let out = out.trim_end_matches('\n');
    let is_commit = |line: &str| line.len() >= 40 && line.bytes().all(|b| b.is_ascii_hexdigit());
    let (attributes, head) = out
        .rsplit_once('\n')
        .filter(|(_, head)| is_commit(head))
        .unwrap_or((out, ""));
    Basis {
        head: head.to_owned(),
        attributes: PathBuf::from(attributes),
    }
}

fn rows(changes: &[Change], hasher: &mut DefaultHasher) {
    changes.len().hash(hasher);
    for row in changes {
        (&row.path, &row.status, &row.source).hash(hasher);
    }
}

/// `ctime` catches a same-size write whose `mtime` was put back.
fn file(path: &Path) -> Option<impl Hash> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((
        (meta.ino(), meta.mode(), meta.size()),
        (meta.mtime(), meta.mtime_nsec()),
        (meta.ctime(), meta.ctime_nsec()),
    ))
}

#[cfg(test)]
#[path = "stamp_tests.rs"]
mod tests;
