//! Checkout validation and filesystem effects; session adapters own attachment guards and publication.
use super::directories::CreatedDirectories;
use super::{Worktree, git};
use crate::config::ProjectCfg;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// What a removal may discard beyond the catalog record. The defaults keep every
/// branch and never touch an external checkout's files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemovalOptions {
    /// Delete an external checkout's files and Git registration. Managed checkouts
    /// always lose theirs.
    pub delete_files: bool,
    /// Delete the branch the checkout has checked out, after its files are gone.
    pub delete_branch: bool,
    /// Discard local files, a worktree lock, and commits no other local branch retains.
    pub force: bool,
}

/// The branch a removal deletes, pinned to the tip that was judged before any deletion.
struct CheckedOutBranch {
    reference: String,
    tip: String,
}

/// Every refusal but one precedes the first deletion. Stages: select the branch, check
/// that its commits stay reachable, delete the files, retire the registration, delete the
/// branch. Removals run with no session boundary or worktree gate, so `branch_deletion`
/// serializes the last stage: two removals whose branches share an unmerged tip each pass
/// the early check on the other's branch, and the recheck under it refuses the second.
pub(crate) async fn remove_worktree_checkout(
    project: &ProjectCfg,
    worktree: &Worktree,
    options: RemovalOptions,
    branch_deletion: &tokio::sync::Mutex<()>,
) -> Result<()> {
    if !worktree.managed && !options.delete_files {
        // Unregister external checkouts without touching their files or Git registration.
        anyhow::ensure!(
            !options.delete_branch,
            "The external checkout keeps its branch checked out. Delete its files to delete its branch."
        );
        return Ok(());
    }
    let branch = if options.delete_branch {
        let branch = checked_out_branch(worktree).await?;
        if !options.force {
            ensure_retained(
                Path::new(&worktree.repository),
                &branch.tip,
                Some(&branch.reference),
            )
            .await?;
        }
        Some(branch)
    } else {
        None
    };
    let path = Path::new(&worktree.path);
    if worktree.managed && is_empty_directory(path)? {
        // A managed allocation interrupted before `git worktree add` leaves only the
        // empty directory. Git would answer for the enclosing checkout there, so never ask it.
        std::fs::remove_dir(path)?;
        forget_missing_worktree(worktree, options.force).await?;
    } else if path.exists() {
        validate_removal_repository(worktree).await?;
        // Cache contents outlive checkouts. Remove only their unchanged links before
        // cleanliness inspection, and restore those links if validation or deletion fails.
        let links = crate::sandbox::cache::remove_links(project, path)?;
        let result = remove_checkout_files(worktree, options, branch.is_some()).await;
        if result.is_err() && path.is_dir() {
            crate::sandbox::cache::restore_links(&links)?;
        }
        result?;
    } else {
        // An earlier removal may have moved the checkout aside and stopped before
        // retiring its registration or finishing the delete.
        forget_missing_worktree(worktree, options.force).await?;
        crate::worktrees::delete_tombstone(worktree).await?;
    }
    if let Some(branch) = branch {
        let _deletion = branch_deletion.lock().await;
        async {
            if !options.force {
                ensure_retained(
                    Path::new(&worktree.repository),
                    &branch.tip,
                    Some(&branch.reference),
                )
                .await?;
            }
            delete_branch(worktree, &branch).await
        }
        .await
        .context("The checkout was removed, but its branch was not deleted")?;
    }
    Ok(())
}

/// A real directory (not a symlink) with no entries.
fn is_empty_directory(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            Ok(std::fs::read_dir(path)?.next().is_none())
        }
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

async fn validate_removal_repository(worktree: &Worktree) -> Result<()> {
    let path = Path::new(&worktree.path);
    if path.is_symlink() {
        bail!("A symlink replaced the worktree path.");
    }
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if Path::new(&common).canonicalize()? != Path::new(&worktree.repository).canonicalize()? {
        bail!("worktree repository identity changed");
    }
    Ok(())
}

/// `branch_checked`: the checked-out branch's reachability was already settled, so
/// HEAD needs no second answer.
async fn remove_checkout_files(
    worktree: &Worktree,
    options: RemovalOptions,
    branch_checked: bool,
) -> Result<()> {
    let path = Path::new(&worktree.path);
    if !options.force {
        anyhow::ensure!(
            !super::inspection::has_local_files(path).await?,
            "The worktree has tracked changes, untracked files, or ignored files. Resolve them before removal, or force it."
        );
        if !branch_checked {
            let head = git(path, &["rev-parse", "--verify", "HEAD"]).await?;
            ensure_retained(path, &head, None).await?;
        }
    }
    crate::worktrees::remove_tree(worktree, options.force).await
}

/// Refuse unless a local branch other than `deleted` still contains `commit`.
async fn ensure_retained(repository: &Path, commit: &str, deleted: Option<&str>) -> Result<()> {
    let branches = git(
        repository,
        &[
            "for-each-ref",
            "--format=%(refname)",
            &format!("--contains={commit}"),
            "refs/heads/",
        ],
    )
    .await?;
    if branches.lines().any(|branch| Some(branch) != deleted) {
        return Ok(());
    }
    match deleted {
        Some(_) => bail!(
            "No other local branch contains this branch's commits. Merge it before you delete it, or force the removal."
        ),
        None => bail!(
            "HEAD has no retained local branch. Create one before you remove the worktree, or force the removal."
        ),
    }
}

/// Read Git's registration rather than the checkout, which may already be missing.
async fn checked_out_branch(worktree: &Worktree) -> Result<CheckedOutBranch> {
    let listing = git(
        Path::new(&worktree.repository),
        &["worktree", "list", "--porcelain", "-z"],
    )
    .await?;
    let registration = format!("worktree {}", worktree.path);
    let mut fields = listing
        .split('\0')
        .skip_while(|line| *line != registration)
        .skip(1)
        .take_while(|line| !line.is_empty());
    let (mut tip, mut reference) = (None, None);
    for field in &mut fields {
        if let Some(value) = field.strip_prefix("HEAD ") {
            tip = Some(value);
        } else if let Some(value) = field.strip_prefix("branch ") {
            reference = Some(value);
        }
    }
    match (reference, tip) {
        (Some(reference), Some(tip)) if reference.starts_with("refs/heads/") => {
            Ok(CheckedOutBranch {
                reference: reference.to_owned(),
                tip: tip.to_owned(),
            })
        }
        _ => bail!("The checkout has no branch checked out, so there is no branch to delete."),
    }
}

/// The expected tip makes Git refuse a branch that moved after it was judged.
async fn delete_branch(worktree: &Worktree, branch: &CheckedOutBranch) -> Result<()> {
    let repository = Path::new(&worktree.repository);
    super::git_command(
        repository,
        &["update-ref", "-d", &branch.reference, &branch.tip],
        &[repository],
    )
    .await?;
    Ok(())
}

async fn forget_missing_worktree(worktree: &Worktree, force: bool) -> Result<()> {
    // Git can delete the checkout before its record is saved. Retire only this
    // registration; never prune unrelated worktrees or delete a recreated checkout.
    let listing = git(
        Path::new(&worktree.repository),
        &["worktree", "list", "--porcelain", "-z"],
    )
    .await?;
    let registration = format!("worktree {}", worktree.path);
    if listing.split('\0').any(|line| line == registration) {
        crate::worktrees::forget_missing(worktree, force).await?;
    }
    Ok(())
}

pub(crate) async fn validate_external_worktree(
    root: &Path,
    repository: &str,
    path: &Path,
) -> Result<()> {
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    if Path::new(&common).canonicalize()? != Path::new(repository).canonicalize()? {
        bail!("external worktree belongs to another repository");
    }
    let top = git(path, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top).canonicalize()? != path {
        bail!("worktree path must be the checkout root");
    }
    if path == root {
        bail!("original checkout is already registered as main");
    }
    Ok(())
}

/// Callers own directory creation and collision policy; all managed destinations share these guards.
pub(crate) async fn checked_worktree_destination(
    project_dir: &Path,
    name: &str,
) -> Result<PathBuf> {
    if tokio::fs::symlink_metadata(project_dir)
        .await?
        .file_type()
        .is_symlink()
    {
        bail!("worktree project directory cannot be a symlink");
    }
    let path = project_dir.canonicalize()?.join(name);
    if let Some(why) = crate::sandbox::refused(&path.to_string_lossy()) {
        bail!("worktree reaches {why}");
    }
    Ok(path)
}

pub(crate) async fn create_managed_worktree_path(
    requested_path: PathBuf,
    name: &str,
    directories: &mut CreatedDirectories,
) -> Result<PathBuf> {
    let project_dir = requested_path
        .parent()
        .context("worktree project directory")?;
    directories.create_all(project_dir)?;
    let path = checked_worktree_destination(project_dir, name).await?;
    match std::fs::symlink_metadata(&path) {
        Ok(_) => bail!("worktree path {} already exists", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    directories.create_all(&path)?;
    Ok(path)
}

#[cfg(test)]
#[path = "checkout_tests.rs"]
mod tests;
