//! Classify terminal activity, schedule idle decay, and persist state transitions.
//! Session projection lives in views.rs; polling deadlines live in maintenance.rs.

use super::notices::SessionNotice;
use super::*;
use crate::clock::unix_ms;
use tokio::time::Instant;

pub(super) const IDLE_MS: u64 = 10_000;
/// SW-227 stopgap: an agent showing its working line (`dialogs::working_line`) can stop
/// repainting mid-turn, so a quiet screen reads as Idle only after this long. Bounded, so a
/// hung CLI still decays. Activity reports from the agent (SW-517, SW-560) replace this.
pub(super) const WORKING_LINE_IDLE_MS: u64 = 600_000;
pub(super) const HOST_METADATA_POLL_MS: u64 = 2_000;

/// Down and uncaptured sessions need no timer. New frames need one bookkeeping pass.
pub(super) fn classification_deadline(live: &Live, now: Instant) -> Option<Instant> {
    if live.state == State::Down || live.screen.is_none() {
        return None;
    }
    if live.seq != live.retick_seq {
        return Some(now);
    }
    matches!(live.state, State::Working)
        .then(|| live.activity_at.map_or(now, |at| at + idle_window(live)))
}

/// How long a quiet screen stays Working: longer while an agent shows its working line.
/// Hosts are shells; only agent sessions draw one.
pub(super) fn idle_window(live: &Live) -> Duration {
    let working_line = !live.role.is_host()
        && live
            .screen
            .as_ref()
            .is_some_and(super::dialogs::working_line);
    Duration::from_millis(if working_line {
        WORKING_LINE_IDLE_MS
    } else {
        IDLE_MS
    })
}

/// Recovery metadata carries the process identity which produced it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ActivityRecord {
    identity: String,
    run_id: u64,
    state: State,
    state_since: u64,
}
impl ActivityRecord {
    pub(super) fn from_live(live: &Live) -> Self {
        Self {
            identity: live.cfg.state_id.clone(),
            run_id: live.run_id,
            state: live.state,
            state_since: live.state_since,
        }
    }
    fn matches(&self, live: &Live) -> bool {
        live.cfg.state_id == self.identity
            && live.run_id == self.run_id
            && live.state == self.state
            && live.state_since == self.state_since
    }
}

struct RetickSnapshot {
    identity: String,
    name: String,
    run_id: u64,
    seq: u64,
    state: State,
    activity_at: Option<Instant>,
    idle: Duration,
}

/// Meaningful terminal activity starts a Working interval of `idle` ([`idle_window`]).
pub(super) fn classify_activity(
    changed: bool,
    activity_at: Option<Instant>,
    idle: Duration,
    now: Instant,
) -> State {
    if changed || activity_at.is_some_and(|at| now.saturating_duration_since(at) < idle) {
        State::Working
    } else {
        State::Idle
    }
}

impl SessionRuntime {
    /// Copy due inputs under the live lock; commit later rechecks their identity.
    async fn retick_snapshots(&self, now: Instant) -> Vec<RetickSnapshot> {
        let live = self.live.read().await;
        live.iter()
            .filter_map(|(n, l)| {
                if !classification_deadline(l, now).is_some_and(|due| due <= now) {
                    return None;
                }
                Some(RetickSnapshot {
                    identity: l.cfg.state_id.clone(),
                    name: n.clone(),
                    run_id: l.run_id,
                    seq: l.seq,
                    state: l.state,
                    activity_at: l.activity_at,
                    idle: idle_window(l),
                })
            })
            .collect()
    }

    /// Return whether the session list changed and any activity record to persist.
    /// The live lock is released before the caller performs persistence or publication.
    async fn commit_retick(
        &self,
        previous: &RetickSnapshot,
        state: State,
    ) -> (bool, Option<ActivityRecord>, Option<SessionNotice>) {
        let mut live = self.live.write().await;
        if let Some(l) = live.get_mut(&previous.name) {
            // A newer frame, run, or state supersedes this activity sample.
            if l.cfg.state_id != previous.identity
                || l.run_id != previous.run_id
                || l.seq != previous.seq
                || l.state != previous.state
            {
                return (false, None, None);
            }
            l.retick_seq = previous.seq;
            let notice = SessionNotice::turn_end(&previous.name, l, state);
            if l.set_state(state) {
                let activity = l
                    .role
                    .is_durable_agent()
                    .then(|| ActivityRecord::from_live(l));
                return (true, activity, notice);
            }
        }
        (false, None, None)
    }

    /// Poll external state, classify due snapshots, then persist and announce committed changes.
    pub async fn retick(self: &Arc<Self>) {
        let _perf = crate::perf::timer("retick");
        let started = crate::perf::enabled().then(std::time::Instant::now);
        self.retry_worker_failures().await;
        self.retry_capture_if_due().await;

        let now = unix_ms();
        let has_hosts = self
            .live
            .read()
            .await
            .values()
            .any(|l| l.role.is_host() && l.state != State::Down);
        let host_poll_due = has_hosts
            && now.saturating_sub(
                self.host_metadata
                    .checked
                    .load(std::sync::atomic::Ordering::Acquire),
            ) >= HOST_METADATA_POLL_MS;
        if host_poll_due {
            self.host_metadata
                .checked
                .store(now, std::sync::atomic::Ordering::Release);
            self.start_host_metadata_poll().await;
        }

        let activity_now = Instant::now();
        let snapshot = self.retick_snapshots(activity_now).await;

        let classified = snapshot.len();
        let mut dirty_list = false;
        let mut notices = Vec::new();
        for previous in snapshot {
            let state = classify_activity(false, previous.activity_at, previous.idle, activity_now);
            let (changed, activity, notice) = self.commit_retick(&previous, state).await;
            dirty_list |= changed;
            if let Some(activity) = activity {
                self.persist_activity(&previous.name, activity).await;
            }
            notices.extend(notice);
        }

        if dirty_list {
            self.announce_sessions().await;
        } else {
            let moved = self.title_pushes.take_due(activity_now);
            self.announce_titles(moved).await;
        }
        for notice in notices {
            self.raise_session_notice(notice).await;
        }
        crate::perf::count("retick-classified", classified as u64);
        if let Some(started) = started {
            tracing::debug!(
                target: "slopd::perf",
                lane = "retick",
                elapsed_us = crate::clock::duration_us(started.elapsed()),
                classified,
                host_poll = host_poll_due,
                "daemon retick"
            );
        }
        drop(_perf);
        crate::perf::maybe_report();
    }
}

impl SessionRuntime {
    // Update the disk fallback cache and tmux metadata independently so one failure
    // does not prevent the other recovery source from being updated.

    pub(super) async fn clear_activity(&self, name: &str) {
        let _activity = self.activity_mutation.lock().await;
        if let Err(error) = self.activity_cache.clear(name) {
            tracing::warn!(
                target: "slopd::activity",
                session = %name,
                %error,
                "could not clear session activity cache"
            );
        }
        if let Err(error) = self.tmux.clear_activity(name).await {
            tracing::debug!(
                target: "slopd::activity",
                session = %name,
                %error,
                "could not clear tmux session activity"
            );
        }
    }

    pub(super) async fn persist_activity(&self, name: &str, record: ActivityRecord) {
        // Reader attachment renders inline during startup and rename. That caller
        // already excludes lifecycle changes and can own this terminal's writer, as
        // capture recovery does under a shared boundary.
        // Root input and redraw resize already hold the terminal read; a second deadlocks.
        let _terminal = if self.session_write_operation_active()
            || self.terminal_write_held(name)
            || self.terminal_read_held(name)
        {
            None
        } else {
            Some(self.terminal_boundary(name).read_owned().await)
        };
        let _activity = self.activity_mutation.lock().await;
        // Recheck after ordering behind prior writes and clears. The terminal
        // boundary prevents name reuse during the tmux write, without a live lock.
        if !self
            .live
            .read()
            .await
            .get(name)
            .is_some_and(|live| record.matches(live))
        {
            return;
        }
        let ActivityRecord {
            state, state_since, ..
        } = record;
        if let Err(error) = self.activity_cache.remember(name, state, state_since) {
            tracing::warn!(
                target: "slopd::activity",
                session = %name,
                %error,
                "could not persist session activity"
            );
        }
        if let Err(error) = self.tmux.set_activity(name, state, state_since).await {
            tracing::warn!(
                target: "slopd::activity",
                session = %name,
                %error,
                "could not persist tmux session activity"
            );
        }
    }
}

#[cfg(test)]
#[path = "session_state_tests.rs"]
mod tests;
