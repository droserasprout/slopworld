//! Session activity, capture retry, and host metadata deadlines.
//! Activity deadline policy belongs to session_state.rs and is shared with retick selection.

use super::session_state::classification_deadline;
use super::*;

impl SessionRuntime {
    /// Delay until the next poll or activity transition; zero when work is already due.
    pub(crate) async fn maintenance_delay(&self) -> Duration {
        let now = tokio::time::Instant::now();
        let mut delay = Duration::MAX;

        let live = self.live.read().await;
        if live
            .values()
            .any(|l| l.role.is_host() && l.state != State::Down)
        {
            delay = self.host_metadata.timer.due_in(now);
        }
        for l in live.values() {
            for due in [classification_deadline(l, now), l.capture.retry_at]
                .into_iter()
                .flatten()
            {
                delay = delay.min(due.saturating_duration_since(now));
            }
        }
        delay.min(self.worker_failure_delay().unwrap_or(Duration::MAX))
    }

    pub(crate) fn maintenance_wake(&self) -> Arc<tokio::sync::Notify> {
        self.signals.maintenance_wake.clone()
    }
}
