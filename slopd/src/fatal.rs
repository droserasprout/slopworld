//! Panic logging, and faults after which the daemon cannot serve correctly: a background
//! loop that ended, or a store whose lock a panic poisoned mid-update. `main` owns the
//! response: serving stops gracefully and the daemon exits non-zero, so the service manager
//! restarts it; startup reloads stores from disk and adopts the running sessions. Recovering
//! in place would keep serving with a piece of the daemon dead or half-mutated.

use std::sync::OnceLock;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

static STOP: OnceLock<UnboundedSender<&'static str>> = OnceLock::new();

/// Called once by `main` before anything can fault; it then waits on the receiver.
pub(crate) fn install() -> UnboundedReceiver<&'static str> {
    install_panic_hook();
    let (stop, stopped) = unbounded_channel();
    if STOP.set(stop).is_err() {
        tracing::warn!("fatal stop installed twice; the first receiver keeps it");
    }
    stopped
}

/// Ask the daemon to stop and restart. Without `install` (tests, local CLI exits) it only logs.
pub(crate) fn stop(reason: &'static str) {
    tracing::error!("{reason}; stopping the daemon so it restarts");
    if let Some(stop) = STOP.get()
        && stop.send(reason).is_err()
    {
        tracing::debug!("the daemon is already stopping");
    }
}

/// Log panics through tracing with the thread's name, so they reach `slopctl logs` beside the
/// daemon's own lines. A panicking task or thread ends alone; its owner decides what follows.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let backtrace = std::backtrace::Backtrace::capture();
        if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            tracing::error!("thread {name} {info}\n{backtrace}");
        } else {
            tracing::error!("thread {name} {info}");
        }
    }));
}
