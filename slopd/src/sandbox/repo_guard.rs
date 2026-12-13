//! Read-only mounts over the repository files that make the user's own Git run code on
//! the host: hooks, repository config, and the pointers that pick which Git directory a
//! linked checkout uses. An agent that could write them would run code outside its
//! sandbox the next time the user runs Git in that checkout (a host shell, an IDE, the
//! Git tab). Everything else in the Git directory stays writable, so agents still
//! commit, branch, fetch and add worktrees.
//!
//! `worktrees::validated_metadata_paths` owns which Git metadata a checkout may mount;
//! `resolve_mounts` in the parent module resolves the project mounts and then hands the
//! whole layout here. The guard works in stages:
//! 1. discover the paths Git on the host would trust (no side effects);
//! 2. keep only those the sandbox exposes writable at their own host path: a path the
//!    user hid, mounted read-only or covered with another source needs nothing, and
//!    binding it would undo the user's mount;
//! 3. prepare them: create a missing hooks directory or config placeholder, refuse links;
//! 4. pin every plain directory between a kept path and its mount root as a writable
//!    self-bind placed right after that covering mount, so it becomes a mount point the
//!    agent cannot rename aside (with the protected file inside) and replace with an
//!    unprotected copy; later project mounts still apply over the pins;
//! 5. bind the kept paths read-only, last.
//!
//! Paths of this checkout fail the launch when they are not what Git expects. Paths of
//! sibling worktrees in the shared Git directory are skipped instead: any agent in the
//! repository can write there, and slopd removes worker worktrees on the host while
//! others run, so their binds are also `-try`.
//!
//! Files are bound on their host dentries: Git on the host replaces `config` by rename,
//! which detaches the sandbox's bind until the agent restarts (SW-230).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::config::MountMode;

use super::ResolvedMount;

/// Add the guard's pins and read-only binds to the resolved project mounts.
/// `metadata` is the checkout's validated external Git metadata: empty for a primary
/// checkout, else its Git directory first and the common directory last.
pub(super) fn apply(
    mounts: &mut Vec<ResolvedMount>,
    dir: &str,
    metadata: &[PathBuf],
) -> Result<()> {
    // Discover and filter against the layout as resolved, before anything is added.
    let mut kept = Vec::new();
    for target in discover(Path::new(dir), metadata)? {
        let Some(mount) = covering(mounts, &target.path).and_then(|index| mounts.get(index)) else {
            continue;
        };
        if writable_at_host_path(mount, &target.path) && prepare(&target)? {
            kept.push(target);
        }
    }

    let mut pins: Vec<(usize, Pin)> = Vec::new();
    for target in &kept {
        for ancestor in target.path.ancestors().skip(1) {
            let Some((index, mount)) = covering(mounts, ancestor)
                .and_then(|index| mounts.get(index).map(|mount| (index, mount)))
            else {
                break;
            };
            // A mount root is already a mount point; above a read-only or foreign
            // mount a rename does not reach the host path.
            if Path::new(&mount.guest_dir) == ancestor || !writable_at_host_path(mount, ancestor) {
                break;
            }
            match pins.iter_mut().find(|(_, pin)| pin.path == ancestor) {
                Some((_, pin)) => pin.optional &= target.optional,
                None => pins.push((
                    index,
                    Pin {
                        path: ancestor.to_owned(),
                        optional: target.optional,
                    },
                )),
            }
        }
    }
    // A parent pin binds from the host and would cover a child pin placed before it.
    pins.sort_by_key(|(index, pin)| (*index, pin.path.components().count()));

    let resolved = std::mem::take(mounts);
    let mut pins = pins.into_iter().peekable();
    for (index, mount) in resolved.into_iter().enumerate() {
        mounts.push(mount);
        while let Some((_, pin)) = pins.next_if(|(at, _)| *at == index) {
            mounts.push(self_bind(&pin.path, MountMode::Rw, pin.optional));
        }
    }
    for target in kept {
        mounts.push(self_bind(&target.path, MountMode::Ro, target.optional));
    }
    Ok(())
}

struct Pin {
    path: PathBuf,
    optional: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The hooks directory: created empty when missing, so none can be created later.
    Hooks,
    /// A config file: created empty when missing; an empty Git config means nothing.
    Config,
    /// A file that must already exist.
    Existing,
}

#[derive(Debug)]
struct Target {
    path: PathBuf,
    kind: Kind,
    /// A sibling worktree's path: skipped when missing or malformed, bound with `-try`.
    optional: bool,
}

impl Target {
    fn own(path: PathBuf, kind: Kind) -> Self {
        Self {
            path,
            kind,
            optional: false,
        }
    }

    fn sibling(path: PathBuf) -> Self {
        Self {
            path,
            kind: Kind::Existing,
            optional: true,
        }
    }
}

/// The paths Git on the host trusts for this checkout and its sibling worktrees.
fn discover(dir: &Path, metadata: &[PathBuf]) -> Result<Vec<Target>> {
    let dot = dir.join(".git");
    let mut out = Vec::new();
    let is_dir = match std::fs::symlink_metadata(&dot) {
        Ok(meta) => meta.is_dir(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| format!("inspect {}", dot.display())),
    };
    let common = if is_dir {
        metadata.last().cloned().unwrap_or(dot)
    } else if let Some(common) = metadata.last() {
        // A linked checkout's `.git` file names its Git directory, whose `commondir`
        // names the directory holding the config and hooks Git uses.
        out.push(Target::own(dot, Kind::Existing));
        common.clone()
    } else {
        // Not a repository (yet): nothing of the user's runs Git from here.
        return Ok(Vec::new());
    };

    out.push(Target::own(common.join("hooks"), Kind::Hooks));
    out.push(Target::own(common.join("config"), Kind::Config));
    // Git reads it only under `extensions.worktreeConfig`, which the protected config sets.
    out.push(Target::own(common.join("config.worktree"), Kind::Config));
    let own_gitdir = metadata.first().filter(|_| metadata.len() > 1);
    if let Some(gitdir) = own_gitdir {
        out.push(Target::own(gitdir.join("commondir"), Kind::Existing));
        out.push(Target::own(gitdir.join("config.worktree"), Kind::Config));
    }
    // Every other linked worktree of the repository: an agent that can write the common
    // directory could otherwise redirect a sibling checkout to a planted Git directory,
    // and one that can reach a sibling checkout could rewrite its `.git` pointer.
    // Siblings get no placeholders: slopd never writes into other agents' metadata.
    for gitdir in sibling_gitdirs(&common) {
        if Some(&gitdir) == own_gitdir {
            continue;
        }
        out.push(Target::sibling(gitdir.join("commondir")));
        out.push(Target::sibling(gitdir.join("config.worktree")));
        if let Some(pointer) = checkout_pointer(&gitdir) {
            out.push(Target::sibling(pointer));
        }
    }
    // The same path can come from this checkout and from the sibling scan.
    let mut unique: Vec<Target> = Vec::new();
    for target in out {
        if !unique.iter().any(|seen| seen.path == target.path) {
            unique.push(target);
        }
    }
    Ok(unique)
}

/// Linked worktree entries; an unreadable or odd `worktrees` is skipped, not fatal,
/// because any agent in the repository can write it.
fn sibling_gitdirs(common: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return Vec::new();
    };
    let mut gitdirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    gitdirs.sort();
    gitdirs
}

/// The checkout `.git` file a worktree entry's `gitdir` names.
fn checkout_pointer(gitdir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(gitdir.join("gitdir")).ok()?;
    let path = gitdir.join(text.trim());
    // Lexically clean `..` (relative worktree paths): the mount filter compares paths.
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                clean.pop();
            }
            std::path::Component::CurDir => {}
            other => clean.push(other),
        }
    }
    Some(clean)
}

/// The last mount whose target contains `path`: the one the sandbox shows there.
fn covering(mounts: &[ResolvedMount], path: &Path) -> Option<usize> {
    mounts.iter().rposition(|m| path.starts_with(&m.guest_dir))
}

/// Whether the agent can write `path` and reach the host file of the same name there.
fn writable_at_host_path(mount: &ResolvedMount, path: &Path) -> bool {
    matches!(mount.mode, MountMode::Rw | MountMode::Cache)
        && path
            .strip_prefix(&mount.guest_dir)
            .is_ok_and(|rest| Path::new(&mount.host_dir).join(rest) == path)
}

/// Make the target bindable. Ok(false) skips a sibling path that is gone or malformed.
fn prepare(target: &Target) -> Result<bool> {
    let path = &target.path;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) if target.optional => {
            tracing::warn!("skipping Git guard for {}: {error}", path.display());
            return Ok(false);
        }
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    };
    let problem = match (&meta, target.kind) {
        (Some(meta), _) if meta.file_type().is_symlink() => {
            "is a symbolic link; the sandbox cannot write-protect it"
        }
        (Some(meta), Kind::Hooks) if !meta.is_dir() => "is not a directory",
        (Some(meta), Kind::Config | Kind::Existing) if !meta.is_file() => "is not a regular file",
        (Some(_), _) => return Ok(true),
        (None, _) if target.optional => return Ok(false),
        (None, Kind::Existing) => "is missing",
        (None, Kind::Hooks) => {
            std::fs::create_dir(path)
                .with_context(|| format!("create Git hooks directory {}", path.display()))?;
            return Ok(true);
        }
        (None, Kind::Config) => {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("create empty {}", path.display()))?;
            return Ok(true);
        }
    };
    if target.optional {
        tracing::warn!("skipping Git guard for {}: it {problem}", path.display());
        return Ok(false);
    }
    bail!("{} {problem}", path.display())
}

fn self_bind(path: &Path, mode: MountMode, optional: bool) -> ResolvedMount {
    let path = path.to_string_lossy().into_owned();
    ResolvedMount {
        host_dir: path.clone(),
        guest_dir: path,
        mode,
        optional,
    }
}

#[cfg(test)]
#[path = "repo_guard_tests.rs"]
mod tests;
