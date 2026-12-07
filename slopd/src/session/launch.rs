//! Launch requests and execution choices, separate from saved definitions.
use serde::Deserialize;

/// Launch overrides supplied by the caller.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RunWhere {
    #[serde(default)]
    pub worktree: String,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub temp: bool,
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;

/// Execution authority is chosen once, before allocating a terminal or workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExecutionSource {
    Host(HostLifetime),
    Template(String),
    CloneAgent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostLifetime {
    Disposable,
    Persistent,
}

impl ExecutionSource {
    pub(crate) fn persistent_host(&self) -> bool {
        matches!(self, Self::Host(HostLifetime::Persistent))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LaunchDestination {
    Temporary,
    Project(String),
}

/// Transient content has no catalog identity, file-action mode or storage ownership.
#[derive(Debug, Clone, Default)]
pub(crate) struct LaunchContent {
    pub name: String,
    pub kind: crate::config::LibraryItemKind,
    pub command: Option<String>,
    pub text: String,
}

impl LaunchContent {
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        if matches!(
            self.kind,
            crate::config::LibraryItemKind::FileAction | crate::config::LibraryItemKind::Timer
        ) {
            anyhow::bail!(
                "library item {} is not runnable as an agent errand",
                self.name
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct LaunchOptions {
    pub worktree: String,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
}

impl From<RunWhere> for LaunchOptions {
    fn from(value: RunWhere) -> Self {
        Self {
            worktree: value.worktree,
            cols: value.cols,
            rows: value.rows,
        }
    }
}

/// Common input to guarded session creation. Saved entries and explicit runs adapt here.
#[derive(Debug, Clone)]
pub(crate) struct LaunchRequest {
    pub content: LaunchContent,
    pub execution: ExecutionSource,
    pub destination: LaunchDestination,
    pub options: LaunchOptions,
}
