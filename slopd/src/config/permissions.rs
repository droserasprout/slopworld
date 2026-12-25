//! Current agent authority. Credentials identify callers; this policy selects their targets.
use serde::{Deserialize, Deserializer, Serialize};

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

/// Whose worktrees or flows an agent may act on.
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

/// Saved records may hold `worktrees` and `land` as switches: on means the agent's project.
fn scope_or_switch<'de, D: Deserializer<'de>>(value: D) -> Result<ProjectScope, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Switch(bool),
        Scope(ProjectScope),
    }
    Ok(match Value::deserialize(value)? {
        Value::Switch(true) => ProjectScope::Project,
        Value::Switch(false) => ProjectScope::Deny,
        Value::Scope(scope) => scope,
    })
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
    pub own_project_board: bool,
    pub visible_boards: std::collections::BTreeSet<String>,
    /// Create, rename and remove worktrees, and run their checks.
    #[serde(deserialize_with = "scope_or_switch")]
    pub worktrees: ProjectScope,
    /// Land worktrees, which moves the project's base branch. Never inherited.
    #[serde(deserialize_with = "scope_or_switch")]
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
            own_project_board: true,
            visible_boards: Default::default(),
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
            worktrees: ProjectScope::Deny,
            land: ProjectScope::Deny,
            flows: ProjectScope::Deny,
            ..Self::default()
        }
    }

    /// Makes a saved record without permissions state none, so reading it back takes
    /// [`Self::unstated`] rather than what a new agent gets.
    pub(crate) fn state_in_record(record: &mut toml::Value) {
        if let Some(table) = record.as_table_mut() {
            table
                .entry("permissions")
                .or_insert_with(|| toml::Value::Table(Default::default()));
        }
    }

    /// Landing takes both permissions, so it reaches only as far as the narrower one.
    pub(crate) fn landing(&self) -> ProjectScope {
        self.worktrees.min(self.land)
    }

    pub(crate) fn sees_board(&self, board: &str, project: Option<&str>) -> bool {
        self.visible_boards.contains(board) || (self.own_project_board && project == Some(board))
    }

    /// The boards `sees_board` admits, for a store read that filters by them.
    pub(crate) fn seen_boards(&self, project: Option<&str>) -> Vec<String> {
        let mut boards: Vec<String> = self.visible_boards.iter().cloned().collect();
        if self.own_project_board
            && let Some(project) = project
        {
            boards.push(project.to_owned());
        }
        boards
    }

    pub(crate) fn intersect(self, ceiling: &Self, project: &str) -> Self {
        // Scoped spawns stay in the parent project. An explicit grant on one side
        // can overlap the dynamic project checkbox on the other side.
        let visible_boards = self
            .visible_boards
            .union(&ceiling.visible_boards)
            .filter(|id| {
                self.sees_board(id, Some(project)) && ceiling.sees_board(id, Some(project))
            })
            .cloned()
            .collect();
        Self {
            followup: self.followup.min(ceiling.followup),
            cancel: self.cancel.min(ceiling.cancel),
            terminal: self.terminal.min(ceiling.terminal),
            lifecycle: self.lifecycle.min(ceiling.lifecycle),
            delete: self.delete.min(ceiling.delete),
            board_access: self.board_access.min(ceiling.board_access),
            own_project_board: self.own_project_board && ceiling.own_project_board,
            visible_boards,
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
