//! Rate limit for listed-title pushes whose only change is a terminal title (spinners).
//! Such a change goes out as a small `SessionTitles` delta naming only the moved rows,
//! never as a whole session list (`views.rs` `announce_titles`). Frames still carry
//! every title; only the list lags.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// Shortest gap between two title deltas. Spinners move many times a second; one delta
/// a second batches every session's moves, however many agents animate.
pub(super) const TITLE_PUSH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct TitlePushes {
    state: Mutex<TitlePushState>,
    /// Held from reading rows through emitting, by both the list and the delta publisher:
    /// the outbox lets a later list supersede an earlier delta, so each must reach the bus
    /// in the order its titles were read, or an older title would replace a newer one.
    publication: tokio::sync::Mutex<()>,
    /// Tests: park a delta publisher after it read its titles, before it emits.
    #[cfg(test)]
    delta_pause: Mutex<
        Option<(
            std::sync::Arc<tokio::sync::Notify>,
            std::sync::Arc<tokio::sync::Notify>,
        )>,
    >,
}

#[derive(Default)]
struct TitlePushState {
    /// When the last title delta went out.
    last: Option<Instant>,
    /// Sessions whose listed title moved since the last list or delta.
    moved: BTreeSet<String>,
}

impl TitlePushState {
    fn due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|last| now.saturating_duration_since(last) >= TITLE_PUSH_INTERVAL)
    }

    fn take(&mut self, now: Instant) -> Vec<String> {
        self.last = Some(now);
        std::mem::take(&mut self.moved).into_iter().collect()
    }
}

impl TitlePushes {
    /// A session list is being built now; it carries every committed title.
    pub(super) fn published(&self) {
        self.lock().moved.clear();
    }

    /// Record a listed-title move. Returns the sessions to send a delta for now; empty
    /// while the interval runs, and the move waits for `take_due`.
    pub(super) fn moved(&self, name: &str, now: Instant) -> Vec<String> {
        let mut state = self.lock();
        state.moved.insert(name.to_owned());
        if state.due(now) {
            state.take(now)
        } else {
            Vec::new()
        }
    }

    /// The deferred moves whose interval has passed, for the maintenance tick.
    pub(super) fn take_due(&self, now: Instant) -> Vec<String> {
        let mut state = self.lock();
        if !state.moved.is_empty() && state.due(now) {
            state.take(now)
        } else {
            Vec::new()
        }
    }

    /// Serializes one publication's read of the rows with its emit (see `publication`).
    pub(super) async fn publishing(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.publication.lock().await
    }

    /// Tests: the next delta publisher signals `reached` once it has read its titles, then
    /// waits for `release` before emitting.
    #[cfg(test)]
    pub(super) fn pause_next_delta(
        &self,
        reached: std::sync::Arc<tokio::sync::Notify>,
        release: std::sync::Arc<tokio::sync::Notify>,
    ) {
        *self
            .delta_pause
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((reached, release));
    }

    #[cfg(test)]
    pub(super) async fn delta_paused(&self) {
        let pause = self
            .delta_pause
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some((reached, release)) = pause {
            reached.notify_one();
            release.notified().await;
        }
    }

    /// Tests: as if every move so far went out in a delta at `at`.
    #[cfg(test)]
    pub(super) fn sent_at(&self, at: Instant) {
        let mut state = self.lock();
        state.take(at);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TitlePushState> {
        // Plain fields: a panic cannot leave them inconsistent.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
#[path = "title_pushes_tests.rs"]
mod tests;
