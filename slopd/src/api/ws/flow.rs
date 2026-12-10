//! Per-socket send window: how much the client has not yet acknowledged.
//! Every write records its size in wire order; the client's `AckReq` counts the messages
//! it has handled. Once a client acknowledges, the frame pump (`outbound.rs`) waits while
//! too much is unacknowledged, so frames coalesce in its outbox instead of queueing in
//! kernel and proxy buffers ahead of a keystroke's echo. A client that never
//! acknowledges (older clients) is never paced.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// Unacknowledged bytes at which live frames wait. On a slow link this bounds how long
/// an echo can queue behind other output: 64 KiB is about a quarter second at 2 Mbit/s.
/// A single message may exceed it; the window only decides whether the next one starts.
pub(super) const WINDOW_BYTES: usize = 64 * 1024;

/// A pacing client that acknowledges nothing for this long is treated as gone.
pub(super) const ACK_DEADLINE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct SendWindow {
    state: Mutex<WindowState>,
    acked: Notify,
}

#[derive(Default)]
struct WindowState {
    /// The client acknowledges; until then nothing waits.
    paced: bool,
    /// Sizes of written, unacknowledged messages, oldest first.
    unacked: VecDeque<usize>,
    in_flight: usize,
    /// Messages acknowledged so far, which is the count before `unacked`'s first.
    acked: u64,
}

/// The client stopped acknowledging; the socket should close so it reconnects.
#[derive(Debug)]
pub(super) struct Stalled;

impl SendWindow {
    fn state(&self) -> MutexGuard<'_, WindowState> {
        // Plain counter updates cannot panic midway.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Record one message about to be written. Call under the sink lock, before the
    /// write, so an acknowledgement can never count a message the window has not seen.
    pub(super) fn sent(&self, bytes: usize) {
        let mut state = self.state();
        state.unacked.push_back(bytes);
        state.in_flight = state.in_flight.saturating_add(bytes);
    }

    /// The client has handled `messages` messages since the socket opened.
    pub(super) fn ack(&self, messages: u64) {
        let mut state = self.state();
        state.paced = true;
        let written = state.acked + state.unacked.len() as u64;
        if messages > written {
            // A count past what was written is a client bug. Settle what was written and
            // keep counting from the true total, rather than stall or drop the connection.
            tracing::debug!(messages, written, "acknowledgement beyond written messages");
        }
        // Counts only grow on one socket; an older one changes nothing.
        while state.acked < messages.min(written) {
            let Some(bytes) = state.unacked.pop_front() else {
                break;
            };
            state.in_flight -= bytes;
            state.acked += 1;
        }
        drop(state);
        self.acked.notify_waiters();
    }

    fn open(&self) -> bool {
        let state = self.state();
        !state.paced || state.in_flight < WINDOW_BYTES
    }

    /// Wait until the next message may start.
    pub(super) async fn wait_open(&self) -> Result<(), Stalled> {
        self.wait_open_until(Instant::now() + ACK_DEADLINE).await
    }

    async fn wait_open_until(&self, deadline: Instant) -> Result<(), Stalled> {
        loop {
            // Register before checking, so an acknowledgement in between still wakes us.
            let acked = self.acked.notified();
            tokio::pin!(acked);
            acked.as_mut().enable();
            if self.open() {
                return Ok(());
            }
            if tokio::time::timeout_at(deadline, acked).await.is_err() {
                return Err(Stalled);
            }
        }
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
