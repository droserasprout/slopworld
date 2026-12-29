//! Filesystem paths, metadata and atomic publication; test_support owns test overrides.

use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Discover entries in filename order. Missing directories are empty; callers
/// decide whether other read failures abort a reload or are skipped at startup.
/// Catalog owners retain extension, parsing, and duplicate-resolution policy.
pub(crate) fn read_sorted_dir(
    dir: &Path,
    mut on_error: impl FnMut(std::io::Error) -> std::io::Result<()>,
) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                on_error(error)?;
            }
            return Ok(Vec::new());
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(error) => on_error(error)?,
        }
    }
    paths.sort();
    Ok(paths)
}

/// Store temporary work under `/tmp` so the host controls its removal.
pub const TEMP_ROOT: &str = "/tmp/slopworld";

/// Generate the temporary directory path from the project name.
pub fn temp_dir(name: &str) -> String {
    format!("{TEMP_ROOT}/{}", temp_slug(name))
}

/// Shared name normalization for temporary project previews and creation.
pub fn temp_slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.trim().chars() {
        if ch.is_whitespace() || matches!(ch, ':' | '.' | '/') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(ch);
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "library".into()
    } else {
        out.to_string()
    }
}

fn temp_path(path: &Path) -> PathBuf {
    // Exclusive creation owns this unique sibling; leftovers cannot block a retry.
    path.with_file_name(format!(
        "{TEMP_PREFIX}{}{TEMP_SUFFIX}",
        uuid::Uuid::new_v4()
    ))
}

const TEMP_PREFIX: &str = ".slopworld-";
const TEMP_SUFFIX: &str = ".tmp";
/// slopctl writes endpoint descriptors through these (`bin/slopctl/peer_store.rs`).
const PEER_TEMP_PREFIX: &str = ".peer-";
/// slopctl may be writing one right now, and never takes this long.
const PEER_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(60);

fn is_leftover_temp(entry: &std::fs::DirEntry) -> bool {
    let name = entry.file_name();
    let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(TEMP_SUFFIX)) else {
        return false;
    };
    let unique = |id: &str| uuid::Uuid::try_parse(id).is_ok();
    if stem.strip_prefix(TEMP_PREFIX).is_some_and(unique) {
        return true;
    }
    stem.strip_prefix(PEER_TEMP_PREFIX).is_some_and(unique)
        && entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > PEER_TEMP_AGE))
}

/// Remove the temporary files of writes a crash or shutdown cut off, in `dir` and `depth`
/// levels below it. They are never valid state, and some are copies of credentials. Only for
/// startup, while this process is the stores' owner and has no write in flight.
pub(crate) fn sweep_temp_files(dir: &Path, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // Links are not followed: what they name is not ours to clean.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth > 0 {
            sweep_temp_files(&entry.path(), depth - 1);
        } else if kind.is_file() && is_leftover_temp(&entry) {
            let path = entry.path();
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!("removed {}, left by an unfinished write", path.display()),
                Err(error) => tracing::warn!("removing {}: {error}", path.display()),
            }
        }
    }
}

fn cleanup_temp(path: &Path) {
    drop(std::fs::remove_file(path));
}

/// Directories slopd creates hold settings, credentials, presets and records, so they are
/// owner-only (`0700`) whatever the umask. Existing directories keep their mode.
pub(crate) fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    builder.mode(0o700);
    builder.create(path)
}

/// Creates `path` owner-only (`0600`) when it is missing; an existing file keeps its contents
/// and mode.
pub(crate) fn create_private_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
        .map(drop)
}

/// Mode of every store, record and descriptor slopd writes.
const PRIVATE: u32 = 0o600;

/// Replace a file, owner-only (`0600`), through a temporary path in the same directory,
/// creating missing parents owner-only.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    publish_atomic(path, text.as_bytes(), PRIVATE, false, true)
}

/// [`write_atomic`] for binary contents.
pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    publish_atomic(path, bytes, PRIVATE, false, true)
}

/// [`write_atomic`] for a script only its owner may run (`0700`).
pub(crate) fn write_atomic_script(path: &Path, text: &str) -> Result<()> {
    publish_atomic(path, text.as_bytes(), 0o700, false, true)
}

/// Publish a complete file only if its identity is still unoccupied. Hard-linking
/// a fully written sibling reserves atomically without exposing an empty record.
pub(crate) fn create_atomic(path: &Path, text: &str) -> Result<()> {
    publish_atomic(path, text.as_bytes(), PRIVATE, true, true)
}

/// [`write_atomic`] off the async executor. Dropping the caller does not stop a started write,
/// so a lock that orders writes must be held by a task that outlives the caller.
pub async fn write_atomic_async(path: &Path, text: &str) -> Result<()> {
    publish_blocking(path.to_owned(), text.to_owned(), false, true).await
}

/// [`create_atomic`] off the async executor, with the cancellation of [`write_atomic_async`].
pub(crate) async fn create_atomic_async(path: &Path, text: &str) -> Result<()> {
    publish_blocking(path.to_owned(), text.to_owned(), true, true).await
}

/// [`write_atomic_async`] without the disk sync, which can take seconds on a busy disk. Only
/// for private files that nothing depends on after a power loss: that may leave one empty.
pub(crate) async fn write_unsynced(path: PathBuf, text: String) -> Result<()> {
    publish_blocking(path, text, false, false).await
}

async fn publish_blocking(path: PathBuf, text: String, exclusive: bool, sync: bool) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        publish_atomic(&path, text.as_bytes(), PRIVATE, exclusive, sync)
    })
    .await?
}

fn publish_atomic(path: &Path, bytes: &[u8], mode: u32, exclusive: bool, sync: bool) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(parent) = path.parent() {
        create_private_dir_all(parent)?;
    }
    #[cfg(test)]
    check_write_fault(path)?;
    let tmp = temp_path(path);
    let mut created = false;
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        created = true;
        file.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        // Sync before the rename publishes, or a crash can leave an empty or truncated file.
        if sync {
            file.sync_data()
                .with_context(|| format!("syncing {}", tmp.display()))?;
        }
        // The umask can have narrowed the mode the file was created with.
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
        drop(file);
        if exclusive {
            std::fs::hard_link(&tmp, path)
                .with_context(|| format!("reserving {}", path.display()))?;
            // Publication has committed. A leftover temporary sibling must not
            // turn a successful creation into a reported failure.
            cleanup_temp(&tmp);
            Ok(())
        } else {
            std::fs::rename(&tmp, path).with_context(|| format!("installing {}", path.display()))
        }
    })();
    if result.is_err() && created {
        cleanup_temp(&tmp);
    }
    result
}

/// Return the daemon's user configuration directory.
pub fn config_root() -> PathBuf {
    application_root(crate::shared::application_paths::Root::Config)
}

/// Select the root settings document without relocating the other roots.
pub fn config_file() -> PathBuf {
    config_root().join("config.toml")
}

/// Return the daemon's cache directory. `SLOPD_CACHE` replaces the default path.
pub fn cache_root() -> PathBuf {
    application_root(crate::shared::application_paths::Root::Cache)
}

/// Return the daemon's local data directory, independently of configuration.
pub fn data_root() -> PathBuf {
    application_root(crate::shared::application_paths::Root::Data)
}

#[cfg(not(test))]
fn application_root(root: crate::shared::application_paths::Root) -> PathBuf {
    root.resolve()
}

// Tests never resolve the developer's real roots; see test_support::application_root.
#[cfg(test)]
use crate::test_support::application_root;

/// Return the latest readable modification time from the directory and its entries.
pub fn dir_stamp(dir: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(dir).ok()?;
    let newest = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter_map(|m| m.modified().ok())
        .max();
    let own = std::fs::metadata(dir).ok().and_then(|m| m.modified().ok());
    match (newest, own) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;

#[cfg(test)]
static WRITE_FAULTS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
#[cfg(test)]
static NEXT_WRITE_FAULTS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Scoped failure for a file or directory subtree at the persistence boundary,
/// independent of temp naming and process privileges.
#[cfg(test)]
pub(crate) struct WriteFault(PathBuf);

#[cfg(test)]
pub(crate) fn fail_writes(path: &Path) -> WriteFault {
    WRITE_FAULTS.lock().unwrap().push(path.to_owned());
    WriteFault(path.to_owned())
}

/// Fails only the next write to a file, or below a directory: what the caller writes after
/// the failure succeeds.
#[cfg(test)]
pub(crate) fn fail_next_write(path: &Path) {
    NEXT_WRITE_FAULTS.lock().unwrap().push(path.to_owned());
}

/// Whether a failure `fail_next_write` set has not happened yet.
#[cfg(test)]
pub(crate) fn next_write_fails(path: &Path) -> bool {
    NEXT_WRITE_FAULTS
        .lock()
        .unwrap()
        .iter()
        .any(|fault| fault == path)
}

#[cfg(test)]
impl Drop for WriteFault {
    fn drop(&mut self) {
        WRITE_FAULTS.lock().unwrap().retain(|path| path != &self.0);
    }
}

#[cfg(test)]
pub(crate) fn check_write_fault(path: &Path) -> Result<()> {
    let mut next = NEXT_WRITE_FAULTS
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(at) = next.iter().position(|fault| path.starts_with(fault)) {
        next.remove(at);
        anyhow::bail!("injected persistence failure");
    }
    drop(next);
    anyhow::ensure!(
        !WRITE_FAULTS
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .any(|fault| path.starts_with(fault)),
        "injected persistence failure"
    );
    Ok(())
}

/// Resolve existing path components and keep the missing suffix.
/// Safety checks then account for symlinks in existing parents.
/// Presets can still specify paths for software that this machine does not have.
pub(crate) fn normalize(path: &Path) -> Result<PathBuf> {
    let mut missing: Vec<OsString> = Vec::new();
    let mut probe = std::path::absolute(path)?;
    loop {
        match std::fs::canonicalize(&probe) {
            Ok(mut resolved) => {
                for name in missing.iter().rev() {
                    resolved.push(name);
                }
                let normalized = lexical_path(&resolved);
                // A missing `child/..` can reveal an existing alias after
                // normalization. Resolve that spelling again instead of
                // assuming the entire suffix is still missing.
                if missing.iter().any(|name| name == "..") {
                    return normalize(&normalized);
                }
                return Ok(normalized);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // An existing dangling symlink is an unresolved alias, not an
                // optional missing suffix. Permission and other lookup failures
                // must likewise never fall back to a lexical allow decision.
                match std::fs::symlink_metadata(&probe) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Ok(_) => {
                        return Err(error).with_context(|| {
                            format!("resolving existing safety path {}", probe.display())
                        });
                    }
                    Err(error) => return Err(error).context("looking up safety path"),
                }
                let name = probe
                    .components()
                    .next_back()
                    .context("safety path has no existing ancestor")?;
                missing.push(name.as_os_str().to_owned());
                anyhow::ensure!(probe.pop(), "safety path has no existing ancestor");
            }
            Err(error) => {
                return Err(error).with_context(|| format!("resolving {}", probe.display()));
            }
        }
    }
}

/// Normalize `.` and `..` without following symlinks.
/// `normalize` first follows symlinks where possible.
/// Use this only for suffixes below successfully resolved existing parents.
fn lexical_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}
