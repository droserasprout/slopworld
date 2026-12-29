//! Directories of temporary projects. Their root has a fixed name in `/tmp`, where another
//! account can create it, or a project directory in it, before the daemon does. An agent
//! would run hooks found there, so every use proves that both belong to this user.
//! `errands` claims a new directory; `start` reopens one, or makes it again once the host
//! cleaned `/tmp`.

use anyhow::{Context, Result, bail};
use std::fs::{DirBuilder, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// A directory made for an errand that is not published yet. Dropping it removes the
/// directory again, unless it holds files.
#[derive(Debug)]
pub(in crate::session) struct ClaimedDir(Option<PathBuf>);

impl ClaimedDir {
    /// The errand is live: its directory now follows the host's `/tmp` cleanup.
    pub(in crate::session) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for ClaimedDir {
    fn drop(&mut self) {
        if let Some(dir) = &self.0 {
            drop(std::fs::remove_dir(dir));
        }
    }
}

/// Make `dir` for a new errand; `None` if the name is taken, whatever holds it.
pub(in crate::session) fn claim(root: &Path, dir: &Path) -> Result<Option<ClaimedDir>> {
    secure_root(root)?;
    Ok(make(dir)?.then(|| ClaimedDir(Some(dir.to_owned()))))
}

/// Open the directory of a temporary project that exists already, and make it if missing.
pub(super) fn open(root: &Path, dir: &Path) -> Result<()> {
    if dir.parent() != Some(root) {
        // Only a record edited by hand names another place, which is then the user's choice.
        return std::fs::create_dir_all(dir)
            .with_context(|| format!("The daemon could not create project directory {dir:?}."));
    }
    secure_root(root)?;
    make(dir)?;
    check_own(dir)
}

/// Refuse an existing `dir` below `root` unless the root and the project directory are this
/// user's: a checkout or a shell's last directory can lie inside a temporary project.
pub(super) fn verify(root: &Path, dir: &Path) -> Result<()> {
    let Ok(inside) = dir.strip_prefix(root) else {
        return Ok(());
    };
    secure_root(root)?;
    match inside.components().next() {
        Some(project) => check_own(&root.join(project)),
        None => Ok(()),
    }
}

/// Remove the directory of an errand that ended, if it left nothing there.
pub(super) fn remove_empty(root: &Path, dir: &Path) {
    if dir.parent() == Some(root) {
        drop(std::fs::remove_dir(dir));
    }
}

/// Make `root` if missing, and close it to other accounts: older versions left it open.
fn secure_root(root: &Path) -> Result<()> {
    make(root)?;
    check_own(root)?;
    // The sticky bit of `/tmp` keeps others from replacing a root that belongs to us.
    let mode = std::fs::symlink_metadata(root)
        .with_context(|| format!("checking {}", root.display()))?
        .mode();
    if mode & 0o077 != 0 {
        std::fs::set_permissions(root, Permissions::from_mode(0o700))
            .with_context(|| format!("closing {} to other users", root.display()))?;
    }
    Ok(())
}

/// Make one directory that only this user can enter; `false` if the name is taken.
fn make(dir: &Path) -> Result<bool> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error)
            .with_context(|| format!("The daemon could not create directory {}.", dir.display())),
    }
}

/// Require a real directory of this user, without following a link.
fn check_own(dir: &Path) -> Result<()> {
    let shown = dir.display();
    let meta =
        std::fs::symlink_metadata(dir).with_context(|| format!("checking directory {shown}"))?;
    if meta.is_symlink() {
        bail!(
            "Temporary projects cannot use {shown}: it is a symbolic link. Remove it and start again."
        );
    }
    if !meta.is_dir() {
        bail!(
            "Temporary projects cannot use {shown}: it is not a directory. Remove it and start again."
        );
    }
    let own = nix::unistd::geteuid().as_raw();
    if meta.uid() != own {
        bail!(
            "Temporary projects cannot use {shown}: it belongs to another user (UID {}), who can change what agents run there. Have it removed and start again.",
            meta.uid()
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "temp_dirs_tests.rs"]
mod tests;
