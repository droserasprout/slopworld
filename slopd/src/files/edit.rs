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
    save_with(root, path, original, text, std::fs::File::sync_all)
}

/// `sync` makes the replacement's contents durable.
fn save_with(
    root: &Path,
    path: &Path,
    original: &str,
    text: &str,
    sync: impl FnOnce(&std::fs::File) -> std::io::Result<()>,
) -> Result<()> {
    ensure!(
        text.len() <= READ_LIMIT_BYTES && original.len() <= READ_LIMIT_BYTES,
        "File exceeds the editor size limit."
    );
    let resolved = path.canonicalize()?;
    let (dir, name) = preview_scope::parent(root, &resolved)?;
    // Keep the directory fixed across staging, validation and rename. Serialize saves from other panes.
    dir.lock()?;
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
        unchanged(&destination.symlink_metadata()?, &meta)?;
        writable.set_len(0)?;
        writable.write_all(text.as_bytes())?;
        writable.sync_all()?;
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(&directory)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file()
        .set_permissions(std::fs::Permissions::from_mode(meta.mode() & 0o777))?;
    // Make the contents durable before the rename publishes them. A sync can take seconds, so
    // it comes before the last look at the destination, never between that and the rename.
    sync(temp.as_file())?;
    publish(temp, &destination, &meta)?;
    dir.sync_all()?;
    Ok(())
}

/// Rename the finished replacement over the destination unless someone wrote to it since
/// `compared`. Agents do not take the directory lock, so nothing slow may come in here.
fn publish(
    temp: tempfile::NamedTempFile,
    destination: &Path,
    compared: &std::fs::Metadata,
) -> Result<()> {
    unchanged(&destination.symlink_metadata()?, compared)?;
    temp.persist(destination)?;
    Ok(())
}

fn unchanged(latest: &std::fs::Metadata, compared: &std::fs::Metadata) -> Result<()> {
    ensure!(
        latest.dev() == compared.dev()
            && latest.ino() == compared.ino()
            && latest.ctime() == compared.ctime()
            && latest.ctime_nsec() == compared.ctime_nsec(),
        "File changed during save."
    );
    Ok(())
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
