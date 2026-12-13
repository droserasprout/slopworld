//! One watch per checkout for the whole daemon. `git/watch.rs` follows a checkout; this
//! module starts it for the first subscriber, fans its reports out to every subscriber, and
//! stops it with the last one. It also keeps each checkout's backoff from a failed walk,
//! so a watch started again does not walk a too-large checkout at once. `api/ws/watch.rs`
//! owns which checkouts a socket subscribes to.

use super::watch::{Backoffs, CheckoutChange, watch};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

type Subscriber = Box<dyn Fn(CheckoutChange) + Send + Sync>;

/// The daemon's checkout watches.
pub(crate) fn shared() -> &'static CheckoutWatches {
    static WATCHES: LazyLock<CheckoutWatches> = LazyLock::new(CheckoutWatches::default);
    &WATCHES
}

/// Live watches by requested path. Clients send the paths they list, so one checkout is
/// one key; a symlinked spelling of it gets a watch of its own.
#[derive(Default)]
pub(crate) struct CheckoutWatches {
    live: Mutex<HashMap<PathBuf, Weak<Shared>>>,
    /// Outlives the watches: clients drop every checkout when a page is hidden and on each
    /// reconnect, and subscribe again moments later.
    backoffs: Mutex<HashMap<PathBuf, Backoffs>>,
}

/// Who hears a checkout's reports, and whether it is watched now.
#[derive(Default)]
struct Fanout {
    state: Mutex<FanoutState>,
}

#[derive(Default)]
struct FanoutState {
    subscribers: HashMap<u64, Subscriber>,
    next: u64,
    armed: bool,
    /// The watch panicked and reports nothing more; the next subscriber starts another.
    ended: bool,
}

impl Fanout {
    fn report(&self, change: CheckoutChange) {
        let mut state = lock(&self.state);
        match change {
            CheckoutChange::Armed => state.armed = true,
            CheckoutChange::Lost => state.armed = false,
            CheckoutChange::Changed => {}
        }
        for subscriber in state.subscribers.values() {
            subscriber(change);
        }
    }

    /// The watch panicked: report `Lost` and mark it ended under one lock, so a subscriber
    /// joining meanwhile either hears `Lost` or starts another watch.
    fn end(&self) {
        let mut state = lock(&self.state);
        state.armed = false;
        state.ended = true;
        for subscriber in state.subscribers.values() {
            subscriber(CheckoutChange::Lost);
        }
    }
}

/// One checkout's watch task, alive while any subscription holds it.
struct Shared {
    fanout: Arc<Fanout>,
    retry: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A subscriber's hold on a checkout watch; dropping it unsubscribes.
pub(crate) struct Subscription {
    shared: Arc<Shared>,
    id: u64,
}

impl Subscription {
    /// Ask the watch to look again at a checkout it could not watch or whose root was
    /// replaced. Several subscribers asking at once cost one look.
    pub(crate) fn retry(&self) {
        self.shared.retry.notify_one();
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        lock(&self.shared.fanout.state).subscribers.remove(&self.id);
    }
}

impl CheckoutWatches {
    /// Hear `path`'s reports from now on. A watch that is already armed reports `Armed` to
    /// the new subscriber at once, so it reads the status once more.
    ///
    /// Locks: `live`, then `backoffs` or the checkout's fan-out state. Reports take only
    /// the latter.
    pub(crate) fn subscribe(
        &self,
        path: &Path,
        subscriber: impl Fn(CheckoutChange) + Send + Sync + 'static,
    ) -> Subscription {
        let mut live = lock(&self.live);
        live.retain(|_, shared| shared.strong_count() > 0);
        let running = live
            .get(path)
            .and_then(Weak::upgrade)
            .filter(|shared| !lock(&shared.fanout.state).ended);
        let shared = match running {
            Some(shared) => shared,
            None => {
                let backoff = self.backoff(path);
                let shared = Arc::new(start(path.to_owned(), backoff));
                live.insert(path.to_owned(), Arc::downgrade(&shared));
                shared
            }
        };
        let mut state = lock(&shared.fanout.state);
        state.next += 1;
        let id = state.next;
        if state.armed {
            subscriber(CheckoutChange::Armed);
        }
        state.subscribers.insert(id, Box::new(subscriber));
        drop(state);
        Subscription { shared, id }
    }

    /// `path`'s backoff, kept while a watch holds it or a backoff is pending.
    fn backoff(&self, path: &Path) -> Backoffs {
        let mut backoffs = lock(&self.backoffs);
        backoffs.retain(|_, backoff| Arc::strong_count(backoff) > 1 || lock(backoff).is_some());
        Arc::clone(backoffs.entry(path.to_owned()).or_default())
    }

    #[cfg(test)]
    fn backing_off(&self, path: &Path) -> bool {
        lock(&self.backoffs)
            .get(path)
            .is_some_and(|backoff| lock(backoff).is_some())
    }

    #[cfg(test)]
    pub(crate) fn watched(&self) -> usize {
        lock(&self.live)
            .values()
            .filter(|shared| shared.strong_count() > 0)
            .count()
    }
}

fn start(path: PathBuf, backoff: Backoffs) -> Shared {
    let fanout = Arc::new(Fanout::default());
    let retry = Arc::new(Notify::new());
    let reports = Arc::clone(&fanout);
    let watching = watch(path, Arc::clone(&retry), backoff, move |change| {
        reports.report(change)
    });
    let lost = Arc::clone(&fanout);
    let task = tokio::spawn(async move {
        // A panicking watch stops reporting; say so, or clients trust it forever.
        if futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(watching))
            .await
            .is_err()
        {
            lost.end();
        }
    });
    Shared {
        fanout,
        retry,
        task,
    }
}

/// Subscribers only send on a channel, so a panic cannot leave the state half-changed.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
#[path = "checkout_watches_tests.rs"]
mod tests;
