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
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{Interest, unix::AsyncFd};
use tokio::sync::Notify;
use tokio::time::Instant;

/// Folders per checkout; a larger one stays polled.
pub(super) const LIMIT: usize = if cfg!(test) { 100 } else { 10_000 };
/// A checkout too large to watch is walked again only this long after its last walk, or
/// once its root is replaced; clients ask again every minute. Doubles up to `MAX_BACKOFF`.
const BACKOFF: Duration = Duration::from_secs(10 * 60);
const MAX_BACKOFF: Duration = Duration::from_secs(80 * 60);
/// Events of one save or build step are read together.
const BATCH: Duration = Duration::from_millis(100);
/// Walking the checkout again costs about a status read.
const REARM: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 2000 });
/// Asking Git what it ignores starts a process, which constant writes must not repeat.
const CHECK: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 2000 });
const CHECK_IGNORE_TIMEOUT: Duration = Duration::from_secs(3);
/// Past this many changed paths, one that matters is all but certain.
const CHECKED_PATHS: usize = 1_000;

/// Every event that can change what `git status` reports, in-place edits and mode changes
/// included. Its own constant: the Files view's mask may change for listing reasons.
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

/// Why a checkout is not walked again yet. Kept by `git/checkout_watches.rs` per path, so
/// it outlives a watch stopped by its last subscriber and started again by the next.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Backoff {
    /// The root as it was before the failed walk; a replaced root is walked at once.
    identity: Option<(u64, u64)>,
    until: Instant,
    /// The wait after the next failed walk.
    next: Duration,
}

/// A checkout's backoff, shared by the watches that follow it in turn.
pub(crate) type Backoffs = Arc<Mutex<Option<Backoff>>>;

/// Watch until dropped. `retry` asks to look again at a checkout that could not be
/// watched or whose root was replaced. A checkout too large to watch is not walked again
/// until `backoff` passes, even by a watch started later with the same `backoff`.
pub(crate) async fn watch(
    root: PathBuf,
    retry: Arc<Notify>,
    backoff: Backoffs,
    report: impl Fn(CheckoutChange),
) {
    let mut armed = false;
    loop {
        let pending = *lock(&backoff);
        if let Some(pending) = pending {
            wait_out(&root, &retry, pending).await;
        }
        // Taken before the walk, so a root replaced during it still counts as replaced.
        let walked = identity(&root).await;
        match Watch::arm(&root).await {
            Ok(mut watch) => {
                let started = Instant::now();
                armed = true;
                *lock(&backoff) = None;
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
                if error.downcast_ref::<TooLarge>().is_some() {
                    let mut backoff = lock(&backoff);
                    let wait = backoff.map_or(BACKOFF, |previous| previous.next);
                    *backoff = Some(Backoff {
                        identity: walked,
                        until: Instant::now() + wait,
                        next: (wait * 2).min(MAX_BACKOFF),
                    });
                } else {
                    idle::while_waiting(retry.notified()).await;
                }
            }
        }
    }
}

/// Arming failed after walking much of the checkout, and soon would again.
#[derive(Debug)]
enum TooLarge {
    Folders,
    KernelLimit,
}

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Folders => write!(f, "the checkout has more than {LIMIT} folders"),
            Self::KernelLimit => write!(f, "the kernel's watch limit is reached"),
        }
    }
}

impl std::error::Error for TooLarge {}

/// Return once `backoff` has passed or the root was replaced: at once if so already,
/// otherwise at the first retry that finds it so.
async fn wait_out(root: &Path, retry: &Notify, backoff: Backoff) {
    loop {
        if Instant::now() >= backoff.until || identity(root).await != backoff.identity {
            return;
        }
        idle::while_waiting(retry.notified()).await;
    }
}

/// Holders only copy a `Backoff` in or out, so a panic cannot leave it half-written.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a watched folder's entries mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Tree,
    /// A repository inside this one: status shows it as one row.
    Nested,
    /// The repository's own folder, with the index this checkout reads.
    Metadata,
    /// The folder a linked worktree shares with the others, and `info`. Its index is the
    /// main worktree's, which this checkout's status never reads.
    Common,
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
    /// Ignored folders, left unwatched. Tracking a file in one ends that.
    skipped: HashSet<PathBuf>,
}

/// What events since the last check amount to.
#[derive(Default)]
struct Batch {
    /// Folders to walk.
    appeared: Vec<PathBuf>,
    /// Working-tree paths that count unless ignored; folders end in a slash.
    touched: HashSet<PathBuf>,
    metadata: bool,
    /// Git may track files it did not before.
    index: bool,
    /// The set of watched folders can no longer be trusted.
    restart: bool,
}

impl Watch {
    async fn arm(requested: &Path) -> Result<Self> {
        let identity = identity(requested)
            .await
            .context("the checkout is missing")?;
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
        let requested = requested.to_owned();
        let mut watch =
            tokio::task::spawn_blocking(move || Self::start(requested, identity, &paths)).await??;
        let root = watch.root.clone();
        watch.grow(vec![root]).await?;
        Ok(watch)
    }

    /// Watch the metadata. Blocks on the filesystem.
    fn start(requested: PathBuf, identity: (u64, u64), paths: &[PathBuf]) -> Result<Self> {
        let [root, git_dir, common] = paths else {
            bail!("unexpected repository paths");
        };
        for path in [root, git_dir, common] {
            if !path.to_str().is_some_and(reports_changes) {
                bail!("the filesystem does not report changes");
            }
        }

        let inotify = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC)?;
        let mut watch = Self {
            inotify: Arc::new(inotify),
            requested,
            identity,
            root: root.clone(),
            folders: HashMap::new(),
            skipped: HashSet::new(),
        };
        watch.add(git_dir, Role::Metadata)?;
        // In the main worktree they are one folder, with this checkout's index.
        if common != git_dir {
            watch.add(common, Role::Common)?;
        }
        watch.add(&common.join("info"), Role::Common)?;
        watch.grow_refs(&common.join("refs/heads"))?;
        watch.grow_refs(&common.join("reftable"))?;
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
        let mut batch = Batch::default();
        let mut next_check = Instant::now();
        loop {
            // Tests only: events queued before the question was asked are work, not quiet.
            if idle::asked() {
                let drained = self.read(&mut batch)?;
                if drained && !batch.restart && !batch.metadata && !self.needs_check(&batch) {
                    idle::answer();
                }
            }
            let due = batch.restart
                || batch.metadata
                || (self.needs_check(&batch) && Instant::now() >= next_check);
            if !due {
                tokio::select! {
                    () = retry.notified() => {
                        if identity(&self.requested).await != Some(self.identity) {
                            return Ok(());
                        }
                    }
                    ready = events.readable() => {
                        let mut ready = ready?;
                        tokio::time::sleep(BATCH).await;
                        // Cleared only once drained; an event since the wakeup keeps it ready.
                        if self.read(&mut batch)? {
                            ready.clear_ready();
                        }
                    }
                    () = tokio::time::sleep_until(next_check), if self.needs_check(&batch) => {}
                    () = idle::question() => {}
                }
            }
            if batch.restart {
                return Ok(());
            }
            let mut changed = std::mem::take(&mut batch.metadata);
            if self.needs_check(&batch) && Instant::now() >= next_check {
                changed |= self.check(&mut batch).await?;
                next_check = Instant::now() + CHECK;
            }
            if changed {
                report(CheckoutChange::Changed);
            }
        }
    }

    fn needs_check(&self, batch: &Batch) -> bool {
        !batch.touched.is_empty() || (batch.index && !self.skipped.is_empty())
    }

    /// Ask Git which of the batch's paths it ignores, watch the new folders among the rest,
    /// and tell whether the status may differ.
    async fn check(&mut self, batch: &mut Batch) -> Result<bool> {
        let Batch {
            appeared,
            touched,
            index,
            ..
        } = std::mem::take(batch);
        let mut asked = if touched.len() > CHECKED_PATHS {
            // Only the folders to walk need an answer then.
            appeared.iter().map(|path| path.join("")).collect()
        } else {
            touched.clone()
        };
        if index {
            asked.extend(self.skipped.iter().map(|path| path.join("")));
        }
        let answer = self.ignored(&asked).await;
        let mut found = Vec::new();
        // Without an answer, skipped folders stay skipped.
        if let Some(ignored) = &answer
            && index
        {
            self.skipped.retain(|path| {
                let keep = ignored.contains(&path.join(""));
                if !keep {
                    found.push(path.clone());
                }
                keep
            });
        }
        let ignored = answer.unwrap_or_default();
        let changed = !found.is_empty() || touched.iter().any(|path| !ignored.contains(path));
        found.extend(self.keep_visible(appeared, &ignored));
        // Walk new folders before the report: their watches miss earlier contents.
        self.grow(found).await?;
        Ok(changed)
    }

    /// Add waiting events to the batch; true once none are left.
    fn read(&mut self, batch: &mut Batch) -> Result<bool> {
        for _ in 0..256 {
            match self.inotify.read_events() {
                Ok(events) => {
                    for event in &events {
                        self.apply(event, batch)?;
                    }
                }
                Err(Errno::EAGAIN) => return Ok(true),
                Err(Errno::EINTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(false)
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
            if event.mask.intersects(gone)
                && (folder == self.root || matches!(role, Role::Metadata | Role::Common))
            {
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
            Role::Metadata | Role::Common => {
                batch.restart |= name == "exclude" && folder.ends_with("info");
                let index = role == Role::Metadata && name == "index";
                batch.index |= index;
                // The shared HEAD and packed refs hold the main worktree's branch, which the
                // parent comparison may follow.
                batch.metadata |= index || name == "HEAD" || name == "packed-refs";
            }
            Role::Refs => {
                if is_folder && event.mask.intersects(APPEARED) {
                    self.grow_refs(&path)?;
                }
                batch.metadata |= path.extension() != Some(OsStr::new("lock"));
            }
            // Asking about a path inside a submodule fails the whole question.
            Role::Nested if name != ".git" => batch.metadata = true,
            Role::Tree | Role::Nested => self.apply_tree(event.mask, path, is_folder, batch),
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
            // Before watching: one wide level could take far more than the limit.
            if self.folders.len() + level.len() > LIMIT {
                return Err(TooLarge::Folders.into());
            }
            let inotify = Arc::clone(&self.inotify);
            let root = self.root.clone();
            let (watched, below) =
                tokio::task::spawn_blocking(move || watch_level(&inotify, &root, level)).await??;
            self.folders.extend(
                watched
                    .into_iter()
                    .map(|(wd, folder, role)| (wd, (folder, role))),
            );
            // With the slash, as for events.
            let candidates: HashSet<PathBuf> = below.iter().map(|path| path.join("")).collect();
            let ignored = self.ignored(&candidates).await.unwrap_or_default();
            level = self.keep_visible(below, &ignored);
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

    /// Remember the ignored folders and return the others.
    fn keep_visible(&mut self, folders: Vec<PathBuf>, ignored: &HashSet<PathBuf>) -> Vec<PathBuf> {
        let (skipped, visible): (Vec<_>, Vec<_>) = folders
            .into_iter()
            .partition(|path| ignored.contains(&path.join("")));
        self.skipped.extend(skipped);
        visible
    }

    fn prune(&mut self, folder: &Path) {
        self.skipped.retain(|path| !path.starts_with(folder));
        let inotify = &self.inotify;
        self.folders.retain(|wd, (path, _)| {
            let below = path.starts_with(folder);
            if below && let Err(error) = inotify.rm_watch(*wd) {
                tracing::trace!(%error, "inotify watch already gone");
            }
            !below
        });
    }

    /// The paths Git ignores, or `None` when it cannot tell. A folder with tracked files in it
    /// does not count.
    async fn ignored(&self, paths: &HashSet<PathBuf>) -> Option<HashSet<PathBuf>> {
        if paths.is_empty() {
            return Some(HashSet::new());
        }
        let mut input = Vec::new();
        for path in paths {
            if let Ok(relative) = path.strip_prefix(&self.root) {
                // A leading colon would be pathspec magic.
                input.extend_from_slice(b"./");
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
        .await
        .ok()?;
        // Exit status 1 means that nothing matched.
        if !matches!(output.status.code(), Some(0 | 1)) || output.stdout_truncated {
            return None;
        }
        let ignored = output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| self.root.join(OsStr::from_bytes(path)))
            .collect();
        Some(ignored)
    }
}

/// Watch each folder, then list it, so nothing created meanwhile is missed.
#[expect(clippy::type_complexity, reason = "watched folders, then those below")]
fn watch_level(
    inotify: &Inotify,
    root: &Path,
    level: Vec<PathBuf>,
) -> Result<(Vec<(WatchDescriptor, PathBuf, Role)>, Vec<PathBuf>)> {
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
        let role = if nested { Role::Nested } else { Role::Tree };
        watched.push((wd, folder, role));
    }
    Ok((watched, below))
}

/// `None` for a folder that is gone or closed to this user, which Git cannot read either.
fn add_watch(inotify: &Inotify, folder: &Path) -> Result<Option<WatchDescriptor>> {
    match inotify.add_watch(folder, MASK) {
        Ok(wd) => Ok(Some(wd)),
        Err(Errno::ENOENT | Errno::ENOTDIR | Errno::EACCES) => Ok(None),
        Err(Errno::ENOSPC) => Err(TooLarge::KernelLimit.into()),
        Err(error) => Err(error).context("the folder cannot be watched"),
    }
}

/// Off the runtime's own threads: a dead network mount never answers.
async fn identity(folder: &Path) -> Option<(u64, u64)> {
    let metadata = tokio::fs::metadata(folder).await.ok()?;
    Some((metadata.dev(), metadata.ino()))
}

/// Lets a test wait until the watch has handled everything that happened before it asked,
/// instead of taking a stretch of silence as proof. Only a watch run inside `PROBE` is
/// ever asked; the daemon's own watches get the inert version below.
#[cfg(test)]
mod idle {
    use std::sync::Arc;
    use tokio::sync::{Notify, oneshot};

    tokio::task_local! {
        pub(super) static PROBE: Arc<Probe>;
    }

    /// One question at a time: is everything that happened before it handled?
    #[derive(Default)]
    pub(super) struct Probe {
        asked: Notify,
        reply: std::sync::Mutex<Option<oneshot::Sender<()>>>,
    }

    impl Probe {
        /// Resolves once the watch is idle with every event queued before this call handled.
        pub(super) fn ask(&self) -> oneshot::Receiver<()> {
            let (sender, receiver) = oneshot::channel();
            *super::lock(&self.reply) = Some(sender);
            self.asked.notify_one();
            receiver
        }
    }

    /// A question waits for an answer.
    pub(super) fn asked() -> bool {
        PROBE
            .try_with(|probe| super::lock(&probe.reply).is_some())
            .unwrap_or(false)
    }

    pub(super) fn answer() {
        let reply = PROBE
            .try_with(|probe| super::lock(&probe.reply).take())
            .ok()
            .flatten();
        if let Some(reply) = reply
            && reply.send(()).is_err()
        {
            tracing::trace!("the test stopped waiting for the watch");
        }
    }

    /// Wakes the watch when a question arrives. A stale wakeup only costs a loop turn.
    pub(super) async fn question() {
        match PROBE.try_with(Arc::clone) {
            Ok(probe) => probe.asked.notified().await,
            Err(_) => std::future::pending().await,
        }
    }

    /// Wait for `until` with nothing watched, so nothing can be left to handle: answer
    /// every question meanwhile. `until` goes first, so a retry requested before a
    /// question is taken before the answer. A question already pending is answered at
    /// once: `follow` may have taken its wakeup in the same turn that ended the watch.
    pub(super) async fn while_waiting<T>(until: impl Future<Output = T>) -> T {
        tokio::pin!(until);
        loop {
            tokio::select! {
                biased;
                output = &mut until => return output,
                () = async {
                    if !asked() {
                        question().await;
                    }
                } => answer(),
            }
        }
    }
}

#[cfg(not(test))]
mod idle {
    pub(super) fn asked() -> bool {
        false
    }

    pub(super) fn answer() {}

    pub(super) async fn question() {
        std::future::pending().await
    }

    pub(super) async fn while_waiting<T>(until: impl Future<Output = T>) -> T {
        until.await
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
