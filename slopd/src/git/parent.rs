//! A linked worktree's commits against its parent: the main worktree's branch, or the main
//! worktree's commit when it is detached. The range starts at the merge base, so commits
//! that landed on the parent after the branch forked are not shown as reverse changes.

use std::path::Path;
use std::time::Duration;

use super::{Change, LIMIT, parse_numstat, run};

/// The parent comparison of one linked worktree.
pub struct Parent {
    pub name: String,
    pub merge_base: String,
    pub ahead: u64,
    pub behind: u64,
    pub changes: Vec<Change>,
    pub truncated: bool,
    pub counts_complete: bool,
    pub added: u32,
    pub deleted: u32,
}

/// The parent ref and its display name.
struct ParentRef {
    target: String,
    name: String,
}

/// Bound the whole pass: the parent section is decoration on top of the status, which
/// must not wait behind a slow history walk.
const BUDGET: Duration = crate::clock::budget(Duration::from_secs(2));

/// `None` in the main worktree, outside a linked worktree, for unrelated histories, and on
/// any Git failure or timeout: the status reply stays usable without this section.
pub(super) async fn parent(root: &Path, include_counts: bool) -> Option<Parent> {
    let _perf = crate::perf::timer("git-parent");
    tokio::time::timeout(BUDGET, read(root, include_counts))
        .await
        .ok()
        .flatten()
}

async fn read(root: &Path, include_counts: bool) -> Option<Parent> {
    if !is_linked(root).await? {
        return None;
    }
    let listing = run(root, &["worktree", "list", "--porcelain", "-z"])
        .await
        .ok()?;
    let parent = main_worktree_ref(&listing, root)?;
    let counts = run(
        root,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("HEAD...{}", parent.target),
        ],
    )
    .await
    .ok()?;
    let (ahead, behind) = parse_left_right(&counts)?;
    let merge_base = run(root, &["merge-base", "HEAD", &parent.target])
        .await
        .ok()?
        .trim()
        .to_string();
    if merge_base.is_empty() {
        return None;
    }
    let mut result = Parent {
        name: parent.name,
        merge_base,
        ahead,
        behind,
        changes: Vec::new(),
        truncated: false,
        counts_complete: false,
        added: 0,
        deleted: 0,
    };
    if ahead == 0 {
        result.counts_complete = true;
        return Some(result);
    }
    let range = [result.merge_base.as_str(), "HEAD"];
    let names = run(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--name-status",
            "-z",
            range[0],
            range[1],
            "--",
        ],
    )
    .await
    .ok()?;
    let (changes, truncated) = parse_name_status(&names);
    result.changes = changes;
    result.truncated = truncated;
    if include_counts
        && !truncated
        && let Ok(out) = run(
            root,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--find-renames",
                "--numstat",
                "-z",
                range[0],
                range[1],
                "--",
            ],
        )
        .await
    {
        let counts = parse_numstat(&out);
        for change in &mut result.changes {
            if let Some(&(added, deleted)) = counts.get(&change.path) {
                change.added = added;
                change.deleted = deleted;
            }
        }
        result.added = counts.values().filter_map(|c| c.0).sum();
        result.deleted = counts.values().filter_map(|c| c.1).sum();
        result.counts_complete = true;
    }
    Some(result)
}

/// Whether this is a linked worktree. The main worktree's path in a listing is a guess that is
/// wrong for a submodule and for a separate Git directory, so it alone cannot tell.
async fn is_linked(root: &Path) -> Option<bool> {
    let directories = run(
        root,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
    )
    .await
    .ok()?;
    let (own, common) = directories.trim_end().split_once('\n')?;
    Some(own != common)
}

/// The first `worktree list` record is the main worktree. A bare repository has no
/// branch to compare against, and the main worktree itself has no parent.
fn main_worktree_ref(listing: &str, root: &Path) -> Option<ParentRef> {
    let mut path = None;
    let mut head = None;
    let mut branch = None;
    for field in listing.split('\0') {
        // An empty field ends the first record.
        if field.is_empty() {
            break;
        }
        if field == "bare" {
            return None;
        }
        if let Some(value) = field.strip_prefix("worktree ") {
            path = Some(value);
        } else if let Some(value) = field.strip_prefix("HEAD ") {
            head = Some(value);
        } else if let Some(value) = field.strip_prefix("branch ") {
            branch = Some(value);
        }
    }
    if Path::new(path?) == root {
        return None;
    }
    if let Some(reference) = branch {
        let name = reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_string();
        return Some(ParentRef {
            target: reference.to_string(),
            name,
        });
    }
    // A detached main worktree: compare with its commit.
    let head = head?;
    if head.is_empty() || head.bytes().all(|b| b == b'0') {
        return None;
    }
    Some(ParentRef {
        target: head.to_string(),
        name: head.chars().take(7).collect(),
    })
}

/// `rev-list --left-right --count HEAD...parent`: commits only on HEAD, then only on the parent.
fn parse_left_right(out: &str) -> Option<(u64, u64)> {
    let mut parts = out.split_whitespace();
    let ahead = parts.next()?.parse().ok()?;
    let behind = parts.next()?.parse().ok()?;
    Some((ahead, behind))
}

/// `diff --name-status -z`: a status field, then the path, or the source and the
/// destination for a rename or copy (`R100`, `C75`). Paths are sorted; the cap applies to
/// rows. The status becomes a staged-style pair so clients reuse the porcelain letters.
fn parse_name_status(out: &str) -> (Vec<Change>, bool) {
    let mut changes = Vec::new();
    let mut fields = out.split('\0');
    while let Some(status) = fields.next() {
        let Some(letter) = status.chars().next() else {
            continue;
        };
        let paired = letter == 'R' || letter == 'C';
        let (source, path) = if paired {
            match (fields.next(), fields.next()) {
                (Some(from), Some(to)) => (Some(from.to_string()), to.to_string()),
                _ => break,
            }
        } else {
            match fields.next() {
                Some(path) => (None, path.to_string()),
                None => break,
            }
        };
        if path.is_empty() {
            continue;
        }
        if changes.len() == LIMIT {
            changes.sort_by(|a: &Change, b: &Change| a.path.cmp(&b.path));
            return (changes, true);
        }
        changes.push(Change {
            source,
            path,
            status: format!("{letter} "),
            added: None,
            deleted: None,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    (changes, false)
}

#[cfg(test)]
#[path = "parent_tests.rs"]
mod tests;
