//! Read-only mounts over the repository files that make the user's own Git run code on
//! the host: hooks, repository config, and the pointers that pick which Git directory a
//! linked checkout uses. An agent that could write them would run code outside its
//! sandbox the next time the user runs Git in that checkout (a host shell, an IDE, the
//! Git tab). Everything else in the Git directory stays writable, so agents still
//! commit, branch, fetch and add worktrees.
//!
//! `worktrees::validated_metadata_paths` owns which Git metadata a checkout may mount;
//! `resolve_mounts` in the parent module places these mounts after the checkout and that
//! metadata so they win.
//!
//! The files are bound on their host dentries: Git on the host replaces `config` by
//! rename, which detaches the sandbox's bind until the agent restarts (SW-230). Inside
//! the sandbox every protected path is a mount point, so the agent can neither write it
//! nor rename or remove it, nor rename the directory that holds it.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::config::MountMode;

use super::ResolvedMount;

/// Mounts protecting the checkout at `dir`. `metadata` is the checkout's validated
/// external Git metadata: empty for a primary checkout, else its Git directory first and
/// the common directory last. Missing hooks and per-worktree config files are created
/// empty first, so each bind has a target and the agent cannot create one later.
pub(super) fn mounts(dir: &str, metadata: &[PathBuf]) -> Result<Vec<ResolvedMount>> {
    let dot = Path::new(dir).join(".git");
    let mut out = Vec::new();
    let is_dir = match std::fs::symlink_metadata(&dot) {
        Ok(meta) => meta.is_dir(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).with_context(|| format!("inspect {}", dot.display())),
    };
    let common = if is_dir {
        // Pin `.git` as a mount point so the agent cannot move it aside and put an
        // unprotected copy in its place. The checkout above it is writable.
        out.push(ResolvedMount {
            host_dir: path_string(&dot),
            guest_dir: path_string(&dot),
            mode: MountMode::Rw,
        });
        metadata.last().cloned().unwrap_or(dot)
    } else if let Some(common) = metadata.last() {
        // A linked checkout's `.git` file names its Git directory, whose `commondir`
        // (covered below) names the directory holding the config and hooks Git uses.
        out.push(read_only(&existing_file(&dot)?));
        common.clone()
    } else {
        // Not a repository (yet): nothing of the user's runs Git from here.
        return Ok(Vec::new());
    };

    out.push(read_only(&directory(&common.join("hooks"))?));
    out.push(read_only(&regular_file(&common.join("config"))?));
    // Git reads it only under `extensions.worktreeConfig`, which the protected config sets.
    out.push(read_only(&regular_file(&common.join("config.worktree"))?));
    // Every linked worktree of the repository, not only this one: an agent that can
    // write the common directory could otherwise redirect a sibling checkout.
    for gitdir in linked_gitdirs(&common)? {
        out.push(read_only(&existing_file(&gitdir.join("commondir"))?));
        out.push(read_only(&regular_file(&gitdir.join("config.worktree"))?));
    }
    Ok(out)
}

fn linked_gitdirs(common: &Path) -> Result<Vec<PathBuf>> {
    let worktrees = common.join("worktrees");
    let entries = match std::fs::read_dir(&worktrees) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("read {}", worktrees.display()));
        }
    };
    let mut gitdirs = Vec::new();
    for entry in entries {
        let entry = entry?;
        // Git only follows linked worktree entries that are directories with a commondir.
        if entry.file_type()?.is_dir() && entry.path().join("commondir").exists() {
            gitdirs.push(entry.path());
        }
    }
    gitdirs.sort();
    Ok(gitdirs)
}

fn read_only(path: &Path) -> ResolvedMount {
    ResolvedMount {
        host_dir: path_string(path),
        guest_dir: path_string(path),
        mode: MountMode::Ro,
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A link would put the mount on its target and leave the link itself replaceable.
fn refuse_link(path: &Path, meta: &std::fs::Metadata) -> Result<()> {
    if meta.file_type().is_symlink() {
        bail!(
            "{} is a symbolic link; the sandbox cannot write-protect it",
            path.display()
        );
    }
    Ok(())
}

fn directory(path: &Path) -> Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            refuse_link(path, &meta)?;
            if !meta.is_dir() {
                bail!("{} is not a directory", path.display());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(path)
                .with_context(|| format!("create Git hooks directory {}", path.display()))?;
        }
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    }
    Ok(path.to_owned())
}

/// A regular file, created empty when missing. An empty Git config means nothing.
fn regular_file(path: &Path) -> Result<PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => existing_file(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("create empty {}", path.display()))?;
            Ok(path.to_owned())
        }
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

fn existing_file(path: &Path) -> Result<PathBuf> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("inspect {}", path.display()))?;
    refuse_link(path, &meta)?;
    if !meta.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    Ok(path.to_owned())
}

#[cfg(test)]
#[path = "repo_guard_tests.rs"]
mod tests;
