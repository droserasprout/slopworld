//! Reports file changes to one socket. files::watch owns what changed; this task owns
//! when the client hears about it.

use super::{WsTx, send};
use crate::application::{Event, EventMessage};
use crate::credentials::Cap;
use crate::files::watch::FileWatches;
use std::time::Duration;
use tokio::io::{Interest, unix::AsyncFd};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

/// A save or a checkout is many events; wait for the rest of them.
const SETTLE: Duration = Duration::from_millis(250);
/// Constant writes must not cost the client more reads than polling did.
const INTERVAL: Duration = Duration::from_secs(2);

pub(super) struct WatchRequest {
    pub(super) directories: Vec<String>,
    pub(super) files: Vec<String>,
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
                if let Err(error) = report_changes(receiver, &cap, &tx).await {
                    tracing::debug!("file watching ended: {error}");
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

async fn report_changes(
    mut requests: mpsc::UnboundedReceiver<WatchRequest>,
    cap: &Cap,
    tx: &WsTx,
) -> anyhow::Result<()> {
    let mut watches = FileWatches::new()?;
    // SAFETY: the handle shares ownership of the inotify descriptor, so it stays open and
    // unchanged for as long as `events` holds it.
    let events =
        unsafe { AsyncFd::register_with_interest(watches.descriptor(), Interest::READABLE) }?;
    let mut due: Option<Instant> = None;
    let mut quiet_until = Instant::now();
    loop {
        if due.is_none() && watches.has_report() {
            due = Some((Instant::now() + SETTLE).max(quiet_until));
        }
        tokio::select! {
            request = requests.recv() => {
                let Some(WatchRequest { directories, files }) = request else { return Ok(()) };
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
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                due = None;
                // A request may have withdrawn it.
                if !watches.has_report() {
                    continue;
                }
                quiet_until = Instant::now() + INTERVAL;
                let report = watches.take_report();
                send(tx, cap, &EventMessage::new(Event::FilesChanged { report })).await?;
            }
        }
    }
}
