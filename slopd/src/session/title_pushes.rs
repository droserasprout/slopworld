//! Rate limit for session-list pushes whose only change is a terminal title.
//!
//! Agents animate their OSC title (spinners), and an unlabeled session lists that
//! title, so every spinner step would push the whole session list to every client.
//! `views` owns the list and calls `published` for every push; frame commits ask
//! `admit` for title-only changes; maintenance (`retick`, about once a second) sends
//! the deferred push with `take_due`. Watched panes still get every title in their
//! frames; only the list lags, by at most about two intervals.

use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// Shortest gap between a session-list push and a push for a title change alone.
pub(super) const TITLE_PUSH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct TitlePushes {
    state: Mutex<TitlePushState>,
}

#[derive(Default)]
struct TitlePushState {
    /// When the last session list was published.
    last: Option<Instant>,
    /// A title change waits for the next push.
    deferred: bool,
}

impl TitlePushes {
    /// A session list is being built now; it carries every committed title.
    pub(super) fn published(&self, now: Instant) {
        let mut state = self.lock();
        state.last = Some(now);
        state.deferred = false;
    }

    /// Whether a title-only change may push now. If not, it waits for `take_due`.
    pub(super) fn admit(&self, now: Instant) -> bool {
        let mut state = self.lock();
        let due = state
            .last
            .is_none_or(|last| now.saturating_duration_since(last) >= TITLE_PUSH_INTERVAL);
        if !due {
            state.deferred = true;
        }
        due
    }

    /// Whether a deferred title change is due; the caller pushes the list.
    pub(super) fn take_due(&self, now: Instant) -> bool {
        let state = self.lock();
        state.deferred
            && state
                .last
                .is_none_or(|last| now.saturating_duration_since(last) >= TITLE_PUSH_INTERVAL)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TitlePushState> {
        // The state is two plain fields; a panic cannot leave it inconsistent.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
#[path = "title_pushes_tests.rs"]
mod tests;
