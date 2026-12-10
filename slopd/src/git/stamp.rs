//! A status stamp: equal stamps mean a client's rows and line counts are still current, so
//! a poll can be answered without sending or counting them again. The status reply belongs
//! to [`super`]; matching a client's stamp belongs to the HTTP handler.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{Change, Status, run};

/// Hash everything the reply shows, and what its line counts are read from: `HEAD` and each
/// changed file's identity, size and times. Counts themselves stay out, so a status-only
/// read can be compared. `None` when the files could not be examined.
pub(super) async fn stamp(status: &Status, head: &str) -> Option<String> {
    let mut hasher = DefaultHasher::new();
    status.root.hash(&mut hasher);
    head.hash(&mut hasher);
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
        for path in &paths {
            file(&root.join(path)).hash(&mut hasher);
        }
        format!("{:016x}", hasher.finish())
    })
    .await
    .ok()
}

/// The commit line counts compare with; empty before the first commit.
pub(super) async fn head(root: &Path) -> String {
    run(root, &["rev-parse", "-q", "--verify", "HEAD"])
        .await
        .unwrap_or_default()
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
