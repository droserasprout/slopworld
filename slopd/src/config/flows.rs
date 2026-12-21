//! Flow settings in configuration (SW-690): each project's per-flow mode, owner and approval
//! (`ProjectCfg.flows`, `ProjectCfg.flow_approval`). Flow files live beside them in
//! `<CONFIG>/flows/<project-id>/` (`flows::library`); who may change either is
//! `application::flows`' policy. These settings stay off the project and config wire views:
//! they change through the flow routes.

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
    /// An agent changed code this flow loads, and the flow is not that agent's: it needs the
    /// user's approval to turn on, whoever owns it. Only the user's approval clears it; a save
    /// of the flow shows the user only its own file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_review: bool,
    /// The owner agent's open request to turn the flow on: a decision in the Inbox. Settled
    /// by the daemon when the user answers; a save withdraws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_request: Option<ApprovalRequestCfg>,
}

impl Default for FlowSettingsCfg {
    fn default() -> Self {
        Self {
            mode: FlowMode::Off,
            owner: FlowOwner::Host,
            approved: false,
            needs_review: false,
            approval_request: None,
        }
    }
}

/// An agent asked the user to approve a flow and turn it to `mode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequestCfg {
    /// The decision's ID.
    pub decision: String,
    /// The review hash the request covers: the saved source and every file it loads.
    pub hash: String,
    /// The mode the agent asked for: `on` or `dry_run`.
    pub mode: FlowMode,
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
        if let Some(request) = &settings.approval_request
            && (request.mode == FlowMode::Off || request.decision.is_empty())
        {
            bail!(
                "Project {:?}: the approval request of flow {name:?} needs a decision and the mode `on` or `dry_run`.",
                project.name
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
