//! How far each parked event wait has read the outboxes, so a tick's scan (`check` with no
//! event, every maintenance tick) reads only what was appended since the last one.
//!
//! The positions live in the executor's memory, keyed by the waiting call (run, journal
//! index): the contract's `Checked` cannot hand updated positions back to the waits row.
//! After a restart a wait starts again from the positions its `WaitSpec` stored, which is
//! the one catch-up scan; from then on every scan is incremental. An entry goes when its
//! wait is satisfied, when its run is cancelled, or when no tick touched it for
//! [`STALE_MS`] (a wait the engine ended on its own, by deadline).
use std::collections::HashMap;
use std::sync::Mutex;

/// Entries untouched this long are dropped on the next record.
const STALE_MS: u64 = 24 * 3_600_000;

/// Outbox positions read so far: every event at or before them was looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Positions {
    pub(super) board: i64,
    pub(super) workspace: i64,
}

#[derive(Default)]
pub(super) struct ScanPositions {
    scanned: Mutex<HashMap<(String, u32), (Positions, u64)>>,
}

impl ScanPositions {
    fn scanned(&self) -> std::sync::MutexGuard<'_, HashMap<(String, u32), (Positions, u64)>> {
        self.scanned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Where the wait of `run`'s call `index` reads from: past what it scanned, never
    /// before where it started.
    pub(super) fn start(&self, run: &str, index: u32, from: Positions) -> Positions {
        match self.scanned().get(&(run.to_owned(), index)) {
            Some((seen, _)) => Positions {
                board: seen.board.max(from.board),
                workspace: seen.workspace.max(from.workspace),
            },
            None => from,
        }
    }

    pub(super) fn record(&self, run: &str, index: u32, seen: Positions, now_ms: u64) {
        let mut scanned = self.scanned();
        scanned.retain(|_, (_, touched)| now_ms.saturating_sub(*touched) < STALE_MS);
        scanned.insert((run.to_owned(), index), (seen, now_ms));
    }

    /// The wait was satisfied.
    pub(super) fn forget(&self, run: &str, index: u32) {
        self.scanned().remove(&(run.to_owned(), index));
    }

    /// The run was cancelled.
    pub(super) fn forget_run(&self, run: &str) {
        self.scanned().retain(|(owner, _), _| owner != run);
    }

    #[cfg(test)]
    pub(super) fn get(&self, run: &str, index: u32) -> Option<Positions> {
        self.scanned()
            .get(&(run.to_owned(), index))
            .map(|(seen, _)| *seen)
    }
}
