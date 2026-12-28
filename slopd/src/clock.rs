//! Wall-clock timestamps shared by persisted state and client snapshots, and the monotonic
//! timer of the daemon's own polls.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, clamped to zero before it. Not a monotonic timer.
pub(crate) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(duration_ms)
        .unwrap_or(0)
}

/// Saturate timer observations at the wire representation instead of wrapping.
pub(crate) fn duration_ms(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn duration_us(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// How long the host has been suspended since it booted; the longest time when unknown.
pub(crate) fn suspended() -> std::time::Duration {
    use nix::time::{ClockId, clock_gettime};
    let read = |clock| clock_gettime(clock).map(std::time::Duration::from);
    match (
        read(ClockId::CLOCK_MONOTONIC),
        read(ClockId::CLOCK_BOOTTIME),
    ) {
        (Ok(awake), Ok(all)) => all.saturating_sub(awake),
        _ => std::time::Duration::MAX,
    }
}

/// A limit on work that a healthy machine finishes well inside it. Tests that do not wait
/// for it to pass get ten times as long, so a busy CI runner cannot turn it into a failure.
pub(crate) const fn budget(limit: std::time::Duration) -> std::time::Duration {
    if cfg!(test) {
        limit.saturating_mul(10)
    } else {
        limit
    }
}

/// One periodic poll. Monotonic: a step of the wall clock neither stalls nor hurries it.
pub(crate) struct PollTimer {
    period: std::time::Duration,
    /// The last claimed poll; None before the first, which is due at once.
    last: std::sync::Mutex<Option<tokio::time::Instant>>,
}

impl PollTimer {
    pub(crate) const fn new(period: std::time::Duration) -> Self {
        Self {
            period,
            last: std::sync::Mutex::new(None),
        }
    }

    /// Claim the poll when it is due. Of overlapping callers only one gets it.
    pub(crate) fn claim(&self, now: tokio::time::Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|error| error.into_inner());
        if last.is_some_and(|last| now.saturating_duration_since(last) < self.period) {
            return false;
        }
        *last = Some(now);
        true
    }

    /// Time until the next poll; zero when it is due.
    pub(crate) fn due_in(&self, now: tokio::time::Instant) -> std::time::Duration {
        let last = *self.last.lock().unwrap_or_else(|error| error.into_inner());
        last.map_or(std::time::Duration::ZERO, |last| {
            (last + self.period).saturating_duration_since(now)
        })
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod tests;
