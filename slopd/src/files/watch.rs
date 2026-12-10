//! Change watches for the folders and files one client shows, over its own inotify instance.
//! Paths the kernel cannot report on reliably are left out; the client polls those.
use nix::errno::Errno;
use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify, InotifyEvent, WatchDescriptor};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::path::Path;
use std::sync::Arc;

/// Watched paths per client; the rest stay polled.
const LIMIT: usize = 512;

/// The same mask for every folder: adding a watch to an inode replaces its mask.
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

/// Events that change a folder's listing.
const LISTING: AddWatchFlags = AddWatchFlags::IN_CREATE
    .union(AddWatchFlags::IN_DELETE)
    .union(AddWatchFlags::IN_MOVED_FROM)
    .union(AddWatchFlags::IN_MOVED_TO);

/// The folder is gone from its path, or the kernel dropped the watch.
const GONE: AddWatchFlags = AddWatchFlags::IN_DELETE_SELF
    .union(AddWatchFlags::IN_MOVE_SELF)
    .union(AddWatchFlags::IN_IGNORED)
    .union(AddWatchFlags::IN_UNMOUNT);

/// What happened since the last report, by requested path.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    /// Newly watched. An earlier change went unreported, so the client reads once more.
    pub(crate) armed: BTreeSet<String>,
    pub(crate) changed: BTreeSet<String>,
    /// No longer watched; the client polls it until a later request arms it again.
    pub(crate) lost: BTreeSet<String>,
}

impl Report {
    pub(crate) fn is_empty(&self) -> bool {
        self.armed.is_empty() && self.changed.is_empty() && self.lost.is_empty()
    }
}

/// Pollable handle on the instance, for the reactor.
pub(crate) struct Descriptor(Arc<Inotify>);

impl AsRawFd for Descriptor {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_fd().as_raw_fd()
    }
}

pub(crate) struct FileWatches {
    inotify: Arc<Inotify>,
    /// The client's request.
    directories: HashSet<String>,
    files: HashSet<String>,
    /// Requested paths whose folder is watched.
    armed: HashSet<String>,
    /// Watched folders. Symlinks can give one inode several paths.
    folders: HashMap<String, WatchDescriptor>,
    report: Report,
}

impl FileWatches {
    pub(crate) fn new() -> nix::Result<Self> {
        let inotify = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC)?;
        Ok(Self {
            inotify: Arc::new(inotify),
            directories: HashSet::new(),
            files: HashSet::new(),
            armed: HashSet::new(),
            folders: HashMap::new(),
            report: Report::default(),
        })
    }

    pub(crate) fn descriptor(&self) -> Descriptor {
        Descriptor(Arc::clone(&self.inotify))
    }

    /// Replace the watched paths. Every request resolves its paths again, so repeating one
    /// recovers folders that were missing or replaced. Blocks on the filesystem.
    pub(crate) fn request(&mut self, directories: Vec<String>, files: Vec<String>) {
        let absolute = |path: &String| Path::new(path).is_absolute();
        self.directories = directories
            .into_iter()
            .filter(absolute)
            .take(LIMIT)
            .collect();
        let room = LIMIT - self.directories.len();
        self.files = files.into_iter().filter(absolute).take(room).collect();

        // A symlinked file changes in another folder, unseen from here.
        let file_folders: HashMap<&str, &str> = self
            .files
            .iter()
            .filter(|file| !Path::new(file).is_symlink())
            .filter_map(|file| Some((file.as_str(), parent(file)?)))
            .collect();
        let mut folders = HashMap::new();
        for folder in self
            .directories
            .iter()
            .map(String::as_str)
            .chain(file_folders.values().copied())
        {
            if !folders.contains_key(folder)
                && let Some(wd) = watch_folder(&self.inotify, folder)
            {
                folders.insert(folder.to_owned(), wd);
            }
        }
        let armed: HashSet<String> = self
            .directories
            .iter()
            .filter(|path| folders.contains_key(*path))
            .chain(self.files.iter().filter(|path| {
                file_folders
                    .get(path.as_str())
                    .is_some_and(|f| folders.contains_key(*f))
            }))
            .cloned()
            .collect();
        drop(file_folders);

        let previous = std::mem::replace(&mut self.folders, folders);
        let previously_armed = std::mem::replace(&mut self.armed, armed);
        let kept: HashSet<_> = self.folders.values().copied().collect();
        let dropped: HashSet<_> = previous.values().copied().collect();
        for wd in dropped.difference(&kept) {
            self.unwatch(*wd);
        }

        for path in &self.armed {
            // A different descriptor means another folder took the path.
            let folder = if self.directories.contains(path) {
                Some(path.as_str())
            } else {
                parent(path)
            };
            let same = folder.is_some_and(|f| previous.get(f) == self.folders.get(f));
            if !same || !previously_armed.contains(path) {
                self.report.armed.insert(path.clone());
            }
            self.report.lost.remove(path);
        }
        for path in previously_armed.difference(&self.armed) {
            self.report.lost.insert(path.clone());
        }
        let wanted = |path: &String| self.directories.contains(path) || self.files.contains(path);
        self.report.armed.retain(&wanted);
        self.report.changed.retain(&wanted);
        self.report.lost.retain(wanted);
    }

    /// Take one batch of kernel events; false when none were waiting.
    pub(crate) fn read(&mut self) -> nix::Result<bool> {
        match self.inotify.read_events() {
            Ok(events) => {
                for event in &events {
                    self.apply(event);
                }
                Ok(true)
            }
            Err(Errno::EAGAIN) => Ok(false),
            Err(Errno::EINTR) => Ok(true),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn has_report(&self) -> bool {
        !self.report.is_empty()
    }

    pub(crate) fn take_report(&mut self) -> Report {
        std::mem::take(&mut self.report)
    }

    fn apply(&mut self, event: &InotifyEvent) {
        if event.mask.contains(AddWatchFlags::IN_Q_OVERFLOW) {
            self.report.changed.extend(self.armed.iter().cloned());
            return;
        }
        let folders: Vec<String> = self
            .folders
            .iter()
            .filter(|(_, wd)| **wd == event.wd)
            .map(|(folder, _)| folder.clone())
            .collect();
        if event.mask.intersects(GONE) {
            for folder in &folders {
                self.folders.remove(folder);
                self.lose(folder);
            }
            if !folders.is_empty() {
                // A moved folder still carries its watch.
                self.unwatch(event.wd);
            }
            return;
        }
        let Some(name) = &event.name else { return };
        for folder in folders {
            if let Some(path) = Path::new(&folder).join(name).to_str()
                && self.files.contains(path)
            {
                self.report.changed.insert(path.to_owned());
            }
            if event.mask.intersects(LISTING) && self.directories.contains(&folder) {
                self.report.changed.insert(folder);
            }
        }
    }

    /// Report every armed path that relied on `folder`.
    fn lose(&mut self, folder: &str) {
        let Self {
            armed,
            files,
            report,
            ..
        } = self;
        armed.retain(|path| {
            let relied = path == folder || (files.contains(path) && parent(path) == Some(folder));
            if relied {
                report.lost.insert(path.clone());
            }
            !relied
        });
    }

    fn unwatch(&self, wd: WatchDescriptor) {
        // The kernel already dropped the watch of a deleted folder.
        if let Err(error) = self.inotify.rm_watch(wd) {
            tracing::trace!(%error, "inotify watch already gone");
        }
    }
}

fn parent(path: &str) -> Option<&str> {
    Path::new(path).parent()?.to_str()
}

fn watch_folder(inotify: &Inotify, folder: &str) -> Option<WatchDescriptor> {
    if !reports_changes(folder) {
        return None;
    }
    inotify
        .add_watch(folder, MASK)
        .inspect_err(|error| tracing::debug!(folder, %error, "folder is not watched"))
        .ok()
}

/// Network and FUSE mounts (Docker Desktop shares among them) accept watches but stay
/// silent about changes made on the other side.
pub(crate) fn reports_changes(folder: &str) -> bool {
    const SILENT: [u32; 8] = [
        0x6969,      // NFS
        0x517b,      // SMB
        0xff53_4d42, // CIFS
        0xfe53_4d42, // SMB2
        0x6573_5546, // FUSE, virtiofs
        0x0102_1997, // 9p
        0x5346_414f, // AFS
        0x00c3_6400, // Ceph
    ];
    nix::sys::statfs::statfs(folder).is_ok_and(|fs| {
        let kind = fs.filesystem_type().0;
        !SILENT.iter().any(|silent| i64::from(*silent) == kind)
    })
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
