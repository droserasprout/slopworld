//! Flow settings in configuration (SW-690): each project's per-flow mode, owner and approval
//! (`ProjectCfg.flows`, `ProjectCfg.flow_approval`), and the user's own grant for host-owned
//! flows (`[daemon.flows]`). Flow files live beside them in `<CONFIG>/flows/<project-id>/`
//! (`flows::library`); who may change either is `application::flows`' policy. These settings
//! stay off the project and config wire views: they change through the flow routes.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::flows::store::FlowMode;

/// One flow's settings. A flow file without an entry is Off and owned by the user (a file
/// written outside the daemon is the user's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowSettingsCfg {
    #[serde(default = "off")]
    pub mode: FlowMode,
    #[serde(default)]
    pub owner: FlowOwner,
    /// The user approved the saved version. An agent's save resets it; a save by the user or an
    /// edit of the file outside the daemon keeps it.
    #[serde(default)]
    pub approved: bool,
}

impl Default for FlowSettingsCfg {
    fn default() -> Self {
        Self {
            mode: FlowMode::Off,
            owner: FlowOwner::Host,
            approved: false,
        }
    }
}

fn off() -> FlowMode {
    FlowMode::Off
}

/// Whose permissions a flow's runs act with: the user's, or those of the agent that wrote it
/// (by stable identity; `name` is its name when it saved, for display).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FlowOwner {
    #[default]
    Host,
    Agent {
        id: String,
        name: String,
    },
}

impl FlowOwner {
    /// The agent's stable identity, or None for the user.
    pub fn agent_id(&self) -> Option<&str> {
        match self {
            FlowOwner::Host => None,
            FlowOwner::Agent { id, .. } => Some(id),
        }
    }
}

/// The daemon's flow settings (`[daemon.flows]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowsCfg {
    /// Programs `host.run` may execute for flows the user owns (exact program names), further
    /// narrowed by each flow's `limits(host_commands=...)`. Empty by default.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub host_commands: BTreeSet<String>,
}

impl FlowsCfg {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// `[a-z0-9][a-z0-9_-]*`: the file stem of `<name>.star`. Excludes `NAME_test`, which names
/// the tests of `NAME`.
pub(crate) fn valid_flow_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !name.ends_with("_test")
}

/// The settings of one project's flows: names and owners well formed.
pub(crate) fn check_flow_settings(project: &super::ProjectCfg) -> Result<()> {
    for (name, settings) in &project.flows {
        if !valid_flow_name(name) {
            bail!(
                "Project {:?} has settings for flow {name:?}; flow names are lowercase letters, digits, `_` and `-`, and do not end in `_test`.",
                project.name
            );
        }
        if let FlowOwner::Agent { id, .. } = &settings.owner {
            super::validate_state_id(id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
