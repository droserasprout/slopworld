//! Who may read and change flows, and what a save or a settings change does to a flow's mode,
//! owner and approval (SW-690 M2, "Run identity and permissions"). Pure policy over the caller
//! and the settings in project config: the flow store (`application::flows`) resolves callers
//! and commits; the HTTP handlers map [`Refusal`]s to statuses.
//!
//! - The user (root, `host`) reads and changes every flow, and alone approves.
//! - An agent's `AgentPermissions.flows`: `deny` nothing; `own` reads every flow of its project
//!   and changes, starts and cancels only flows it owns; `project` changes every flow of its
//!   project. Agents never reach another project's flows.
//! - An agent's save makes it the flow's owner and resets approval, of the saved file and of
//!   every flow that loads it; a flow then running with code it has not been approved for (or
//!   another owner's code) turns Off. The user's save keeps the owner and the approval, unless
//!   the owner agent is gone: then the flow becomes the user's.
//! - Agent-owned flows need the user's approval to turn on when the project asks for it
//!   (`flow_approval`); approval names the saved version it covers.

use std::collections::BTreeSet;

use crate::config::{
    AgentPermissions, BoardAccess, FlowAccess, FlowOwner, FlowSettingsCfg, PermissionScope,
    WorkerPolicy,
};
use crate::flows::api::decl::LimitsSpec;
use crate::flows::store::FlowMode;

/// Who is asking, resolved from the request's credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Caller {
    /// The user: root, as `host`.
    Host,
    Agent(AgentCaller),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentCaller {
    /// Stable identity (`state_id`).
    pub(crate) identity: String,
    pub(crate) name: String,
    /// ID of the agent's project, when it has one.
    pub(crate) project: Option<String>,
    pub(crate) access: FlowAccess,
}

/// Why a request is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// 403: the caller may not do this.
    Forbidden(String),
    /// 409: the flow's state does not allow it now.
    Conflict(String),
    /// 400: the request itself is wrong.
    Invalid(String),
}

impl Refusal {
    pub(crate) fn message(&self) -> &str {
        match self {
            Refusal::Forbidden(message) | Refusal::Conflict(message) | Refusal::Invalid(message) => {
                message
            }
        }
    }
}

impl Caller {
    /// The owner a save by this caller gives the flow. `current` is the flow's owner before
    /// (None: a new flow); `owner_exists` whether that owner's agent still exists.
    pub(crate) fn owner_after_save(&self, current: Option<&FlowOwner>, owner_exists: bool) -> FlowOwner {
        match (self, current) {
            (Caller::Agent(agent), _) => FlowOwner::Agent {
                id: agent.identity.clone(),
                name: agent.name.clone(),
            },
            (Caller::Host, Some(owner)) if owner_exists => owner.clone(),
            (Caller::Host, _) => FlowOwner::Host,
        }
    }

    /// Whether the caller may see the flows of `project` (an ID).
    pub(crate) fn may_read(&self, project: &str) -> Result<(), Refusal> {
        match self {
            Caller::Host => Ok(()),
            Caller::Agent(agent) => {
                if agent.access == FlowAccess::Deny {
                    return Err(Refusal::Forbidden(
                        "Reading flows needs the flows permission.".to_owned(),
                    ));
                }
                agent.in_project(project)
            }
        }
    }

    /// Whether the caller may create a flow in `project` (`owner` None) or change, delete,
    /// start or cancel runs of a flow owned by `owner`.
    pub(crate) fn may_change(&self, project: &str, owner: Option<&FlowOwner>) -> Result<(), Refusal> {
        let Caller::Agent(agent) = self else {
            return Ok(());
        };
        agent.in_project(project)?;
        match (agent.access, owner) {
            (FlowAccess::Deny, _) => Err(Refusal::Forbidden(
                "Changing flows needs the flows permission.".to_owned(),
            )),
            (FlowAccess::Project, _) | (FlowAccess::Own, None) => Ok(()),
            (FlowAccess::Own, Some(owner)) if owner.agent_id() == Some(&agent.identity) => Ok(()),
            (FlowAccess::Own, Some(_)) => Err(Refusal::Forbidden(
                "This agent's flows permission covers only the flows it owns.".to_owned(),
            )),
        }
    }

    fn agent_id(&self) -> Option<&str> {
        match self {
            Caller::Host => None,
            Caller::Agent(agent) => Some(&agent.identity),
        }
    }
}

impl AgentCaller {
    fn in_project(&self, project: &str) -> Result<(), Refusal> {
        if self.project.as_deref() == Some(project) {
            Ok(())
        } else {
            Err(Refusal::Forbidden(
                "Agents reach only the flows of their own project.".to_owned(),
            ))
        }
    }
}

/// Whether a flow with these settings needs the user's approval to turn on.
pub(crate) fn needs_approval(project_requires: bool, settings: &FlowSettingsCfg) -> bool {
    project_requires && matches!(settings.owner, FlowOwner::Agent { .. })
}

/// `FlowSummary.approval`: `not_required`, `pending` or `approved`.
pub(crate) fn approval_state(project_requires: bool, settings: &FlowSettingsCfg) -> &'static str {
    if !needs_approval(project_requires, settings) {
        "not_required"
    } else if settings.approved {
        "approved"
    } else {
        "pending"
    }
}

/// Settings of the saved flow after `caller` saved it. `current` is None for a new flow (or a
/// file without settings, which is the user's and Off); `owner_exists` whether its owner agent
/// still exists.
pub(crate) fn after_save(
    caller: &Caller,
    project_requires: bool,
    current: Option<&FlowSettingsCfg>,
    owner_exists: bool,
) -> FlowSettingsCfg {
    let Some(current) = current else {
        // New flows start Off.
        return FlowSettingsCfg {
            mode: FlowMode::Off,
            owner: caller.owner_after_save(None, false),
            approved: false,
        };
    };
    let mut next = FlowSettingsCfg {
        mode: current.mode,
        owner: caller.owner_after_save(Some(&current.owner), owner_exists),
        // The user's save counts as reviewed, like an edit outside the daemon.
        approved: current.approved && matches!(caller, Caller::Host),
    };
    if let Caller::Agent(agent) = caller {
        turn_off_unreviewed(&mut next, project_requires, &current.owner, &agent.identity);
    }
    next
}

/// Settings of a flow that loads a file `caller` just saved: the flow's own code changed
/// under it. An agent's save resets its approval and turns it Off where it would otherwise
/// run code nobody approved; the user's save changes nothing.
pub(crate) fn after_loaded_save(
    caller: &Caller,
    project_requires: bool,
    current: &FlowSettingsCfg,
) -> FlowSettingsCfg {
    let mut next = current.clone();
    if let Caller::Agent(agent) = caller {
        next.approved = false;
        turn_off_unreviewed(&mut next, project_requires, &current.owner, &agent.identity);
    }
    next
}

/// An agent changed a flow's code. On stays On only for a flow that agent owned before and
/// that needs no approval: anything else would run the agent's code unreviewed (another
/// owner's permissions, or an approval given to other code).
fn turn_off_unreviewed(
    next: &mut FlowSettingsCfg,
    project_requires: bool,
    owner_before: &FlowOwner,
    agent: &str,
) {
    let own_before = owner_before.agent_id() == Some(agent);
    if next.mode == FlowMode::On && (needs_approval(project_requires, next) || !own_before) {
        next.mode = FlowMode::Off;
    }
}

/// A requested settings change (`PUT .../settings`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SettingsChange {
    pub(crate) mode: Option<FlowMode>,
    pub(crate) approved: Option<bool>,
    pub(crate) approved_hash: Option<String>,
}

/// What the flow is now, for a settings change.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FlowState<'a> {
    pub(crate) project_requires: bool,
    /// sha256 of the saved source.
    pub(crate) hash: &'a str,
    /// The saved source passed every check and test.
    pub(crate) valid: bool,
    /// The owner agent no longer exists.
    pub(crate) owner_gone: bool,
}

/// The settings after `change`, or why it is refused. Approving is the user's alone and names
/// the saved version; turning on (On or Dry run) needs a valid flow with an owner, and On
/// needs approval where it is required.
pub(crate) fn change_settings(
    caller: &Caller,
    current: &FlowSettingsCfg,
    state: FlowState,
    change: &SettingsChange,
) -> Result<FlowSettingsCfg, Refusal> {
    let mut next = current.clone();
    if let Some(approved) = change.approved {
        if caller.agent_id().is_some() {
            return Err(Refusal::Forbidden(
                "Only the user approves flows.".to_owned(),
            ));
        }
        if approved {
            match change.approved_hash.as_deref() {
                None | Some("") => {
                    return Err(Refusal::Invalid(
                        "Approving names the reviewed version: set approved_hash.".to_owned(),
                    ));
                }
                Some(hash) if hash != state.hash => {
                    return Err(Refusal::Conflict(
                        "The flow changed since that version; review the saved version and approve it."
                            .to_owned(),
                    ));
                }
                Some(_) => {}
            }
        }
        next.approved = approved;
    }
    let unapproved = needs_approval(state.project_requires, &next) && !next.approved;
    let mode = match change.mode {
        Some(mode) => mode,
        // Revoking approval turns an approval-bound flow off.
        None if next.mode == FlowMode::On && unapproved => FlowMode::Off,
        None => next.mode,
    };
    if mode != FlowMode::Off && change.mode.is_some_and(|wanted| wanted != current.mode) {
        if state.owner_gone {
            return Err(Refusal::Conflict(
                "The flow's owner no longer exists; save it to make it yours, then turn it on."
                    .to_owned(),
            ));
        }
        if !state.valid {
            return Err(Refusal::Conflict(
                "The flow has errors; an invalid flow cannot be turned on or dry-run.".to_owned(),
            ));
        }
    }
    if mode == FlowMode::On && unapproved {
        return Err(match caller {
            Caller::Agent(_) => Refusal::Forbidden(
                "This flow needs the user's approval before it turns on.".to_owned(),
            ),
            Caller::Host => Refusal::Conflict(
                "Approve the saved version before turning the flow on.".to_owned(),
            ),
        });
    }
    next.mode = mode;
    Ok(next)
}

// ── Run permissions ────────────────────────────────────────────────────

/// What a flow's owner may do now: an agent's current permissions and worker policy, or the
/// user's, whose `host.run` commands are the daemon's flow grant (`[daemon.flows]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) permissions: AgentPermissions,
    pub(crate) workers: WorkerPolicy,
}

impl Grant {
    /// The user: everything in the run's project, and `host_commands` the daemon's grant.
    pub(crate) fn host(host_commands: &BTreeSet<String>) -> Self {
        Self {
            permissions: AgentPermissions {
                followup: PermissionScope::ProjectAgents,
                cancel: PermissionScope::ProjectAgents,
                terminal: PermissionScope::ProjectAgents,
                lifecycle: PermissionScope::ProjectAgents,
                delete: PermissionScope::ProjectAgents,
                board_access: BoardAccess::Admin,
                own_project_board: true,
                visible_boards: BTreeSet::new(),
                worktrees: true,
                land: true,
                flows: FlowAccess::Project,
                host_commands: host_commands.clone(),
            },
            workers: WorkerPolicy {
                enabled: true,
                all_templates: true,
                recursive: true,
                ..WorkerPolicy::default()
            },
        }
    }

    /// A run's permissions: the owner's narrowed by the flow's `limits()`, and the commands
    /// `host.run` may execute (the owner's grant ∩ `limits(host_commands=)`, sorted).
    pub(crate) fn narrow(&self, limits: &LimitsSpec) -> (AgentPermissions, Vec<String>) {
        let mut permissions = self.permissions.clone();
        if let Some(board) = &limits.board {
            permissions.board_access = permissions.board_access.min(board_limit(board));
        }
        let declared: BTreeSet<&String> = limits.host_commands.iter().collect();
        let commands: BTreeSet<String> = self
            .permissions
            .host_commands
            .iter()
            .filter(|command| declared.contains(command))
            .cloned()
            .collect();
        permissions.host_commands = commands.clone();
        (permissions, commands.into_iter().collect())
    }
}

/// `limits(board=)`: `off`, `read`, `write`; anything else grants nothing.
fn board_limit(text: &str) -> BoardAccess {
    match text {
        "write" => BoardAccess::Write,
        "read" => BoardAccess::Read,
        _ => BoardAccess::Off,
    }
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
