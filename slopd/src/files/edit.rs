//! Compare the editor's baseline and atomically publish its replacement in the same directory.
use super::{preview::READ_LIMIT_BYTES, preview_scope};
use anyhow::{Result, ensure};
use std::{
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::Path,
};

pub(crate) fn save(root: &Path, path: &Path, original: &str, text: &str) -> Result<()> {
    ensure!(
        text.len() <= READ_LIMIT_BYTES && original.len() <= READ_LIMIT_BYTES,
        "File exceeds the editor size limit."
    );
    let resolved = path.canonicalize()?;
    let (dir, name) = preview_scope::parent(root, &resolved)?;
    // Keep the directory fixed across staging, validation and rename. Serialize saves from other panes.
    fs2::FileExt::lock_exclusive(&dir)?;
    let directory = std::path::PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let destination = directory.join(name);
    let current = preview_scope::open(root, path)?;
    // Require write permission on the source even when the parent permits replacement.
    let mut writable = std::fs::OpenOptions::new()
        .write(true)
        .open(format!("/proc/self/fd/{}", current.as_raw_fd()))?;
    let meta = current.metadata()?;
    let mut baseline = Vec::new();
    current
        .take(super::preview::READ_LIMIT + 1)
        .read_to_end(&mut baseline)?;
    ensure!(
        baseline == original.as_bytes(),
        "File changed on disk. Copy your edits or reload before saving."
    );
    if meta.nlink() > 1 {
        // A rename would detach this name from the file's other links. Write the same inode
        // instead, giving up atomicity for a file that is shared by name.
        writable.set_len(0)?;
        writable.write_all(text.as_bytes())?;
        writable.sync_all()?;
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(meta.mode() & 0o777))?;
    let latest = destination.symlink_metadata()?;
    ensure!(
        latest.dev() == meta.dev()
            && latest.ino() == meta.ino()
            && latest.ctime() == meta.ctime()
            && latest.ctime_nsec() == meta.ctime_nsec(),
        "File changed during save."
    );
    // Make the contents durable before the rename publishes them, and the rename after.
    temp.as_file().sync_all()?;
    temp.persist(destination)?;
    dir.sync_all()?;
    Ok(())
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
