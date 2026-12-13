//! Initialize private preset copies through staged, bounded, non-following traversal.
//! Network preparation owns resolver files; state owns private-copy paths and lifetime.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::presets::SandboxPreset;

fn metadata(path: &Path) -> Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// Missing host sources are optional. Existing copies preserve all agent changes.
/// Source symlinks are omitted, including directory links and dangling links.
/// A private root must itself be a real file or directory.
pub(super) fn seed_into(
    pr: &SandboxPreset,
    host: &str,
    copy: &Path,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    if metadata(copy)?.is_some() {
        return Ok(());
    }
    let host = Path::new(host);
    let Some(meta) = metadata(host)? else {
        return Ok(());
    };
    anyhow::ensure!(
        !meta.file_type().is_symlink(),
        "private source {} must not be a symlink",
        host.display()
    );
    anyhow::ensure!(
        meta.is_file() || meta.is_dir(),
        "private source {} must be a file or directory",
        host.display()
    );
    let parent = copy.parent().context("private copy has no parent")?;
    std::fs::create_dir_all(parent)?;
    let stage = parent.join(format!(".seed-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        copy_selected(pr, host, &stage, meta.is_file(), environment)?;
        publish(&stage, copy)
    })();
    // Clean failed staging and a staged copy superseded by another initializer.
    if let Ok(Some(meta)) = metadata(&stage) {
        if meta.is_dir() {
            drop(std::fs::remove_dir_all(&stage));
        } else {
            drop(std::fs::remove_file(&stage));
        }
    }
    result.with_context(|| format!("seeding {} from {}", copy.display(), host.display()))
}

fn copy_selected(
    pr: &SandboxPreset,
    host: &Path,
    stage: &Path,
    file: bool,
    environment: &crate::desktop::Environment,
) -> Result<()> {
    if file {
        std::fs::copy(host, stage)?;
        return Ok(());
    }
    std::fs::create_dir(stage)?;
    let skip: Vec<PathBuf> = pr
        .skip
        .iter()
        .chain(&pr.shared)
        .map(|raw| environment.expand(raw))
        .filter(|path| !path.is_empty())
        .map(|path| crate::paths::normalize(Path::new(&path)))
        .collect::<Result<_>>()?;
    for entry in std::fs::read_dir(host)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            seed(&entry.path(), &stage.join(entry.file_name()), &skip, 0)?;
        }
    }
    for raw in &pr.seed {
        let from = PathBuf::from(environment.expand(raw));
        let Ok(rel) = from.strip_prefix(host) else {
            continue;
        };
        // Preset validation guards containment, but do not let lexical traversal
        // escape staging when this helper is used independently.
        anyhow::ensure!(
            !rel.components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "seed path contains parent traversal"
        );
        // A seed's intermediate parents must not be symlinks either.
        let mut ancestor = host.to_path_buf();
        let mut linked = false;
        for component in rel.components() {
            ancestor.push(component);
            if metadata(&ancestor)?.is_some_and(|meta| meta.file_type().is_symlink()) {
                linked = true;
                break;
            }
        }
        if !linked {
            seed(&from, &stage.join(rel), &skip, 0)?;
        }
    }
    Ok(())
}

/// Copy a directory tree into `to`, which a sandboxed agent may be writing to at the same
/// time. Links are never followed on either side: source links are left out, and the
/// destination is walked through directory handles opened without following, so a link the
/// agent plants (`hooks -> ~/.config/autostart`) is replaced, never written through. Each
/// file is written under a temporary name and renamed over the old entry. `skip` is left out;
/// it is resolved here the same way each source is, so a caller's lexical paths still match
/// when an ancestor (a symlinked home, say) is a link. An entry that cannot be resolved (a
/// dangling link) keeps its lexical path: copying never follows links, so it can only skip more.
pub(crate) fn copy_tree(from: &Path, to: &Path, skip: &[PathBuf]) -> Result<()> {
    let skip: Vec<PathBuf> = skip
        .iter()
        .map(|path| crate::paths::normalize(path).unwrap_or_else(|_| path.clone()))
        .collect();
    if metadata(to)?.is_none() {
        std::fs::create_dir_all(to)?;
    }
    let root = open_dir(None, to)?;
    copy_dir(from, &root, &skip, 0)
}

fn copy_dir(from: &Path, dir: &std::os::fd::OwnedFd, skip: &[PathBuf], depth: usize) -> Result<()> {
    use std::os::fd::AsRawFd;
    anyhow::ensure!(
        depth < 128,
        "copy directory nesting exceeds 128 at {}",
        from.display()
    );
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let Some(meta) = metadata(&source)? else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let resolved = crate::paths::normalize(&source)?;
        if skip.iter().any(|path| resolved.starts_with(path)) {
            continue;
        }
        let name = entry.file_name();
        if meta.is_file() {
            copy_file_at(&source, dir.as_raw_fd(), Path::new(&name))
                .with_context(|| format!("copying {}", source.display()))?;
        } else if meta.is_dir() {
            let child = child_dir(dir.as_raw_fd(), Path::new(&name))
                .with_context(|| format!("copying {}", source.display()))?;
            copy_dir(&source, &child, skip, depth + 1)?;
        } else {
            anyhow::bail!("{} is not a regular file or directory", source.display());
        }
    }
    Ok(())
}

fn open_dir(dir: Option<std::os::fd::RawFd>, path: &Path) -> nix::Result<std::os::fd::OwnedFd> {
    use nix::fcntl::OFlag;
    use std::os::fd::FromRawFd;
    let fd = nix::fcntl::openat(
        dir,
        path,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )?;
    // SAFETY: openat returned a new descriptor that nothing else owns.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// The directory `name` inside `dir`, made when missing; a link or file in its place is
/// removed first.
fn child_dir(dir: std::os::fd::RawFd, name: &Path) -> Result<std::os::fd::OwnedFd> {
    use nix::errno::Errno;
    match open_dir(Some(dir), name) {
        Ok(fd) => return Ok(fd),
        Err(Errno::ENOENT) => {}
        Err(Errno::ELOOP | Errno::ENOTDIR) => {
            nix::unistd::unlinkat(Some(dir), name, nix::unistd::UnlinkatFlags::NoRemoveDir)?;
        }
        Err(error) => return Err(error.into()),
    }
    match nix::sys::stat::mkdirat(
        Some(dir),
        name,
        nix::sys::stat::Mode::from_bits_truncate(0o755),
    ) {
        Ok(()) | Err(Errno::EEXIST) => {}
        Err(error) => return Err(error.into()),
    }
    // A link swapped in after mkdirat fails here rather than being followed.
    Ok(open_dir(Some(dir), name)?)
}

fn copy_file_at(from: &Path, dir: std::os::fd::RawFd, name: &Path) -> Result<()> {
    use nix::fcntl::OFlag;
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut source = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(from)?;
    let meta = source.metadata()?;
    anyhow::ensure!(meta.is_file(), "{} changed while copying", from.display());
    let temp = PathBuf::from(format!(".slopworld-copy-{}", uuid::Uuid::new_v4()));
    let fd = nix::fcntl::openat(
        Some(dir),
        &temp,
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::from_bits_truncate(0o600),
    )?;
    // SAFETY: openat returned a new descriptor that nothing else owns.
    let mut target = unsafe { std::fs::File::from_raw_fd(fd) };
    let result = (|| -> Result<()> {
        std::io::copy(&mut source, &mut target)?;
        target.set_permissions(std::fs::Permissions::from_mode(
            meta.permissions().mode() & 0o777,
        ))?;
        // Renaming replaces a link at `name` itself, never its target.
        nix::fcntl::renameat(Some(dir), &temp, Some(dir), name)?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) =
            nix::unistd::unlinkat(Some(dir), &temp, nix::unistd::UnlinkatFlags::NoRemoveDir)
    {
        tracing::warn!("removing {}: {error}", temp.display());
    }
    result
}

fn seed(from: &Path, to: &Path, skip: &[PathBuf], depth: usize) -> Result<()> {
    let Some(meta) = metadata(from)? else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let resolved = crate::paths::normalize(from)?;
    if skip.iter().any(|path| resolved.starts_with(path)) {
        return Ok(());
    }
    anyhow::ensure!(
        depth < 128,
        "seed directory nesting exceeds 128 at {}",
        from.display()
    );
    if meta.is_file() {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        copy_regular(from, to)?;
    } else if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            seed(&entry.path(), &to.join(entry.file_name()), skip, depth + 1)?;
        }
    } else {
        anyhow::bail!("seed {} is not a regular file or directory", from.display());
    }
    Ok(())
}

/// A writable sandbox could swap the leaf for a symlink (or FIFO) after the lstat
/// above. Open without following, check the opened file, and copy from that descriptor.
fn copy_regular(from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut source = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(from)?;
    let meta = source.metadata()?;
    anyhow::ensure!(
        meta.is_file(),
        "seed {} changed while copying",
        from.display()
    );
    let mut target = std::fs::File::create(to)?;
    std::io::copy(&mut source, &mut target)?;
    target.set_permissions(std::fs::Permissions::from_mode(
        meta.permissions().mode() & 0o7777,
    ))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn publish(stage: &Path, copy: &Path) -> Result<()> {
    use nix::fcntl::{RenameFlags, renameat2};
    match renameat2(None, stage, None, copy, RenameFlags::RENAME_NOREPLACE) {
        Ok(()) | Err(nix::errno::Errno::EEXIST) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(target_os = "linux"))]
fn publish(stage: &Path, copy: &Path) -> Result<()> {
    anyhow::ensure!(
        metadata(copy)?.is_none(),
        "private copy appeared during initialization"
    );
    std::fs::rename(stage, copy)?;
    Ok(())
}

#[cfg(test)]
#[path = "seed_tests.rs"]
mod tests;
