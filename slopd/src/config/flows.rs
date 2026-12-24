//! Flow settings in configuration (SW-690): each project's per-flow mode and approval
//! (`ProjectCfg.flows`). Flow files live beside them in
//! `<CONFIG>/flows/<project-id>/` (`flows::library`); who may change either is
//! `application::flows`' policy. These settings stay off the project and config wire views:
//! they change through the flow routes.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::flows::store::FlowMode;

/// One flow's settings. A flow file without an entry is Off and needs no approval (a file
/// written outside the daemon is the user's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowSettingsCfg {
    #[serde(default = "off")]
    pub mode: FlowMode,
    #[serde(default)]
    pub approval: FlowApproval,
    /// An agent's open request to turn the flow on: a decision in the Inbox. Settled
    /// by the daemon when the user answers; a save withdraws it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_request: Option<ApprovalRequestCfg>,
}

impl Default for FlowSettingsCfg {
    fn default() -> Self {
        Self {
            mode: FlowMode::Off,
            approval: FlowApproval::NotRequired,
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

/// Whether the user has seen the code a flow runs: its file and every file it loads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowApproval {
    /// Only the user wrote it.
    #[default]
    NotRequired,
    /// An agent changed it since the user last approved it, or it loads a file awaiting
    /// approval: it does not turn on. Only an approval clears this, its own or one of a flow
    /// that loads it; a save by the user shows them only the flow's own file.
    Pending,
    /// The user approved the saved version.
    Approved,
}

impl FlowApproval {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotRequired => "not_required",
            Self::Pending => "pending",
            Self::Approved => "approved",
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

/// The settings of one project's flows: names and requests well formed.
pub(crate) fn check_flow_settings(project: &super::ProjectCfg) -> Result<()> {
    for (name, settings) in &project.flows {
        if !valid_flow_name(name) {
            bail!(
                "Project {:?} has settings for flow {name:?}; flow names are lowercase letters, digits, `_` and `-`, and do not end in `_test`.",
                project.name
            );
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
