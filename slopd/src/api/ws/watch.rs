//! Reports file changes to one socket. files::watch and git::watch own what changed; this
//! task owns when the client hears about it.

use super::{WsTx, send};
use crate::application::{Event, EventMessage};
use crate::credentials::Cap;
use crate::files::watch::{FileWatches, Report};
use crate::git::watch::{CheckoutChange, watch};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{Interest, unix::AsyncFd};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

/// A save or a checkout is many events; wait for the rest of them.
const SETTLE: Duration = Duration::from_millis(250);
/// Constant writes must not cost the client more reads than polling did.
const INTERVAL: Duration = Duration::from_secs(2);

/// Watched checkouts per client; the rest stay polled. Each takes an inotify instance, of
/// which the kernel may allow a user only 128.
const CHECKOUTS: usize = 16;

pub(super) struct WatchRequest {
    pub(super) directories: Vec<String>,
    pub(super) files: Vec<String>,
    pub(super) checkouts: Vec<String>,
}

/// The connection's watch task, started by its first request and stopped with it.
#[derive(Default)]
pub(super) struct FileWatcher(Option<(mpsc::UnboundedSender<WatchRequest>, JoinHandle<()>)>);

impl FileWatcher {
    pub(super) fn request(&mut self, request: WatchRequest, cap: &Cap, tx: &WsTx) {
        // Paths are the host's: only clients that can browse it.
        if !cap.may_create() {
            return;
        }
        let (requests, _task) = self.0.get_or_insert_with(|| {
            let (requests, receiver) = mpsc::unbounded_channel();
            let (cap, tx) = (cap.clone(), tx.clone());
            let task = tokio::spawn(async move {
                let mut armed = Armed::default();
                if let Err(error) = report_changes(receiver, &cap, &tx, &mut armed).await {
                    tracing::debug!("file watching ended: {error}");
                    // The client trusts armed paths and polls them only slowly; hand them
                    // back so it polls at its normal rate again.
                    if let Some(event) = armed.withdraw() {
                        drop(send(&tx, &cap, &EventMessage::new(event)).await);
                    }
                }
            });
            (requests, task)
        });
        // A task that could not start watches nothing, so the client keeps polling.
        drop(requests.send(request));
    }
}

impl Drop for FileWatcher {
    fn drop(&mut self) {
        if let Some((_requests, task)) = &self.0 {
            task.abort();
        }
    }
}

/// What the client was last told is watched.
#[derive(Default)]
struct Armed {
    files: std::collections::BTreeSet<String>,
    checkouts: std::collections::BTreeSet<String>,
}

impl Armed {
    fn record(&mut self, files: &Report, checkouts: &Report) {
        for (armed, report) in [(&mut self.files, files), (&mut self.checkouts, checkouts)] {
            armed.extend(report.armed.iter().cloned());
            armed.retain(|path| !report.lost.contains(path));
        }
    }

    /// Report every armed path as lost, once.
    fn withdraw(&mut self) -> Option<Event> {
        if self.files.is_empty() && self.checkouts.is_empty() {
            return None;
        }
        Some(Event::FilesChanged {
            files: Report {
                lost: std::mem::take(&mut self.files),
                ..Report::default()
            },
            checkouts: Report {
                lost: std::mem::take(&mut self.checkouts),
                ..Report::default()
            },
        })
    }
}

/// One checkout's watch task and what asks it to look again.
struct Checkout {
    /// Tells this task's changes from those of an earlier one for the same path.
    id: u64,
    retry: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for Checkout {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The watched checkouts of one socket.
struct Checkouts {
    live: HashMap<String, Checkout>,
    started: u64,
    changes: mpsc::UnboundedSender<(String, u64, CheckoutChange)>,
    report: Report,
}

impl Checkouts {
    fn new(changes: mpsc::UnboundedSender<(String, u64, CheckoutChange)>) -> Self {
        Self {
            live: HashMap::new(),
            started: 0,
            changes,
            report: Report::default(),
        }
    }

    fn request(&mut self, paths: Vec<String>) {
        let wanted: HashSet<String> = paths
            .into_iter()
            .filter(|path| Path::new(path).is_absolute())
            .take(CHECKOUTS)
            .collect();
        self.live.retain(|path, _| wanted.contains(path));
        for pending in [
            &mut self.report.armed,
            &mut self.report.changed,
            &mut self.report.lost,
        ] {
            pending.retain(|path| wanted.contains(path));
        }
        for path in wanted {
            if let Some(checkout) = self.live.get(&path) {
                checkout.retry.notify_one();
                continue;
            }
            self.started += 1;
            let id = self.started;
            let retry = Arc::new(Notify::new());
            let (changes, key) = (self.changes.clone(), path.clone());
            let report = move |change| drop(changes.send((key.clone(), id, change)));
            let watching = watch(PathBuf::from(&path), Arc::clone(&retry), report.clone());
            let task = tokio::spawn(async move {
                // A panicking watch stops reporting; say so, or the client trusts it forever.
                if futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(watching))
                    .await
                    .is_err()
                {
                    report(CheckoutChange::Lost);
                }
            });
            self.live.insert(path, Checkout { id, retry, task });
        }
    }

    fn apply(&mut self, path: String, id: u64, change: CheckoutChange) {
        if self.live.get(&path).is_none_or(|live| live.id != id) {
            return;
        }
        match change {
            CheckoutChange::Armed => {
                self.report.lost.remove(&path);
                self.report.armed.insert(path);
            }
            CheckoutChange::Changed => {
                self.report.changed.insert(path);
            }
            CheckoutChange::Lost => {
                self.report.armed.remove(&path);
                self.report.lost.insert(path);
            }
        }
    }
}

async fn report_changes(
    mut requests: mpsc::UnboundedReceiver<WatchRequest>,
    cap: &Cap,
    tx: &WsTx,
    armed: &mut Armed,
) -> anyhow::Result<()> {
    let mut watches = FileWatches::new()?;
    // SAFETY: the handle shares ownership of the inotify descriptor, so it stays open and
    // unchanged for as long as `events` holds it.
    let events =
        unsafe { AsyncFd::register_with_interest(watches.descriptor(), Interest::READABLE) }?;
    let (changes, mut checkout_changes) = mpsc::unbounded_channel();
    let mut checkouts = Checkouts::new(changes);
    let mut due: Option<Instant> = None;
    let mut quiet_until = Instant::now();
    loop {
        if due.is_none() && (watches.has_report() || !checkouts.report.is_empty()) {
            due = Some((Instant::now() + SETTLE).max(quiet_until));
        }
        tokio::select! {
            request = requests.recv() => {
                let Some(WatchRequest { directories, files, checkouts: paths }) = request else {
                    return Ok(());
                };
                checkouts.request(paths);
                watches = tokio::task::spawn_blocking(move || {
                    watches.request(directories, files);
                    watches
                })
                .await?;
            }
            ready = events.readable() => {
                // One batch at a time, so a busy folder cannot hold off a due report.
                if !watches.read()? {
                    ready?.clear_ready();
                }
            }
            Some((path, id, change)) = checkout_changes.recv() => {
                checkouts.apply(path, id, change);
            }
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                due = None;
                // A request may have withdrawn it.
                if !watches.has_report() && checkouts.report.is_empty() {
                    continue;
                }
                quiet_until = Instant::now() + INTERVAL;
                let files = watches.take_report();
                let checkouts = std::mem::take(&mut checkouts.report);
                armed.record(&files, &checkouts);
                let event = Event::FilesChanged { files, checkouts };
                send(tx, cap, &EventMessage::new(event)).await?;
            }
        }
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
