//! Persistent per-session state and the operator-facing state inventory.

use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::SessionCfg;

#[cfg(test)]
mod tests;

/// Return the root directory for persistent session state.
/// Lives under the daemon data root, outside `TEMP_ROOT`, so state remains after a restart.
pub(crate) fn state_root() -> PathBuf {
    crate::paths::data_root().join("sessions")
}

/// Return the path for this session's private copy of `host`.
/// Preserve the source directory structure to keep paths with the same basename separate.
/// For example, `~/.config/opencode` and `~/.local/share/opencode` use different destinations.
pub(crate) fn private_path(state_id: &str, host: &str) -> Result<PathBuf> {
    let host = Path::new(host);
    anyhow::ensure!(
        host.is_absolute() && !host.components().any(|part| part == Component::ParentDir),
        "private source must be absolute and contain no parent components"
    );
    let root = state_root().join(crate::config::state_id_component(state_id)?);
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = host.strip_prefix(&home)
    {
        return Ok(root.join("home").join(rel));
    }
    Ok(root
        .join("root")
        .join(host.strip_prefix("/").unwrap_or(host)))
}

/// Return the persistent `/tmp` path for an agent that enables this option.
/// This directory and private preset copies share one state identity during rename, reset, trash, and restore operations.
pub(crate) fn persistent_tmp_path(s: &SessionCfg) -> Result<PathBuf> {
    Ok(state_dir(s)?.join("tmp"))
}

/// An empty file bound over hidden files. Launch creates it; preview only names it.
pub(crate) fn empty_file_path(s: &SessionCfg) -> Result<PathBuf> {
    Ok(state_dir(s)?.join("empty"))
}

/// Create the empty file read-only, replacing a non-empty file or link at its path.
pub(crate) fn prepare_empty_file(s: &SessionCfg) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = empty_file_path(s)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() == 0 => return Ok(()),
        Ok(meta) if meta.is_dir() => anyhow::bail!("{} is a directory", path.display()),
        Ok(_) => std::fs::remove_file(&path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    std::fs::write(&path, b"")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444))?;
    Ok(())
}

/// Return the persistent private directory for a configured agent.
/// The manager assigns `state_id`. Clients do not supply it.
/// An agent that reuses a deleted agent's name cannot inherit its transcripts or tool configuration.
pub(crate) fn state_dir(s: &SessionCfg) -> Result<PathBuf> {
    Ok(state_root().join(crate::config::state_id_component(&s.state_id)?))
}

fn trash_root() -> PathBuf {
    state_root().join(".trash")
}

/// Staging for deletions: entries are renamed here under the session boundary and removed
/// after it. Same filesystem, so the rename is atomic; inventory and restore never look inside.
const DETACHED: &str = ".deleting";

fn detached_root() -> PathBuf {
    state_root().join(DETACHED)
}

const TRASH_SESSION: &str = ".slopworld-session.toml";

mod inventory;
pub use inventory::StoredState;
#[cfg(test)]
use inventory::tree_size;
pub(crate) use inventory::{measure_stored_entry, stored_entry, stored_states};

/// The trash root is daemon-owned storage, never a link to external data.
/// Entries may be symlinks: inventory reports the link itself and deletion unlinks it.
fn trash_entries() -> Result<Option<std::fs::ReadDir>> {
    let root = trash_root();
    match std::fs::symlink_metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
        Ok(meta) => anyhow::ensure!(
            meta.is_dir(),
            "trash root must be a directory without symlinks"
        ),
    }
    Ok(Some(
        std::fs::read_dir(&root).with_context(|| format!("reading {}", root.display()))?,
    ))
}

pub(crate) fn direct_child(root: &Path, key: &str) -> Result<PathBuf> {
    if key == ".trash" || key == DETACHED {
        anyhow::bail!("private-state trash root is not an entry");
    }
    let mut parts = Path::new(key).components();
    let Some(Component::Normal(name)) = parts.next() else {
        anyhow::bail!("invalid private-state entry");
    };
    if parts.next().is_some() || name.is_empty() {
        anyhow::bail!("invalid private-state entry");
    }
    Ok(root.join(name))
}

/// Entries detached from inventory and restore, removed without the session boundary.
/// Dropping it unremoved still removes the tree, on its own thread under a runtime.
#[must_use = "detached state is removed on a background thread when dropped"]
pub(crate) struct Detached {
    dir: Option<PathBuf>,
    entries: usize,
}

impl Detached {
    /// Nothing was detached; no `.deleting` directory is made.
    fn none() -> Self {
        Self {
            dir: None,
            entries: 0,
        }
    }

    pub(crate) fn entries(&self) -> usize {
        self.entries
    }

    /// Delete the detached entries. A failure leaves them for the startup sweep.
    pub(crate) fn remove(mut self) -> Result<usize> {
        if let Some(dir) = self.dir.take() {
            remove_detached_dir(&dir)?;
        }
        Ok(self.entries)
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        let Some(dir) = self.dir.take() else {
            return;
        };
        let remove = move || {
            if let Err(error) = remove_detached_dir(&dir) {
                tracing::error!("{error:#}");
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(_) => spawn_removal(remove),
            Err(_) => remove(),
        }
    }
}

/// Remove on an unjoined OS thread, not the blocking pool that runtime shutdown waits for.
/// Process exit abandons the removal; the next start sweeps what is left.
pub(crate) fn remove_in_background(detached: Vec<Detached>) {
    let detached: Vec<_> = detached
        .into_iter()
        .filter(|detached| detached.dir.is_some())
        .collect();
    if detached.is_empty() {
        return;
    }
    spawn_removal(move || {
        for detached in detached {
            if let Err(error) = detached.remove() {
                tracing::error!("{error:#}");
            }
        }
    });
}

fn spawn_removal(remove: impl FnOnce() + Send + 'static) {
    if let Err(error) = std::thread::Builder::new()
        .name("slopd-state-removal".into())
        .spawn(move || {
            #[cfg(test)]
            drop(REMOVAL_GATE.lock());
            remove()
        })
    {
        // The unstarted closure drops here; what it held stays for the startup sweep.
        tracing::error!("could not start private-state removal: {error}");
    }
}

/// Held by a test to keep background removals waiting, as a large tree would.
#[cfg(test)]
static REMOVAL_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn hold_background_removals() -> std::sync::MutexGuard<'static, ()> {
    REMOVAL_GATE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn detached_entry_count() -> usize {
    std::fs::read_dir(detached_root()).map_or(0, |dirs| {
        dirs.flatten()
            .filter_map(|dir| std::fs::read_dir(dir.path()).ok())
            .map(Iterator::count)
            .sum()
    })
}

/// Remove one detached directory; leftovers stay in `.deleting` for the startup sweep.
fn remove_detached_dir(dir: &Path) -> Result<()> {
    remove_stored_path(dir).with_context(|| {
        format!(
            "deleted private state could not be removed completely and stays in {} until the next daemon start",
            dir.display()
        )
    })
}

fn detach_into() -> Result<PathBuf> {
    let root = detached_root();
    std::fs::create_dir_all(&root).with_context(|| format!("making {}", root.display()))?;
    let dir = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).with_context(|| format!("making {}", dir.display()))?;
    Ok(dir)
}

fn detach(paths: impl IntoIterator<Item = PathBuf>) -> Result<Detached> {
    let dir = detach_into()?;
    let mut detached = Detached {
        dir: Some(dir.clone()),
        entries: 0,
    };
    for path in paths {
        let name = path.file_name().context("stored entry has no name")?;
        // `rename` moves a symlink itself, never its target. On failure the entries
        // already moved are removed as `detached` drops; the rest stay in place.
        std::fs::rename(&path, dir.join(name)).with_context(|| {
            format!(
                "detaching {} after {} other entries, which are being deleted",
                path.display(),
                detached.entries
            )
        })?;
        detached.entries += 1;
    }
    Ok(detached)
}

/// Deletions a previous run detached but did not finish. Startup only.
pub(crate) fn leftover_detachments() -> Result<Vec<Detached>> {
    let root = detached_root();
    let entries = match std::fs::read_dir(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
        Ok(entries) => entries,
    };
    entries
        .map(|entry| {
            let entry = entry.with_context(|| format!("reading {}", root.display()))?;
            Ok(Detached {
                dir: Some(entry.path()),
                entries: 0,
            })
        })
        .collect()
}

/// Detach one orphaned state directory or trash entry. `sessions` are every owning agent,
/// temporary ones included; the caller holds the session boundary, so ownership checked
/// here cannot change before the rename.
pub(crate) fn detach_stored_state(
    kind: &str,
    key: &str,
    sessions: &[SessionCfg],
) -> Result<Detached> {
    if kind != "orphan" && kind != "trash" {
        anyhow::bail!("This operation deletes only orphaned state or trash.");
    }
    let root = if kind == "trash" {
        trash_root()
    } else {
        state_root()
    };
    let path = direct_child(&root, key)?;
    if kind == "orphan"
        && sessions
            .iter()
            .any(|s| state_dir(s).is_ok_and(|state| state == path))
    {
        anyhow::bail!("private state is still owned by an agent");
    }
    std::fs::symlink_metadata(&path).with_context(|| format!("reading {}", path.display()))?;
    detach([path])
}

/// Remove a stored entry: a symlink itself, never its target, or a whole tree. Like
/// `go clean -modcache`, give the owner access to read-only directories and retry once.
fn remove_stored_path(path: &Path) -> Result<()> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if !meta.is_dir() {
        return std::fs::remove_file(path).with_context(|| format!("removing {}", path.display()));
    }
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            grant_owner_access(path);
            std::fs::remove_dir_all(path)
        }
        result => result,
    }
    .with_context(|| format!("removing {}", path.display()))
}

/// Best effort: give the owner rwx on every directory; what stays denied fails the retry.
fn grant_owner_access(dir: &Path) {
    grant_owner_access_at(None, dir);
}

/// Each directory is opened `O_NOFOLLOW` relative to its parent and changed through that
/// descriptor, so a symlink swapped in is refused, never followed.
fn grant_owner_access_at<P: ?Sized + nix::NixPath>(parent: Option<std::os::fd::RawFd>, name: &P) {
    use nix::fcntl::{OFlag, openat};
    use nix::sys::stat::{Mode, fchmod, fstat};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let directory = OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let Ok(handle) = openat(parent, name, OFlag::O_PATH | directory, Mode::empty()) else {
        return;
    };
    // SAFETY: openat returned a fresh descriptor that nothing else owns.
    let handle = unsafe { OwnedFd::from_raw_fd(handle) };
    let Ok(stat) = fstat(handle.as_raw_fd()) else {
        return;
    };
    let mode = stat.st_mode & 0o7777;
    if mode & 0o700 != 0o700 {
        let granted = Mode::from_bits_truncate(mode | 0o700);
        // O_PATH descriptors cannot be fchmod'ed: reopen a readable directory through it, else
        // use its /proc link, which names the same inode.
        let readable = openat(
            Some(handle.as_raw_fd()),
            ".",
            OFlag::O_RDONLY | directory,
            Mode::empty(),
        )
        // SAFETY: as above.
        .map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
        if !readable.is_ok_and(|fd| fchmod(fd.as_raw_fd(), granted).is_ok()) {
            use std::os::unix::fs::PermissionsExt;
            drop(std::fs::set_permissions(
                format!("/proc/self/fd/{}", handle.as_raw_fd()),
                std::fs::Permissions::from_mode(granted.bits()),
            ));
        }
    }
    let Ok(mut entries) = nix::dir::Dir::openat(
        Some(handle.as_raw_fd()),
        ".",
        OFlag::O_RDONLY | directory,
        Mode::empty(),
    ) else {
        return;
    };
    // Directory type comes from the entry itself, which never follows a link;
    // the O_NOFOLLOW open rechecks it.
    let children: Vec<std::ffi::CString> = entries
        .iter()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_bytes();
            name != b"." && name != b".."
        })
        .filter(|entry| matches!(entry.file_type(), Some(nix::dir::Type::Directory) | None))
        .map(|entry| entry.file_name().to_owned())
        .collect();
    for child in children {
        grant_owner_access_at(Some(entries.as_raw_fd()), child.as_c_str());
    }
}

/// Reserve identities in current or retained private state during creation only.
/// Do not follow links or recursively scan state contents. Invalid trash metadata
/// is an error: treating unreadable authority as vacant could reuse its identity.
pub(crate) fn retained_state_identities() -> Result<std::collections::HashSet<String>> {
    let mut ids = std::collections::HashSet::new();
    let root = state_root();
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => Some(entries),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("reading private-state identities"),
    };
    if let Some(entries) = entries {
        for entry in entries {
            let entry = entry.context("reading private-state identity entry")?;
            if let Some(id) = entry.file_name().to_str()
                && crate::storage_id::valid(id)
            {
                ids.insert(id.to_owned());
            }
        }
    }
    if let Some(entries) = trash_entries()? {
        for entry in entries {
            let entry = entry.context("reading retained identity entry")?;
            let session = read_trashed_session(&entry.path()).with_context(|| {
                format!(
                    "reading retained identity metadata in {}",
                    entry.path().display()
                )
            })?;
            crate::config::validate_state_id(&session.state_id)?;
            ids.insert(session.state_id);
        }
    }
    Ok(ids)
}

/// Keep the trash directory for subsequent resets.
pub(crate) fn detach_trash() -> Result<Detached> {
    let root = trash_root();
    let paths = match trash_entries()? {
        Some(entries) => entries
            .map(|entry| {
                entry
                    .map(|entry| entry.path())
                    .with_context(|| format!("reading {}", root.display()))
            })
            .collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    detach(paths)
}

pub(crate) fn restore_stored_state(key: &str, sessions: &[SessionCfg]) -> Result<String> {
    let source = direct_child(&trash_root(), key)?;
    if !source.exists() {
        anyhow::bail!("no such private-state trash entry");
    }
    let archived = read_trashed_session(&source)?;
    crate::config::validate_state_id(&archived.state_id)
        .context("invalid private-state identity in trash metadata")?;
    let session = sessions
        .iter()
        .filter(|s| crate::config::state_id_component(&s.state_id).is_ok())
        .find(|s| s.state_id == archived.state_id)
        .unwrap_or(&archived);
    let destination = state_dir(session)?;
    if destination.exists() {
        anyhow::bail!(
            "Agent {:?} already has fresh state. Reset it before you restore this copy.",
            session.name
        );
    }
    std::fs::rename(&source, &destination).with_context(|| {
        format!(
            "restoring {} to {}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(session.name.clone())
}

fn read_trashed_session(path: &Path) -> Result<SessionCfg> {
    anyhow::ensure!(
        std::fs::symlink_metadata(path)?.is_dir(),
        "trash entry must be a directory without symlinks"
    );
    let metadata = path.join(TRASH_SESSION);
    anyhow::ensure!(
        std::fs::symlink_metadata(&metadata)?.is_file(),
        "trash metadata must be a regular file without symlinks"
    );
    let text = std::fs::read_to_string(&metadata)
        .with_context(|| format!("reading {}", metadata.display()))?;
    crate::storage::sessions::decode_session(&text)
        .with_context(|| format!("parsing {}", metadata.display()))
}

pub(crate) fn trashed_session(key: &str) -> Result<SessionCfg> {
    let path = direct_child(&trash_root(), key)?;
    read_trashed_session(&path)
}

pub(crate) fn rollback_restored_state(key: &str, session: &SessionCfg) -> Result<()> {
    let source = state_dir(session)?;
    let destination = direct_child(&trash_root(), key)?;
    std::fs::rename(&source, &destination).with_context(|| {
        format!(
            "returning {} to {}",
            source.display(),
            destination.display()
        )
    })
}

pub(crate) fn finish_restored_state(session: &SessionCfg) -> Result<()> {
    let metadata = state_dir(session)?.join(TRASH_SESSION);
    if let Err(e) = std::fs::remove_file(&metadata)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "removing restored-state metadata {}: {e:#}",
            metadata.display()
        );
    }
    Ok(())
}

/// Move state to the trash directory. The caller must keep the configuration consistent.
/// The returned path lets the caller restore the state if it cannot save the configuration change.
pub(crate) fn trash_state(s: &SessionCfg, label: &str) -> Result<Option<PathBuf>> {
    let state_id = crate::config::state_id_component(&s.state_id)?;
    let source = state_dir(s)?;
    if !source.exists() {
        return Ok(None);
    }
    let text = toml::to_string(s).context("serializing private-state trash metadata")?;
    let root = trash_root();
    std::fs::create_dir_all(&root).with_context(|| format!("making {}", root.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let safe = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let destination = root.join(format!("{stamp}-{safe}-{state_id}"));
    std::fs::rename(&source, &destination)
        .with_context(|| format!("moving {} to {}", source.display(), destination.display()))?;
    let metadata = destination.join(TRASH_SESSION);
    if let Err(e) = std::fs::write(&metadata, text) {
        if let Err(restore) = std::fs::rename(&destination, &source) {
            tracing::error!(
                "Writing trash metadata failed: {e:#}. Restoring the state also failed: {restore:#}."
            );
        }
        return Err(e).with_context(|| format!("writing {}", metadata.display()));
    }
    Ok(Some(destination))
}

pub(crate) fn restore_trashed_state(s: &SessionCfg, trash: &Path) -> Result<()> {
    let destination = state_dir(s)?;
    if !trash.exists() {
        return Ok(());
    }
    std::fs::rename(trash, &destination)
        .with_context(|| format!("restoring {} to {}", trash.display(), destination.display()))?;
    finish_restored_state(s)?;
    Ok(())
}

/// Temporary errands have no persistent agent that can use restored state.
/// The daemon assigns their IDs. Use the ID to remove one state directory without a name-based fallback.
pub(crate) fn remove_ephemeral_state(s: &SessionCfg) -> Result<()> {
    let path = state_dir(s)?;
    if !path.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(&path).with_context(|| format!("removing {}", path.display()))
}

/// Detach the expired entries of the daemon's trash directory; the caller removes them
/// after releasing the session boundary, as with `detach_trash`. Only renames happen
/// here, so a large expired tree never holds the boundary or a runtime worker.
/// Keep live and orphaned directories regardless of age. A stopped agent can need its state later.
pub(crate) fn detach_expired_trash() -> Result<Detached> {
    const RETAIN: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 60 * 60);
    let root = trash_root();
    let Some(entries) = trash_entries()? else {
        return Ok(Detached::none());
    };
    let now = std::time::SystemTime::now();
    let mut expired = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", root.display()))?;
        // Read symlink metadata without following the link, as elsewhere in this module.
        // The entry is renamed, never its target.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now.duration_since(modified).unwrap_or_default() >= RETAIN {
            expired.push(entry.path());
        }
    }
    if expired.is_empty() {
        return Ok(Detached::none());
    }
    detach(expired)
}
