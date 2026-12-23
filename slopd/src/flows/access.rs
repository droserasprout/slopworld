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
//!   the owner agent is gone: then the flow becomes the user's, and one that loads other files
//!   needs the user's review first (they may be the departed agent's).
//! - Agent-owned flows need the user's approval to turn on when the project asks for it
//!   (`flow_approval`); so does any flow loading code an agent changed that is not its own
//!   (`needs_review`), whatever the project asks. Approval names the saved version it covers.
//! - An agent turns on (On or Dry run) without asking only its own flows that need no
//!   approval or have it; otherwise the user decides in the Inbox (`application::flows`).

use std::collections::BTreeSet;

use crate::config::{
    AgentPermissions, BoardAccess, FlowAccess, FlowOwner, FlowSettingsCfg, PermissionScope,
    WorkerPolicy,
};
use crate::flows::api::decl::LimitsSpec;
use crate::flows::events::Actor;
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
            Refusal::Forbidden(message)
            | Refusal::Conflict(message)
            | Refusal::Invalid(message) => message,
        }
    }
}

impl Caller {
    /// The owner a save by this caller gives the flow. `current` is the flow's owner before
    /// (None: a new flow); `owner_exists` whether that owner's agent still exists.
    pub(crate) fn owner_after_save(
        &self,
        current: Option<&FlowOwner>,
        owner_exists: bool,
    ) -> FlowOwner {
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
    pub(crate) fn may_change(
        &self,
        project: &str,
        owner: Option<&FlowOwner>,
    ) -> Result<(), Refusal> {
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

    /// The caller as the author of what it changes.
    pub(crate) fn actor(&self) -> Actor {
        match self {
            Caller::Host => Actor::Host,
            Caller::Agent(agent) => Actor::Agent {
                id: agent.identity.clone(),
                name: agent.name.clone(),
            },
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

/// Whether a flow with these settings needs the user's approval to turn on: an agent's flow
/// where the project asks for it, and any flow loading an agent's code it has not reviewed.
pub(crate) fn needs_approval(project_requires: bool, settings: &FlowSettingsCfg) -> bool {
    settings.needs_review || (project_requires && matches!(settings.owner, FlowOwner::Agent { .. }))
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
/// still exists; `loads` whether the saved text loads other files.
pub(crate) fn after_save(
    caller: &Caller,
    project_requires: bool,
    current: Option<&FlowSettingsCfg>,
    owner_exists: bool,
    loads: bool,
) -> FlowSettingsCfg {
    let Some(current) = current else {
        // New flows start Off.
        return FlowSettingsCfg {
            owner: caller.owner_after_save(None, false),
            ..FlowSettingsCfg::default()
        };
    };
    let mut next = FlowSettingsCfg {
        mode: current.mode,
        owner: caller.owner_after_save(Some(&current.owner), owner_exists),
        // The user's save counts as reviewed, like an edit outside the daemon.
        approved: current.approved && matches!(caller, Caller::Host),
        // A save shows only this file, not the agent's code it loads: only an approval
        // clears this.
        needs_review: current.needs_review,
        // A request to approve covers the version it named; the store withdraws its decision.
        approval_request: None,
    };
    if let Caller::Agent(agent) = caller {
        turn_off_unreviewed(&mut next, project_requires, &current.owner, &agent.identity);
    } else if loads && next.owner != current.owner {
        // A departed agent's flow becomes the user's: what it loads would run with the user's
        // permissions, and nothing showed the user that code.
        next.needs_review = true;
        next.approved = false;
        next.mode = FlowMode::Off;
    }
    next
}

/// Settings of a flow that loads a file `caller` just saved: the flow's own code changed
/// under it. An agent's save resets its approval, whoever owns it; a flow that is not that
/// agent's then needs the user's review before it turns on, and turns Off where it would
/// otherwise run code nobody approved. The user's save changes nothing.
pub(crate) fn after_loaded_save(
    caller: &Caller,
    project_requires: bool,
    current: &FlowSettingsCfg,
) -> FlowSettingsCfg {
    let mut next = current.clone();
    if let Caller::Agent(agent) = caller {
        next.approved = false;
        if current.owner.agent_id() != Some(&agent.identity) {
            // Another owner's permissions would run this agent's code.
            next.needs_review = true;
        }
        // A request to approve would approve code it did not show.
        next.approval_request = None;
        turn_off_unreviewed(&mut next, project_requires, &current.owner, &agent.identity);
    }
    next
}

/// An agent changed a flow's code. On stays On only for a flow that agent owned before and
/// that needs no approval: anything else would run the agent's code unreviewed (another
/// owner's permissions, or an approval given to other code). Dry run stays unless the flow
/// needs approval.
fn turn_off_unreviewed(
    next: &mut FlowSettingsCfg,
    project_requires: bool,
    owner_before: &FlowOwner,
    agent: &str,
) {
    let own_before = owner_before.agent_id() == Some(agent);
    let unreviewed = match next.mode {
        FlowMode::Off => false,
        FlowMode::DryRun => needs_approval(project_requires, next),
        FlowMode::On => needs_approval(project_requires, next) || !own_before,
    };
    if unreviewed {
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
    /// The saved flow's review hash: its source and every file it loads.
    pub(crate) review_hash: &'a str,
    /// The saved source passed every check and test.
    pub(crate) valid: bool,
    /// The owner agent no longer exists.
    pub(crate) owner_gone: bool,
}

/// What an accepted settings change does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Settled {
    /// Commit these settings. Any open request to approve is settled by them.
    Apply(FlowSettingsCfg),
    /// An agent asks to turn a flow that needs approval to this mode: the user decides in the
    /// Inbox, and the settings stay until then.
    Ask(FlowMode),
}

/// What `change` does, or why it is refused. Approving is the user's alone and names the
/// saved version; turning on (On or Dry run) needs a valid flow with an owner. Where approval
/// is required, the user turns an unapproved flow to Dry run but approves it before On; an
/// agent's request for either asks the user, as does its request to turn on a flow it does
/// not own that the user has not approved.
pub(crate) fn change_settings(
    caller: &Caller,
    current: &FlowSettingsCfg,
    state: FlowState,
    change: &SettingsChange,
) -> Result<Settled, Refusal> {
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
                Some(hash) if hash != state.review_hash => {
                    return Err(Refusal::Conflict(
                        "The flow or a file it loads changed since that version; review the saved version and approve it."
                            .to_owned(),
                    ));
                }
                Some(_) => {}
            }
        }
        next.approved = approved;
        if approved {
            next.needs_review = false;
        }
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
    let turning_on = mode != FlowMode::Off && mode != current.mode;
    match caller {
        // An agent turns on only its own flows without the user's approval: another's would
        // run with that owner's permissions on the agent's say.
        Caller::Agent(agent)
            if turning_on
                && (unapproved
                    || (current.owner.agent_id() != Some(&agent.identity) && !next.approved)) =>
        {
            return Ok(Settled::Ask(mode));
        }
        Caller::Host if mode == FlowMode::On && unapproved => {
            return Err(Refusal::Conflict(
                "Approve the saved version before turning the flow on.".to_owned(),
            ));
        }
        _ => {}
    }
    next.mode = mode;
    next.approval_request = None;
    Ok(Settled::Apply(next))
}

// ── Run permissions ────────────────────────────────────────────────────

/// What a flow's owner may do now: an agent's current permissions and worker policy, or the
/// user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) permissions: AgentPermissions,
    pub(crate) workers: WorkerPolicy,
    /// The user's grant: `host.run` may execute every command the flow declares in
    /// `limits(host_commands=)`. An agent's runs stay within its own `host_commands`.
    pub(crate) every_command: bool,
}

impl Grant {
    /// The user: everything in the run's project, and every command the flow declares.
    pub(crate) fn host() -> Self {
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
                host_commands: BTreeSet::new(),
            },
            workers: WorkerPolicy {
                enabled: true,
                all_templates: true,
                recursive: true,
                ..WorkerPolicy::default()
            },
            every_command: true,
        }
    }

    /// An agent: its current permissions and worker policy.
    pub(crate) fn agent(permissions: AgentPermissions, workers: WorkerPolicy) -> Self {
        Self {
            permissions,
            workers,
            every_command: false,
        }
    }

    /// The declared commands this grant does not cover, in declaration order.
    pub(crate) fn missing_commands<'a>(&self, limits: &'a LimitsSpec) -> Vec<&'a str> {
        limits
            .host_commands
            .iter()
            .filter(|command| !self.covers(command))
            .map(String::as_str)
            .collect()
    }

    fn covers(&self, command: &str) -> bool {
        self.every_command || self.permissions.host_commands.contains(command)
    }

    /// A run's permissions: the owner's narrowed by the flow's `limits()`. Their
    /// `host_commands` are the declared commands this grant covers; the engine applies the
    /// same rule to the owner's commands (`flows::engine::host::host_commands`).
    pub(crate) fn narrow(&self, limits: &LimitsSpec) -> AgentPermissions {
        let mut permissions = self.permissions.clone();
        if let Some(board) = &limits.board {
            permissions.board_access = permissions.board_access.min(board_limit(board));
        }
        permissions.host_commands = limits
            .host_commands
            .iter()
            .filter(|command| self.covers(command))
            .cloned()
            .collect();
        permissions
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
