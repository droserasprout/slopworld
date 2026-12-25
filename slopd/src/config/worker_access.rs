//! What a caller may do to one agent, resolved from its current permissions.

/// Resolved action flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerAccess {
    pub followup: bool,
    pub cancel: bool,
    pub terminal: bool,
    pub lifecycle: bool,
}

impl Default for WorkerAccess {
    fn default() -> Self {
        Self {
            followup: true,
            cancel: true,
            terminal: false,
            lifecycle: false,
        }
    }
}

#[cfg(test)]
impl WorkerAccess {
    pub const fn all() -> Self {
        Self {
            followup: true,
            cancel: true,
            terminal: true,
            lifecycle: true,
        }
    }
    pub const fn none() -> Self {
        Self {
            followup: false,
            cancel: false,
            terminal: false,
            lifecycle: false,
        }
    }
}
