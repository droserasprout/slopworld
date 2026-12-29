//! Session startup, shutdown, recovery, and configuration reconciliation.

mod adoption;
mod reconcile;
pub(super) mod start;
pub(super) mod stop;
pub(super) mod temp_dirs;

pub(super) mod resume;
