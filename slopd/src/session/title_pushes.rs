//! Rate limit for session-list pushes whose only change is a terminal title (spinners).
//! Frames still carry every title; only the list lags.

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
    last: Option<Instant>,
    deferred: bool,
}

impl TitlePushes {
    /// A session list is being built now; it carries every committed title.
    pub(super) fn published(&self, now: Instant) {
        let mut state = self.lock();
        state.last = Some(now);
        state.deferred = false;
    }

    /// Whether a title-only change may push now; otherwise it waits for `take_due`.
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

    pub(super) fn take_due(&self, now: Instant) -> bool {
        let state = self.lock();
        state.deferred
            && state
                .last
                .is_none_or(|last| now.saturating_duration_since(last) >= TITLE_PUSH_INTERVAL)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TitlePushState> {
        // Two plain fields: a panic cannot leave them inconsistent.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
#[path = "title_pushes_tests.rs"]
mod tests;
