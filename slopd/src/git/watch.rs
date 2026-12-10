//! Follows one checkout: every folder Git would look into, plus the metadata its status reads.
//! Git itself decides what is ignored. Callers read the status again after each change.

use super::{inspection_command, run};
use crate::files::watch::reports_changes;
use anyhow::{Context, Result, bail};
use nix::errno::Errno;
use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify, InotifyEvent, WatchDescriptor};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{Interest, unix::AsyncFd};
use tokio::sync::Notify;
use tokio::time::Instant;

/// Folders per checkout; a larger one stays polled.
const LIMIT: usize = 10_000;
/// Events of one save or build step are read together.
const BATCH: Duration = Duration::from_millis(100);
/// Walking the checkout again costs about a status read.
const REARM: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 2000 });
const CHECK_IGNORE_TIMEOUT: Duration = Duration::from_secs(3);
/// Past this many changed paths, one that matters is all but certain.
const CHECKED_PATHS: usize = 1_000;

const MASK: AddWatchFlags = AddWatchFlags::IN_CREATE
    .union(AddWatchFlags::IN_DELETE)
    .union(AddWatchFlags::IN_MOVED_FROM)
    .union(AddWatchFlags::IN_MOVED_TO)
    .union(AddWatchFlags::IN_MODIFY)
    .union(AddWatchFlags::IN_CLOSE_WRITE)
    .union(AddWatchFlags::IN_ATTRIB)
    .union(AddWatchFlags::IN_DELETE_SELF)
    .union(AddWatchFlags::IN_MOVE_SELF)
    .union(AddWatchFlags::IN_ONLYDIR);
const APPEARED: AddWatchFlags = AddWatchFlags::IN_CREATE.union(AddWatchFlags::IN_MOVED_TO);
const VANISHED: AddWatchFlags = AddWatchFlags::IN_DELETE.union(AddWatchFlags::IN_MOVED_FROM);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckoutChange {
    /// Watched from now on. Earlier changes went unreported, so read once more.
    Armed,
    Changed,
    Lost,
}

/// Watch until dropped. `retry` asks to look again at a checkout that could not be
/// watched or whose root was replaced.
pub(crate) async fn watch(root: PathBuf, retry: Arc<Notify>, report: impl Fn(CheckoutChange)) {
    let mut armed = false;
    loop {
        match Watch::arm(&root).await {
            Ok(mut watch) => {
                let started = Instant::now();
                armed = true;
                report(CheckoutChange::Armed);
                if let Err(error) = watch.follow(&retry, &report).await {
                    tracing::debug!(root = %root.display(), %error, "checkout watch restarts");
                }
                report(CheckoutChange::Changed);
                tokio::time::sleep_until(started + REARM).await;
            }
            Err(error) => {
                tracing::debug!(root = %root.display(), %error, "checkout is not watched");
                if std::mem::take(&mut armed) {
                    report(CheckoutChange::Lost);
                }
                retry.notified().await;
            }
        }
    }
}

/// What a watched folder's entries mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Tree,
    /// The repository's own folder, or the one its linked worktrees share.
    Metadata,
    Refs,
}

struct Descriptor(Arc<Inotify>);

impl AsRawFd for Descriptor {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_fd().as_raw_fd()
    }
}

struct Watch {
    inotify: Arc<Inotify>,
    /// The requested folder, which may be below the root, and which folder it was.
    requested: PathBuf,
    identity: (u64, u64),
    root: PathBuf,
    folders: HashMap<WatchDescriptor, (PathBuf, Role)>,
    /// Ignored folders with tracked files in them.
    tracked_ignored: HashSet<PathBuf>,
}

/// What one batch of events amounts to.
#[derive(Default)]
struct Batch {
    /// Folders to walk.
    appeared: Vec<PathBuf>,
    /// Working-tree paths that count unless ignored; folders end in a slash.
    touched: HashSet<PathBuf>,
    metadata: bool,
    /// The set of watched folders can no longer be trusted.
    restart: bool,
    /// The kernel may hold more.
    more: bool,
}

impl Watch {
    async fn arm(requested: &Path) -> Result<Self> {
        let identity = identity(requested).context("the checkout is missing")?;
        let paths = run(
            requested,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-dir",
                "--git-common-dir",
            ],
        )
        .await?;
        let paths: Vec<PathBuf> = paths.lines().map(PathBuf::from).collect();
        let [root, git_dir, common] = paths.as_slice() else {
            bail!("unexpected repository paths");
        };
        for path in [root, git_dir, common] {
            if !path.to_str().is_some_and(reports_changes) {
                bail!("the filesystem does not report changes");
            }
        }
        let tracked = run(
            root,
            &[
                "ls-files",
                "--cached",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
        )
        .await?;
        let tracked_ignored = tracked
            .split_terminator('\0')
            .flat_map(|file| Path::new(file).ancestors().skip(1))
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(|folder| root.join(folder))
            .collect();

        let inotify = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC)?;
        let mut watch = Self {
            inotify: Arc::new(inotify),
            requested: requested.to_owned(),
            identity,
            root: root.clone(),
            folders: HashMap::new(),
            tracked_ignored,
        };
        for folder in [git_dir, common, &common.join("info")] {
            watch.add(folder, Role::Metadata)?;
        }
        watch.grow_refs(&common.join("refs/heads"))?;
        watch.grow_refs(&common.join("reftable"))?;
        watch.grow(vec![root.clone()]).await?;
        Ok(watch)
    }

    /// Report changes until the checkout has to be walked again.
    async fn follow(&mut self, retry: &Notify, report: &impl Fn(CheckoutChange)) -> Result<()> {
        // SAFETY: the handle shares ownership of the inotify descriptor, so it stays open and
        // unchanged for as long as `events` holds it.
        let events = unsafe {
            AsyncFd::register_with_interest(
                Descriptor(Arc::clone(&self.inotify)),
                Interest::READABLE,
            )
        }?;
        loop {
            tokio::select! {
                () = retry.notified() => {
                    if identity(&self.requested) != Some(self.identity) {
                        return Ok(());
                    }
                    continue;
                }
                // Cleared before the reads below, so a later event wakes this again.
                ready = events.readable() => ready?.clear_ready(),
            }
            loop {
                tokio::time::sleep(BATCH).await;
                let batch = self.read()?;
                if batch.restart {
                    return Ok(());
                }
                // Walk new folders before the report: their watches miss earlier contents.
                let mut asked = batch.touched.clone();
                if asked.len() > CHECKED_PATHS {
                    // Only the folders to walk need an answer then.
                    asked = batch.appeared.iter().map(|path| path.join("")).collect();
                }
                let ignored = self.ignored(&asked).await;
                let appeared: Vec<PathBuf> = batch
                    .appeared
                    .into_iter()
                    .filter(|path| !ignored.contains(&path.join("")))
                    .collect();
                self.grow(appeared).await?;
                if batch.metadata || batch.touched.iter().any(|path| !ignored.contains(path)) {
                    report(CheckoutChange::Changed);
                }
                if !batch.more {
                    break;
                }
            }
        }
    }

    fn read(&mut self) -> Result<Batch> {
        let mut batch = Batch::default();
        for _ in 0..256 {
            match self.inotify.read_events() {
                Ok(events) => {
                    for event in &events {
                        self.apply(event, &mut batch)?;
                    }
                }
                Err(Errno::EAGAIN) => return Ok(batch),
                Err(Errno::EINTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        batch.more = true;
        Ok(batch)
    }

    fn apply(&mut self, event: &InotifyEvent, batch: &mut Batch) -> Result<()> {
        if event.mask.contains(AddWatchFlags::IN_Q_OVERFLOW) {
            batch.restart = true;
            return Ok(());
        }
        let Some((folder, role)) = self.folders.get(&event.wd).cloned() else {
            // Already dropped with a folder that moved away.
            return Ok(());
        };
        let Some(name) = event.name.as_deref() else {
            let gone = AddWatchFlags::IN_DELETE_SELF
                | AddWatchFlags::IN_MOVE_SELF
                | AddWatchFlags::IN_UNMOUNT;
            // Folders below are handled by what their parent reports.
            if event.mask.intersects(gone) && (folder == self.root || role == Role::Metadata) {
                batch.restart = true;
            }
            if event.mask.contains(AddWatchFlags::IN_IGNORED) {
                self.folders.remove(&event.wd);
            }
            return Ok(());
        };
        let path = folder.join(name);
        let is_folder = event.mask.contains(AddWatchFlags::IN_ISDIR);
        match role {
            Role::Metadata => {
                batch.restart |= name == "exclude" && folder.ends_with("info");
                batch.metadata |= ["HEAD", "index", "packed-refs"].iter().any(|n| name == *n);
            }
            Role::Refs => {
                if is_folder && event.mask.intersects(APPEARED) {
                    self.grow_refs(&path)?;
                }
                batch.metadata |= path.extension() != Some(OsStr::new("lock"));
            }
            Role::Tree => self.apply_tree(event.mask, path, is_folder, batch),
        }
        Ok(())
    }

    fn apply_tree(
        &mut self,
        mask: AddWatchFlags,
        path: PathBuf,
        is_folder: bool,
        batch: &mut Batch,
    ) {
        match path.file_name().map(OsStr::as_bytes) {
            // A repository appeared inside this one or left it, or this one went away.
            Some(b".git") => {
                batch.restart |= mask.intersects(APPEARED | VANISHED)
                    || (!is_folder && path.parent() == Some(&self.root));
                return;
            }
            Some(b".gitignore") => batch.restart = true,
            _ => {}
        }
        if !is_folder {
            batch.touched.insert(path);
            return;
        }
        if mask.intersects(VANISHED) {
            // Watches follow a moved folder, so take them off its old paths.
            self.prune(&path);
            batch.appeared.retain(|folder| !folder.starts_with(&path));
        } else if mask.intersects(APPEARED) {
            batch.appeared.push(path.clone());
        } else {
            return;
        }
        // The slash lets folder-only ignore rules match, even once the folder is gone.
        batch.touched.insert(path.join(""));
    }

    /// Watch these folders and all that Git would look into below them.
    async fn grow(&mut self, mut level: Vec<PathBuf>) -> Result<()> {
        while !level.is_empty() {
            let inotify = Arc::clone(&self.inotify);
            let root = self.root.clone();
            let (watched, below) =
                tokio::task::spawn_blocking(move || watch_level(&inotify, &root, level)).await??;
            self.folders.extend(
                watched
                    .into_iter()
                    .map(|(wd, folder)| (wd, (folder, Role::Tree))),
            );
            if self.folders.len() > LIMIT {
                bail!("the checkout has more than {LIMIT} folders");
            }
            // With the slash, as for events.
            let candidates: HashSet<PathBuf> = below.iter().map(|path| path.join("")).collect();
            let ignored = self.ignored(&candidates).await;
            level = below
                .into_iter()
                .filter(|path| {
                    !ignored.contains(&path.join("")) || self.tracked_ignored.contains(path)
                })
                .collect();
        }
        Ok(())
    }

    fn grow_refs(&mut self, folder: &Path) -> Result<()> {
        self.add(folder, Role::Refs)?;
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                self.grow_refs(&entry.path())?;
            }
        }
        Ok(())
    }

    fn add(&mut self, folder: &Path, role: Role) -> Result<()> {
        if let Some(wd) = add_watch(&self.inotify, folder)? {
            self.folders.insert(wd, (folder.to_owned(), role));
        }
        Ok(())
    }

    fn prune(&mut self, folder: &Path) {
        let inotify = &self.inotify;
        self.folders.retain(|wd, (path, _)| {
            let below = path.starts_with(folder);
            if below && let Err(error) = inotify.rm_watch(*wd) {
                tracing::trace!(%error, "inotify watch already gone");
            }
            !below
        });
    }

    /// The paths Git ignores, or none when it cannot tell.
    async fn ignored(&self, paths: &HashSet<PathBuf>) -> HashSet<PathBuf> {
        let none = HashSet::new();
        if paths.is_empty() {
            return none;
        }
        let mut input = Vec::new();
        for path in paths {
            if let Ok(relative) = path.strip_prefix(&self.root) {
                // `strip_prefix` drops the slash that marks a folder.
                input.extend_from_slice(relative.as_os_str().as_bytes());
                if path.as_os_str().as_bytes().ends_with(b"/") && !input.ends_with(b"/") {
                    input.push(b'/');
                }
                input.push(0);
            }
        }
        let mut command = inspection_command(&self.root);
        command
            .args(["check-ignore", "--stdin", "-z"])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdout(std::process::Stdio::piped());
        let output = crate::process::run_bounded_with_stdin(
            &mut command,
            &input,
            CHECK_IGNORE_TIMEOUT,
            crate::process::CaptureLimits {
                // The reply echoes a subset of the request.
                stdout: input.len(),
                stderr: 16 * 1024,
            },
        )
        .await;
        // Exit status 1 means that nothing matched.
        let Ok(output) = output else { return none };
        if !output.status.success() || output.stdout_truncated {
            return none;
        }
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| self.root.join(OsStr::from_bytes(path)))
            .collect()
    }
}

/// Watch each folder, then list it, so nothing created meanwhile is missed.
#[expect(clippy::type_complexity, reason = "watched folders, then those below")]
fn watch_level(
    inotify: &Inotify,
    root: &Path,
    level: Vec<PathBuf>,
) -> Result<(Vec<(WatchDescriptor, PathBuf)>, Vec<PathBuf>)> {
    let mut watched = Vec::new();
    let mut below = Vec::new();
    for folder in level {
        let Some(wd) = add_watch(inotify, &folder)? else {
            continue;
        };
        // Status shows a repository inside this one as one row and never looks inside, but
        // its folder is watched for the `.git` entry going away.
        let nested = folder != root && folder.join(".git").symlink_metadata().is_ok();
        if !nested && let Ok(entries) = std::fs::read_dir(&folder) {
            below.extend(
                entries
                    .flatten()
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                    .filter(|entry| entry.file_name() != ".git")
                    .map(|entry| entry.path()),
            );
        }
        watched.push((wd, folder));
    }
    Ok((watched, below))
}

/// `None` for a folder that is gone or closed to this user, which Git cannot read either.
fn add_watch(inotify: &Inotify, folder: &Path) -> Result<Option<WatchDescriptor>> {
    match inotify.add_watch(folder, MASK) {
        Ok(wd) => Ok(Some(wd)),
        Err(Errno::ENOENT | Errno::ENOTDIR | Errno::EACCES) => Ok(None),
        Err(error) => Err(error).context("the kernel's watch limit is reached"),
    }
}

fn identity(folder: &Path) -> Option<(u64, u64)> {
    let metadata = std::fs::metadata(folder).ok()?;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
