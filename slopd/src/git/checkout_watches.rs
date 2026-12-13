//! One watch per checkout for the whole daemon. `git/watch.rs` follows a checkout; this
//! module starts it for the first subscriber, fans its reports out to every subscriber, and
//! stops it with the last one. `api/ws/watch.rs` owns which checkouts a socket subscribes to.

use super::watch::{CheckoutChange, watch};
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
    /// Locks: `live`, then the checkout's fan-out state. Reports take only the latter.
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
                let shared = Arc::new(start(path.to_owned()));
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

    #[cfg(test)]
    pub(crate) fn watched(&self) -> usize {
        lock(&self.live)
            .values()
            .filter(|shared| shared.strong_count() > 0)
            .count()
    }
}

fn start(path: PathBuf) -> Shared {
    let fanout = Arc::new(Fanout::default());
    let retry = Arc::new(Notify::new());
    let reports = Arc::clone(&fanout);
    let watching = watch(path, Arc::clone(&retry), move |change| {
        reports.report(change)
    });
    let lost = Arc::clone(&fanout);
    let task = tokio::spawn(async move {
        // A panicking watch stops reporting; say so, or clients trust it forever.
        if futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(watching))
            .await
            .is_err()
        {
            lost.report(CheckoutChange::Lost);
            lock(&lost.state).ended = true;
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
