//! Current agent authority. Credentials identify callers; this policy selects their targets.
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionScope {
    #[default]
    Deny,
    OwnWorkers,
    ProjectAgents,
    /// Agents of every project. Host terminals are never agents.
    AllAgents,
}

impl PermissionScope {
    pub(crate) fn allows(self, own_worker: bool, same_project: bool) -> bool {
        match self {
            Self::Deny => false,
            Self::OwnWorkers => own_worker,
            // Wider than its own workers even once one of them sits in another project.
            Self::ProjectAgents => own_worker || same_project,
            Self::AllAgents => true,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardAccess {
    Off,
    Read,
    #[default]
    Write,
    Admin,
}

/// The projects an agent may act on, for what belongs to a project: worktrees, flows, workers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectScope {
    #[default]
    Deny,
    /// Those of the agent's own project.
    Project,
    /// Those of every project.
    All,
}

impl ProjectScope {
    pub(crate) fn allowed(self) -> bool {
        self != Self::Deny
    }

    pub(crate) fn reaches(self, own_project: bool) -> bool {
        match self {
            Self::Deny => false,
            Self::Project => own_project,
            Self::All => true,
        }
    }
}

/// Whose boards `board_access` applies to.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardScope {
    /// The board of the agent's own project.
    #[default]
    Project,
    All,
}

/// `Default` is what a new agent gets. A record or request that names only some permissions
/// takes the others from [`AgentPermissions::unstated`], so an omission never widens access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default = "AgentPermissions::unstated", deny_unknown_fields)]
pub struct AgentPermissions {
    pub followup: PermissionScope,
    pub cancel: PermissionScope,
    pub terminal: PermissionScope,
    pub lifecycle: PermissionScope,
    pub delete: PermissionScope,
    pub board_access: BoardAccess,
    pub boards: BoardScope,
    /// The projects the agent may start workers in, from any template. A worker spawns in
    /// turn as far as its own template and its parent both allow.
    pub spawn: ProjectScope,
    /// Create, rename and remove worktrees, and run their checks.
    pub worktrees: ProjectScope,
    /// Land worktrees, which moves the project's base branch. Never inherited.
    pub land: ProjectScope,
    pub flows: ProjectScope,
}

impl Default for AgentPermissions {
    fn default() -> Self {
        Self {
            followup: PermissionScope::ProjectAgents,
            cancel: PermissionScope::ProjectAgents,
            terminal: PermissionScope::ProjectAgents,
            lifecycle: PermissionScope::ProjectAgents,
            delete: PermissionScope::ProjectAgents,
            board_access: BoardAccess::Write,
            boards: BoardScope::Project,
            spawn: ProjectScope::Project,
            worktrees: ProjectScope::Project,
            land: ProjectScope::Project,
            flows: ProjectScope::Project,
        }
    }
}

impl AgentPermissions {
    /// What a permission is when a record or request states others but not it.
    pub(crate) fn unstated() -> Self {
        Self {
            followup: PermissionScope::OwnWorkers,
            cancel: PermissionScope::OwnWorkers,
            terminal: PermissionScope::Deny,
            lifecycle: PermissionScope::Deny,
            delete: PermissionScope::Deny,
            spawn: ProjectScope::Deny,
            worktrees: ProjectScope::Deny,
            land: ProjectScope::Deny,
            flows: ProjectScope::Deny,
            ..Self::default()
        }
    }

    /// Reads what `record`, a saved agent, worker or template defaults, says about permissions
    /// in the current terms. A record without any states none, so it takes [`Self::unstated`]
    /// rather than what a new agent gets. Settings that no longer exist never widen into the
    /// ones that replaced them, but for the choice of templates, which is dropped.
    pub(crate) fn upgrade_record(record: &mut serde_json::Value) {
        use serde_json::{Value, json};
        let Some(record) = record.as_object_mut() else {
            return;
        };
        let workers = record.remove("workers");
        let Some(permissions) = record
            .entry("permissions")
            .or_insert_with(|| json!({}))
            .as_object_mut()
        else {
            return;
        };
        for key in ["worktrees", "land"] {
            if let Some(Value::Bool(on)) = permissions.get(key) {
                let scope = if *on { "project" } else { "deny" };
                permissions.insert(key.into(), scope.into());
            }
        }
        let own_board = permissions.remove("own_project_board");
        permissions.remove("visible_boards");
        if own_board == Some(Value::Bool(false)) && !permissions.contains_key("boards") {
            permissions.insert("board_access".into(), "off".into());
        }
        let flag = |workers: &Value, key: &str| workers.get(key).and_then(Value::as_bool);
        let spawned = workers.is_some_and(|workers| {
            let some_template = flag(&workers, "all_templates") != Some(false)
                || workers
                    .get("templates")
                    .and_then(Value::as_array)
                    .is_some_and(|names| !names.is_empty());
            flag(&workers, "enabled") == Some(true) && some_template
        });
        if spawned && !permissions.contains_key("spawn") {
            permissions.insert("spawn".into(), "project".into());
        }
    }

    /// No permission at all: a worker that waits for a slot, until the recheck grants it some.
    pub(crate) fn none() -> Self {
        Self {
            followup: PermissionScope::Deny,
            cancel: PermissionScope::Deny,
            terminal: PermissionScope::Deny,
            lifecycle: PermissionScope::Deny,
            delete: PermissionScope::Deny,
            board_access: BoardAccess::Off,
            boards: BoardScope::Project,
            spawn: ProjectScope::Deny,
            worktrees: ProjectScope::Deny,
            land: ProjectScope::Deny,
            flows: ProjectScope::Deny,
        }
    }

    /// Every permission at its widest: what an agent with SlopWorld control may do.
    pub(crate) fn full() -> Self {
        Self {
            followup: PermissionScope::AllAgents,
            cancel: PermissionScope::AllAgents,
            terminal: PermissionScope::AllAgents,
            lifecycle: PermissionScope::AllAgents,
            delete: PermissionScope::AllAgents,
            board_access: BoardAccess::Admin,
            boards: BoardScope::All,
            spawn: ProjectScope::All,
            worktrees: ProjectScope::All,
            land: ProjectScope::All,
            flows: ProjectScope::All,
        }
    }

    /// Landing takes both permissions, so it reaches only as far as the narrower one.
    pub(crate) fn landing(&self) -> ProjectScope {
        self.worktrees.min(self.land)
    }

    pub(crate) fn sees_board(&self, board: &str, project: Option<&str>) -> bool {
        self.boards == BoardScope::All || project == Some(board)
    }

    /// The boards `sees_board` admits, for a store read that filters by them; `None` for every
    /// board.
    pub(crate) fn seen_boards(&self, project: Option<&str>) -> Option<Vec<String>> {
        match self.boards {
            BoardScope::All => None,
            BoardScope::Project => Some(project.map(str::to_owned).into_iter().collect()),
        }
    }

    /// What the holder may do in a project that is not its own, in that project's terms: the
    /// ceiling for a worker it spawns there, whose own project that is.
    pub(crate) fn elsewhere(&self) -> Self {
        let agents = |scope: PermissionScope| match scope {
            PermissionScope::ProjectAgents => PermissionScope::OwnWorkers,
            scope => scope,
        };
        let owned = |scope: ProjectScope| match scope {
            ProjectScope::Project => ProjectScope::Deny,
            scope => scope,
        };
        Self {
            followup: agents(self.followup),
            cancel: agents(self.cancel),
            terminal: agents(self.terminal),
            lifecycle: agents(self.lifecycle),
            delete: agents(self.delete),
            board_access: match self.boards {
                BoardScope::Project => BoardAccess::Off,
                BoardScope::All => self.board_access,
            },
            boards: self.boards,
            spawn: owned(self.spawn),
            worktrees: owned(self.worktrees),
            land: owned(self.land),
            flows: owned(self.flows),
        }
    }

    /// What a worker with these permissions may do below a parent with `ceiling`.
    pub(crate) fn intersect(self, ceiling: &Self) -> Self {
        Self {
            followup: self.followup.min(ceiling.followup),
            cancel: self.cancel.min(ceiling.cancel),
            terminal: self.terminal.min(ceiling.terminal),
            lifecycle: self.lifecycle.min(ceiling.lifecycle),
            delete: self.delete.min(ceiling.delete),
            board_access: self.board_access.min(ceiling.board_access),
            boards: self.boards.min(ceiling.boards),
            spawn: self.spawn.min(ceiling.spawn),
            worktrees: self.worktrees.min(ceiling.worktrees),
            // A spawned worker never lands, whatever its template or parent allows: it
            // would otherwise merge its own work into the base branch.
            land: ProjectScope::Deny,
            flows: self.flows.min(ceiling.flows),
        }
    }
}

#[cfg(test)]
impl From<super::WorkerAccess> for AgentPermissions {
    fn from(access: super::WorkerAccess) -> Self {
        let scope = |enabled| {
            if enabled {
                PermissionScope::OwnWorkers
            } else {
                PermissionScope::Deny
            }
        };
        Self {
            followup: scope(access.followup),
            cancel: scope(access.cancel),
            terminal: scope(access.terminal),
            lifecycle: scope(access.lifecycle),
            ..Self::unstated()
        }
    }
}

#[cfg(test)]
#[path = "permissions_tests.rs"]
mod tests;
