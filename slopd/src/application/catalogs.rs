//! Reload scheduling for independent configuration, preset, and jukebox catalogs.

use crate::clock::PollTimer;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

/// Each catalog has its own timer because their reload deadlines differ.
pub(crate) struct CatalogState {
    presets_mtime: Mutex<Stamps>,
    jukebox_mtime: Mutex<Stamps>,
    config_poll: PollTimer,
    presets_poll: PollTimer,
    jukebox_poll: PollTimer,
}

impl CatalogState {
    pub(crate) fn new(
        presets_mtime: Option<SystemTime>,
        jukebox_mtime: Option<SystemTime>,
    ) -> Self {
        Self {
            presets_mtime: Mutex::new(Stamps::loaded(presets_mtime)),
            jukebox_mtime: Mutex::new(Stamps::loaded(jukebox_mtime)),
            config_poll: PollTimer::new(CFG_CHECK),
            presets_poll: PollTimer::new(PRESETS_CHECK),
            jukebox_poll: PollTimer::new(JUKEBOX_CHECK),
        }
    }
}

/// The loaded stamp, and the stamp whose reload last failed.
/// The poller does not retry a failed stamp, so a broken file warns once per change.
#[derive(Default)]
struct Stamps {
    seen: Option<SystemTime>,
    failed: Option<Option<SystemTime>>,
}

impl Stamps {
    fn loaded(seen: Option<SystemTime>) -> Self {
        Self { seen, failed: None }
    }

    /// Reload when the disk stamp is new. With `retry_failed`, a stamp whose
    /// reload failed is tried again, so a caller can report the error itself.
    fn reload_if_new<E>(
        &mut self,
        disk: Option<SystemTime>,
        retry_failed: bool,
        reload: impl FnOnce() -> Result<(), E>,
    ) -> Result<bool, E> {
        if self.seen == disk || (!retry_failed && self.failed == Some(disk)) {
            return Ok(false);
        }
        match reload() {
            Ok(()) => {
                *self = Self::loaded(disk);
                Ok(true)
            }
            Err(error) => {
                self.failed = Some(disk);
                Err(error)
            }
        }
    }
}

// Check external configuration edits on the maintenance clock.
const CFG_CHECK: Duration = Duration::from_secs(2);
// Check preset files independently of configuration changes.
const PRESETS_CHECK: Duration = Duration::from_secs(2);
// Check station catalog edits without restarting playback.
const JUKEBOX_CHECK: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(crate) enum Catalog {
    Config,
    Presets,
    Jukebox,
}
impl CatalogState {
    pub(crate) fn load() -> Self {
        let presets = crate::presets::Table::stamp();
        let presets_loaded = crate::presets::reload();
        let jukebox = crate::paths::dir_stamp(&crate::jukebox::Catalog::dir());
        let jukebox_loaded = crate::jukebox::reload()
            .inspect_err(|error| {
                tracing::warn!("jukebox definitions are not reloadable: {error:#}")
            })
            .is_ok();
        let state = Self::new(
            presets_loaded.then_some(presets).flatten(),
            jukebox_loaded.then_some(jukebox).flatten(),
        );
        if !presets_loaded {
            lock(&state.presets_mtime).failed = Some(presets);
        }
        if !jukebox_loaded {
            lock(&state.jukebox_mtime).failed = Some(jukebox);
        }
        state
    }
    /// Claim a catalog's poll when it is due, once among overlapping callers.
    pub(crate) fn claim(&self, catalog: Catalog, now: Instant) -> bool {
        match catalog {
            Catalog::Config => &self.config_poll,
            Catalog::Presets => &self.presets_poll,
            Catalog::Jukebox => &self.jukebox_poll,
        }
        .claim(now)
    }
    /// Time until the first catalog poll is due.
    pub(crate) fn due_in(&self, now: Instant) -> Duration {
        self.config_poll
            .due_in(now)
            .min(self.presets_poll.due_in(now))
            .min(self.jukebox_poll.due_in(now))
    }
    /// Blocking: scans disk under the stamp mutex.
    pub(crate) fn reload_presets_if_changed(&self) -> bool {
        lock(&self.presets_mtime)
            .reload_if_new(crate::presets::Table::stamp(), false, || {
                crate::presets::reload().then_some(()).ok_or(())
            })
            .unwrap_or(false)
    }
    /// Blocking: scans disk under the stamp mutex.
    /// The poller skips a stamp that already failed; a mutation retries it to report the error.
    pub(crate) fn reload_jukebox_if_changed(&self, retry_failed: bool) -> anyhow::Result<bool> {
        lock(&self.jukebox_mtime).reload_if_new(
            crate::paths::dir_stamp(&crate::jukebox::Catalog::dir()),
            retry_failed,
            crate::jukebox::reload,
        )
    }
}

fn lock(stamps: &Mutex<Stamps>) -> std::sync::MutexGuard<'_, Stamps> {
    stamps.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(test)]
#[path = "catalogs_tests.rs"]
mod tests;
