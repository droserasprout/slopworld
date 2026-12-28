//! Who may read and change flows, and what a save or a settings change does to a flow's mode
//! and approval (SW-690 M2, "Run identity and permissions"). Pure policy over the caller and
//! the settings in project config: the flow store (`application::flows`) resolves callers and
//! commits; the HTTP handlers map [`Refusal`]s to statuses.
//!
//! A flow belongs to its project. Its runs act with full permissions there ([`run_grant`]),
//! narrowed by the flow's `limits()`, whoever wrote or started it, so what an agent writes
//! runs only once the user has approved it:
//!
//! - The user (root, `host`) reads and changes every flow, and alone approves.
//! - An agent's `AgentPermissions.flows`: `deny` nothing; `project` reads, changes, starts and
//!   cancels every flow of its project; `all` those of every project.
//! - An agent's save leaves the saved flow, and every flow that loads the file, Off and
//!   awaiting approval ([`FlowApproval::Pending`]). The user's save keeps the approval as it
//!   was: it shows them only the flow's own file, not an agent's code it loads.
//! - A flow that loads a file awaiting approval awaits approval itself, whoever wrote the
//!   load: the user's save, or settings change, of such a flow marks it ([`loads_pending`]), and
//!   starts and views read it so whether marked or not ([`effective_settings`]).
//! - Approval names the saved version it covers: the flow and every file it loads, which it
//!   approves too ([`approve_loaded`]). While one of them does not parse, what the flow loads
//!   is unknown: that holds the flow, and refuses its approval.
//! - An agent turns on (On or Dry run) without asking only a flow the user approved; otherwise
//!   the user decides in the Inbox (`application::flows`).

use std::collections::BTreeMap;

use crate::config::{
    AgentPermissions, BoardAccess, BoardScope, FlowApproval, FlowSettingsCfg, PermissionScope,
    ProjectScope,
};
use crate::flows::api::decl::LimitsSpec;
use crate::flows::engine::host::Grant;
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
    pub(crate) access: ProjectScope,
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
    /// Whether the caller may see the flows of `project` (an ID).
    pub(crate) fn may_read(&self, project: &str) -> Result<(), Refusal> {
        match self {
            Caller::Host => Ok(()),
            Caller::Agent(agent) => {
                if !agent.access.allowed() {
                    return Err(Refusal::Forbidden(
                        "Reading flows needs the flows permission.".to_owned(),
                    ));
                }
                agent.reaches(project)
            }
        }
    }

    /// Whether the caller may create, change, delete or start flows of `project` (an ID), or
    /// cancel their runs.
    pub(crate) fn may_change(&self, project: &str) -> Result<(), Refusal> {
        let Caller::Agent(agent) = self else {
            return Ok(());
        };
        if !agent.access.allowed() {
            return Err(Refusal::Forbidden(
                "Changing flows needs the flows permission.".to_owned(),
            ));
        }
        agent.reaches(project)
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
}

impl AgentCaller {
    fn reaches(&self, project: &str) -> Result<(), Refusal> {
        if self
            .access
            .reaches(self.project.as_deref() == Some(project))
        {
            Ok(())
        } else {
            Err(Refusal::Forbidden(
                "This agent reaches only the flows of its own project.".to_owned(),
            ))
        }
    }
}

/// Whether any of the files a flow loads (`loaded`, by flow name) awaits approval.
pub(crate) fn loads_pending(flows: &BTreeMap<String, FlowSettingsCfg>, loaded: &[String]) -> bool {
    loaded.iter().any(|file| {
        flows
            .get(file)
            .is_some_and(|settings| settings.approval == FlowApproval::Pending)
    })
}

/// The settings `name` has with the saved files it loads (`loaded`, by flow name): the stored
/// ones, awaiting approval also while a file it loads does. What a start, the active flows and
/// a view go by: no save marks a load written on disk, or one from before saves marked them.
pub(crate) fn effective_settings(
    flows: &BTreeMap<String, FlowSettingsCfg>,
    name: &str,
    loaded: &[String],
) -> FlowSettingsCfg {
    let mut settings = flows.get(name).cloned().unwrap_or_default();
    if loads_pending(flows, loaded) {
        settings.approval = FlowApproval::Pending;
    }
    settings
}

/// Approves the files an approved flow loads: the approval covered their code, and one left
/// awaiting approval would hold the flow again at its next save. `loaded` are the files it
/// really loads (`ProjectFiles::resolved_loads`), never a guess.
pub(crate) fn approve_loaded(flows: &mut BTreeMap<String, FlowSettingsCfg>, loaded: &[String]) {
    for file in loaded {
        if let Some(settings) = flows.get_mut(file)
            && settings.approval == FlowApproval::Pending
        {
            settings.approval = FlowApproval::Approved;
        }
    }
}

/// Settings of the saved flow after `caller` saved it. `current` is None for a new flow, or a
/// file without settings, which is the user's and Off. `pending`: the saved version loads a
/// file awaiting approval ([`loads_pending`]).
pub(crate) fn after_save(
    caller: &Caller,
    current: Option<&FlowSettingsCfg>,
    pending: bool,
) -> FlowSettingsCfg {
    match caller {
        Caller::Agent(_) => awaiting_approval(),
        Caller::Host if pending => awaiting_approval(),
        // The user's save counts as reviewed, like an edit outside the daemon, but shows only
        // this file, not an agent's code it loads: one awaiting approval still does. A request
        // to approve covers the version it named; the store withdraws its decision.
        Caller::Host => FlowSettingsCfg {
            approval_request: None,
            ..current.cloned().unwrap_or_default()
        },
    }
}

/// Settings of a flow that loads a file `caller` just saved: the flow's own code changed
/// under it. The user's save changes nothing, unless the flow now loads a file awaiting
/// approval (`pending`).
pub(crate) fn after_loaded_save(
    caller: &Caller,
    current: &FlowSettingsCfg,
    pending: bool,
) -> FlowSettingsCfg {
    match caller {
        Caller::Agent(_) => awaiting_approval(),
        Caller::Host if pending => awaiting_approval(),
        Caller::Host => current.clone(),
    }
}

/// The flow runs code of an agent the user has not approved: it stops, and an earlier
/// approval, or an open request for one, covered other code.
fn awaiting_approval() -> FlowSettingsCfg {
    FlowSettingsCfg {
        mode: FlowMode::Off,
        approval: FlowApproval::Pending,
        approval_request: None,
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
    /// The saved flow's review hash: its source and every file it loads.
    pub(crate) review_hash: &'a str,
    /// The saved source passed every check and test.
    pub(crate) valid: bool,
    /// The flow's file, or one it loads, that does not parse: what else it loads is unknown.
    pub(crate) unparsed: Option<&'a str>,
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
/// saved version, whose loads must all be known; turning on (On or Dry run) needs a valid flow. The user turns a flow awaiting
/// approval to Dry run but approves it before On; an agent's request to turn on any flow the
/// user has not approved asks the user, also when it is On and held for approval.
pub(crate) fn change_settings(
    caller: &Caller,
    current: &FlowSettingsCfg,
    state: FlowState,
    change: &SettingsChange,
) -> Result<Settled, Refusal> {
    let mut next = current.clone();
    if let Some(approved) = change.approved {
        if matches!(caller, Caller::Agent(_)) {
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
            if let Some(file) = state.unparsed {
                return Err(Refusal::Conflict(format!(
                    "`{file}` cannot be parsed, so which files the flow loads is unknown and nothing was approved. Fix that file, then review the flow and approve it."
                )));
            }
        }
        next.approval = match (approved, current.approval) {
            (true, _) => FlowApproval::Approved,
            // Nothing to take back: only the user wrote it.
            (false, FlowApproval::NotRequired) => FlowApproval::NotRequired,
            (false, _) => FlowApproval::Pending,
        };
    }
    let pending = next.approval == FlowApproval::Pending;
    let mode = match change.mode {
        Some(mode) => mode,
        // Revoking approval turns the flow off.
        None if next.mode == FlowMode::On && pending => FlowMode::Off,
        None => next.mode,
    };
    // On already, but a file changed and it starts nothing until the user approves: asking for
    // On again asks for that approval.
    let held_on = change.mode == Some(FlowMode::On) && current.mode == FlowMode::On && pending;
    let turning_on = mode != FlowMode::Off && mode != current.mode;
    if (turning_on || held_on) && !state.valid {
        return Err(Refusal::Conflict(
            "The flow has errors; an invalid flow cannot be turned on or dry-run.".to_owned(),
        ));
    }
    match caller {
        // Its runs act with the project's full permissions, on the agent's say.
        Caller::Agent(_) if held_on || (turning_on && next.approval != FlowApproval::Approved) => {
            return Ok(Settled::Ask(mode));
        }
        Caller::Host if mode == FlowMode::On && pending => {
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

/// What a run may do now: everything in its project, narrowed by the `limits()` of the version
/// it pinned. `host.run` may execute only the commands those limits declare.
pub(crate) fn run_grant(limits: &LimitsSpec) -> Grant {
    Grant {
        permissions: AgentPermissions {
            followup: PermissionScope::ProjectAgents,
            cancel: PermissionScope::ProjectAgents,
            terminal: PermissionScope::ProjectAgents,
            lifecycle: PermissionScope::ProjectAgents,
            delete: PermissionScope::ProjectAgents,
            board_access: limits
                .board
                .as_deref()
                .map_or(BoardAccess::Admin, board_limit),
            boards: BoardScope::Project,
            spawn: ProjectScope::Project,
            worktrees: ProjectScope::Project,
            land: ProjectScope::Project,
            flows: ProjectScope::Project,
        },
        host_commands: limits.host_commands.clone(),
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
