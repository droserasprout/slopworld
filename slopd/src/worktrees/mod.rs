//! Durable checkout records. Task and session cleanup never mutate this store or its trees.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
pub(crate) mod checkout;
pub(crate) mod directories;
pub(crate) mod inspection;
pub(crate) mod land;
pub(crate) mod rebase;
pub(crate) mod relocation;
pub(crate) mod resolution;

/// Lifecycle values retain their existing spelling in storage and client views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorktreePhase {
    #[default]
    Allocating,
    Ready,
    Removing,
    Relocating,
    Error,
}

impl std::fmt::Display for WorktreePhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Allocating => "allocating",
            Self::Ready => "ready",
            Self::Removing => "removing",
            Self::Relocating => "relocating",
            Self::Error => "error",
        })
    }
}

/// Both paths remain inspectable even when movement or reverse repair fails.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RelocationIntent {
    pub source: String,
    pub destination: String,
}

/// A completed fast-forward by land, kept until the worktree is removed or lands again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LandedTip {
    pub target: String,
    pub tip: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Worktree {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub path: String,
    pub repository: String,
    pub managed: bool,
    pub initial_branch: String,
    pub base: String,
    pub phase: WorktreePhase,
    pub error: String,
    // Present exactly while a checkout relocation is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relocation: Option<RelocationIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed: Option<LandedTip>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Store {
    #[serde(default)]
    pub worktrees: Vec<Worktree>,
}
/// Limit host Git output and execution time. Apply the repository inspection restrictions.
pub(crate) async fn git(path: &Path, args: &[&str]) -> Result<String> {
    let mut command = tokio::process::Command::from(repository_command(path));
    command.args(args);
    let output = crate::process::run_bounded(
        &mut command,
        Duration::from_secs(30),
        crate::process::CaptureLimits {
            stdout: 1024 * 1024,
            stderr: 8192,
        },
    )
    .await?;
    if !output.status.success() {
        bail!(
            "Git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    if output.stdout_truncated || output.stderr_truncated {
        bail!("Git output exceeded limit");
    }
    Ok(String::from_utf8(output.stdout)?
        .trim_end_matches('\n')
        .to_string())
}

/// Worktree names become directory names that sessions start in and, for managed
/// worktrees, branch names. Keep them to letters, digits, spaces and `.` `_` `-` `+` `@`,
/// so no name carries tmux format (`#`) or command (`;`) syntax, or shell syntax,
/// into the commands that use its path. tmux arguments are escaped as well
/// (`tmux::start_directory`); this is the second line of defense.
pub(crate) fn check_name(name: &str) -> Result<()> {
    crate::config::project_name_component(name).context("invalid worktree name")?;
    if name.starts_with('-')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-' | '+' | '@'))
    {
        bail!(
            "invalid worktree name {name:?}: use letters, digits, spaces and . _ - + @, and do not start with -"
        );
    }
    // Selectors take `main` (the primary checkout) or an ID as well as a name, so a
    // name in either space would make them ambiguous (`resolution::selected_id`).
    if name == "main" || crate::storage_id::valid(name) {
        bail!(
            "invalid worktree name {name:?}: `main` and 16-character hex names are reserved for the main checkout and worktree IDs"
        );
    }
    Ok(())
}

/// Check a new managed worktree branch before registering or creating its checkout.
/// `allocate` still uses `update-ref` with an empty old value, so a branch created
/// concurrently cannot be reused or overwritten after this preflight check.
pub(crate) async fn validate_new_branch(root: &Path, branch: &str) -> Result<()> {
    let reference = format!("refs/heads/{branch}");
    if branch.starts_with('-')
        || branch == "HEAD"
        || git(root, &["check-ref-format", &reference]).await.is_err()
    {
        bail!("invalid Git branch name {branch:?}");
    }

    let refs = git(root, &["for-each-ref", "--format=%(refname)", &reference]).await?;
    if refs.lines().any(|existing| existing == reference) {
        bail!("local branch {branch:?} already exists");
    }
    Ok(())
}

/// Both captured and streamed Git commands use the selected checkout, never ambient
/// repository/index overrides.
fn repository_command(path: &Path) -> std::process::Command {
    let mut command = crate::git::repository_std_command(path);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

/// Git's `worktree add -b` starts helper processes. Register the worktree without a checkout.
/// Then run Git's built-in commands directly under the repository inspection restrictions.
pub(crate) async fn allocate(root: &Path, path: &Path, branch: &str, base: &str) -> Result<()> {
    let target = path.to_str().context("worktree path is not UTF-8")?;
    git(
        root,
        &["worktree", "add", "--detach", "--no-checkout", target, base],
    )
    .await?;
    let reference = format!("refs/heads/{branch}");
    git(root, &["update-ref", &reference, base, ""]).await?;
    git(path, &["symbolic-ref", "HEAD", &reference]).await?;
    git(path, &["read-tree", "--reset", "-u", "HEAD"]).await?;
    Ok(())
}

/// Default checkouts belong to the project directory, independent of its display name.
/// Explicit roots retain their project-name subdivision for shared storage.
pub(crate) fn project_root(project: &crate::config::ProjectCfg) -> PathBuf {
    if project.worktree_root.is_empty() {
        PathBuf::from(crate::config::expand(&project.dir)).join(".worktrees")
    } else {
        PathBuf::from(crate::config::expand(&project.worktree_root)).join(&project.name)
    }
}

/// Rename the checkout on disk, then repair Git's linked-worktree pointers.
/// A failed repair puts the directory back at its original path.
pub(crate) async fn relocate_tree(w: &Worktree, destination: &Path) -> Result<()> {
    relocate_tree_inner(
        w,
        destination,
        #[cfg(test)]
        None,
    )
    .await
    .map_err(|failure| failure.error)
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum RepairFailure {
    AfterMove,
    RestoreDirectory,
    RestoreRegistration,
}

/// `restored`: the checkout and its Git registration are back at the source.
struct MoveFailure {
    error: anyhow::Error,
    restored: bool,
}

impl MoveFailure {
    fn restored(error: impl Into<anyhow::Error>) -> Self {
        Self {
            error: error.into(),
            restored: true,
        }
    }
    fn stranded(error: impl Into<anyhow::Error>) -> Self {
        Self {
            error: error.into(),
            restored: false,
        }
    }
}

async fn relocate_tree_inner(
    w: &Worktree,
    destination: &Path,
    #[cfg(test)] failure: Option<RepairFailure>,
) -> std::result::Result<(), MoveFailure> {
    let source = Path::new(&w.path);
    let (repo, destination_arg) = async {
        let destination_arg = destination.to_str().context("non-UTF-8 worktree path")?;
        if !std::fs::symlink_metadata(source)?.file_type().is_dir()
            || source.canonicalize()? != source
        {
            bail!("worktree source path changed");
        }
        if std::fs::symlink_metadata(destination).is_ok() {
            bail!("destination {} already exists", destination.display());
        }
        let repo = Path::new(&w.repository).canonicalize()?;
        let common = git(
            source,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        if Path::new(&common).canonicalize()? != repo {
            bail!("worktree repository identity changed");
        }
        Ok((repo, destination_arg))
    }
    .await
    .map_err(MoveFailure::restored)?;
    std::fs::rename(source, destination).map_err(MoveFailure::restored)?;
    let repair = git(&repo, &["worktree", "repair", destination_arg]).await;
    // Inject after real repair so rollback must undo partially committed Git metadata.
    #[cfg(test)]
    let repair = if let Some(failure) = failure {
        repair.map_err(MoveFailure::stranded)?;
        if matches!(failure, RepairFailure::RestoreDirectory) {
            std::fs::create_dir(source).map_err(MoveFailure::stranded)?;
            std::fs::write(source.join("sentinel"), "do not overwrite")
                .map_err(MoveFailure::stranded)?;
        }
        Err(anyhow::anyhow!("injected repair failure after move"))
    } else {
        repair
    };
    if let Err(error) = repair {
        std::fs::rename(destination, source)
            .context("restoring checkout after failed Git repair")
            .map_err(MoveFailure::stranded)?;
        let restore = async {
            #[cfg(test)]
            if matches!(failure, Some(RepairFailure::RestoreRegistration)) {
                bail!("injected original registration repair failure");
            }
            git(&repo, &["worktree", "repair", &w.path]).await
        };
        restore
            .await
            .context("repairing original Git worktree after failed move")
            .map_err(MoveFailure::stranded)?;
        return Err(MoveFailure::restored(error));
    }
    Ok(())
}

/// Authorize metadata against the registered repository immediately before mounting.
/// Primary checkouts have no external metadata authority: their `.git` must be a
/// real directory (or absent for non-Git projects). Never learn authority from a gitfile.
pub(crate) fn validated_metadata_paths(
    path: &Path,
    repository: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    let Some(repository) = repository else {
        match std::fs::symlink_metadata(path.join(".git")) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => bail!(
                "primary checkout .git must be a directory; register linked checkouts as worktrees"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        return Ok(Vec::new());
    };
    // Records contain canonical paths. Do not let a replacement symlink redirect
    // the authority itself to a different repository.
    if repository.canonicalize()? != repository {
        bail!("worktree repository identity changed");
    }
    let paths = metadata_paths(path)?;
    if paths.is_empty()
        || paths
            .iter()
            .any(|metadata| !metadata.starts_with(repository))
    {
        bail!("worktree Git metadata no longer belongs to its registered repository");
    }
    // Containment alone is insufficient: commondir must name the recorded root.
    if paths.last().map(PathBuf::as_path) != Some(repository) {
        bail!("worktree repository identity changed");
    }
    Ok(paths)
}

/// Parse checkout metadata without granting authority. Only validated_metadata_paths
/// may supply sandbox mounts.
fn metadata_paths(path: &Path) -> Result<Vec<PathBuf>> {
    let dot = path.join(".git");
    let gitdir = if dot.is_dir() {
        dot.canonicalize()?
    } else {
        if !dot.is_file() {
            return Ok(Vec::new());
        }
        let text = std::fs::read_to_string(&dot)?;
        let target = text
            .trim()
            .strip_prefix("gitdir: ")
            .context("invalid .git file")?;
        path.join(target).canonicalize()?
    };
    if !gitdir.is_dir() || !gitdir.join("HEAD").is_file() {
        bail!("linked Git directory has no HEAD");
    }
    let mut paths = vec![gitdir.clone()];
    match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(common) => {
            let common = gitdir.join(common.trim()).canonicalize()?;
            if !common.join("objects").is_dir() {
                bail!("linked Git common directory has no object store");
            }
            paths.push(common);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    for p in &paths {
        if let Some(why) = crate::sandbox::refused(&p.to_string_lossy()) {
            bail!("Git metadata path {} reaches {why}", p.display());
        }
    }
    Ok(paths)
}

#[cfg(test)]
pub(crate) mod tests;

/// Remove only the selected checkout in the daemon, then retire its Git registration.
/// Cleanliness and retained HEAD are checked by checkout before this filesystem stage.
/// Git is never handed the checkout path to delete; the parent contains other sessions.
/// `force` overrides a worktree lock; submodule storage always needs manual resolution.
pub(crate) async fn remove_tree(w: &Worktree, force: bool) -> Result<()> {
    let checkout = Path::new(&w.path);
    let parent = checkout
        .parent()
        .context("missing worktree project directory")?;
    // External checkouts keep the directory name they were registered with.
    if w.managed && checkout.file_name().and_then(|s| s.to_str()) != Some(&w.name) {
        bail!("worktree path does not match its recorded name");
    }
    if parent.canonicalize()? != parent || checkout.canonicalize()? != checkout {
        bail!("worktree path changed");
    }
    let repo = Path::new(&w.repository);
    let metadata = validated_metadata_paths(checkout, Some(repo))?;
    let gitdir = metadata.first().context("missing worktree Git directory")?;
    anyhow::ensure!(gitdir != repo, "cannot remove the primary checkout");
    // Preserve Git's refusal to delete locked worktrees or submodule storage. These
    // checks happen before deleting files, rather than while retiring registration.
    anyhow::ensure!(
        force || !gitdir.join("locked").try_exists()?,
        "cannot remove a locked worktree; unlock it or force the removal"
    );
    anyhow::ensure!(
        !gitdir.join("modules").try_exists()? && !inspection::contains_submodules(checkout).await?,
        "cannot remove a worktree containing submodules"
    );
    // Park the whole checkout under its tombstone name in one rename before deleting
    // anything: a delete that stops part-way (an undeletable entry, a daemon restart)
    // then never leaves a half-deleted tree at the checkout path for sessions to
    // attach to, nor one whose `.git` went first so its metadata can no longer be
    // validated. The checkout path is either intact or gone.
    let tombstone = tombstone(w)?;
    let checkout = checkout.to_path_buf();
    let parent = parent.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<()> {
        if parent.canonicalize()? != parent || checkout.canonicalize()? != checkout {
            bail!("worktree path changed");
        }
        if std::fs::symlink_metadata(&tombstone).is_ok() {
            bail!(
                "{} is left over from an earlier removal; delete it first",
                tombstone.display()
            );
        }
        std::fs::rename(&checkout, &tombstone).context("moving the worktree aside for deletion")
    })
    .await
    .context("joining worktree file deletion")??;
    // From here the checkout is missing, which is what the retry path expects: it retires
    // only this registration (no unrelated worktree is pruned) and deletes the tombstone.
    // Retire the registration validated above, by its metadata directory: a checkout
    // restored at the old path meanwhile is never handed to Git.
    #[cfg(test)]
    tests::pause_after_tombstone(Path::new(&w.path)).await;
    let (admin, checkout) = (gitdir.clone(), PathBuf::from(&w.path));
    tokio::task::spawn_blocking(move || {
        anyhow::ensure!(
            registration_names(&admin, &checkout)?,
            "the worktree's Git registration changed during removal"
        );
        retire_registration(&admin, force)
    })
    .await
    .context("joining worktree registration retirement")??;
    delete_tombstone(w).await
}

/// Where `remove_tree` parks a checkout while deleting it: a hidden sibling named by
/// the record's identity, so a retry finds it and no other checkout can collide.
fn tombstone(w: &Worktree) -> Result<PathBuf> {
    let parent = Path::new(&w.path)
        .parent()
        .context("missing worktree project directory")?;
    Ok(parent.join(format!(".slopd-removing-{}", w.id)))
}

/// Delete the tombstone a removal left, if any. Recursive removal does not follow
/// directory symlinks, including cache links, and no repository-selected code runs.
/// The application's owned operation awaits this worker with no session boundary or
/// worktree gate held; the durable `Removing` record keeps other operations off it.
pub(crate) async fn delete_tombstone(w: &Worktree) -> Result<()> {
    let tombstone = tombstone(w)?;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let delete = || {
            #[cfg(test)]
            if tests::stops_mid_delete(&tombstone) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            std::fs::remove_dir_all(&tombstone)
        };
        match std::fs::symlink_metadata(&tombstone) {
            Ok(metadata) if metadata.file_type().is_dir() => delete()
                .with_context(|| format!("removing worktree files in {}", tombstone.display())),
            Ok(_) => bail!("{} is not a directory", tombstone.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    })
    .await
    .context("joining worktree file deletion")?
}

/// Retire the Git registration of a checkout that no longer exists; nothing when there is
/// none. Only this registration is retired: no unrelated worktree is pruned.
pub(crate) async fn forget_missing(w: &Worktree, force: bool) -> Result<()> {
    let repository = PathBuf::from(&w.repository);
    let checkout = PathBuf::from(&w.path);
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut found = Vec::new();
        let entries = match std::fs::read_dir(repository.join("worktrees")) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let admin = entry?.path();
            if std::fs::symlink_metadata(&admin)?.is_dir() && registration_names(&admin, &checkout)?
            {
                found.push(admin);
            }
        }
        match found.as_slice() {
            [] => Ok(()),
            [admin] => retire_registration(admin, force),
            _ => bail!("several Git registrations name {}", checkout.display()),
        }
    })
    .await
    .context("joining worktree registration retirement")?
}

/// Whether the administrative directory `admin` (`<common>/worktrees/<id>`) registers the
/// checkout at `checkout`: its `gitdir` file names `checkout/.git`, absolutely or
/// relative to `admin` (`worktree.useRelativePaths`).
fn registration_names(admin: &Path, checkout: &Path) -> Result<bool> {
    let text = match std::fs::read_to_string(admin.join("gitdir")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let named = crate::paths::normalize(&admin.join(text.trim()))?;
    Ok(named == crate::paths::normalize(&checkout.join(".git"))?)
}

/// Retire a registration by deleting its administrative directory, as `git worktree
/// prune` does. Git is never given the checkout path: `git worktree remove` validates
/// whatever stands there now and deletes it, so a checkout restored or recreated at that
/// path would be lost. `gitdir` goes first, so an interrupted delete leaves an entry Git
/// already treats as prunable and that names no checkout. `force` overrides a lock.
fn retire_registration(admin: &Path, force: bool) -> Result<()> {
    anyhow::ensure!(
        force || !admin.join("locked").try_exists()?,
        "cannot remove a locked worktree; unlock it or force the removal"
    );
    std::fs::remove_file(admin.join("gitdir"))
        .with_context(|| format!("retiring Git registration {}", admin.display()))?;
    std::fs::remove_dir_all(admin)
        .with_context(|| format!("retiring Git registration {}", admin.display()))
}
