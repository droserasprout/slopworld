//! Assembled configuration read model and workspace record types.
//! settings owns machine settings; storage owns persisted workspace records.

use super::{Settings, is_false, is_true, library::LibraryItemCfg, sandbox::*, yes};
use serde::{Deserialize, Serialize};

/// Loaded configuration, including the separately stored library catalog.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(flatten)]
    pub settings: Settings,
    // Persistent workspace and process records.
    #[serde(default, rename = "project")]
    pub projects: Vec<ProjectCfg>,
    #[serde(default, rename = "session")]
    pub sessions: Vec<SessionCfg>,
    /// Loaded from per-kind catalog files; omitted from the main configuration document.
    #[serde(default, rename = "library", skip_serializing)]
    pub library: Vec<LibraryItemCfg>,
    /// Host shells have a separate creation route and cannot become agent sessions.
    #[serde(
        default,
        rename = "host_terminal",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub host_terminals: Vec<HostTerminalCfg>,
}

// Field access remains convenient for effective configuration consumers. Persistence
// chooses Settings explicitly; the assembled view does not own a root document.
impl std::ops::Deref for Config {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        &self.settings
    }
}

impl std::ops::DerefMut for Config {
    fn deref_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }
}

/// A project owns the paths it exposes to its agents. It includes the primary directory implicitly.
/// A mount with that directory as both source and destination changes its mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectCfg {
    /// Launch-only authority copied from a registered Worktree, never from checkout files.
    #[serde(skip)]
    pub(crate) worktree_repository: Option<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Empty uses `<dir>/.worktrees`; explicit roots contain project-name subdirectories.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worktree_root: String,
    pub name: String,
    /// Required unless this is a temporary project.
    #[serde(default)]
    pub dir: String,
    /// Derive a temporary path from the name; create it on first launch. The record persists.
    /// Library errands instead use temporary workspaces without stored project records.
    #[serde(default)]
    pub temp: bool,
    /// Literal host/sandbox path pairs. Project shortcuts copy paths once, never references.
    #[serde(default)]
    pub mounts: Vec<Mount>,
    /// Commands that check a worktree in a headless sandbox (`checks/`). They live in the
    /// daemon config, never in checkout files, which a worker could edit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckCfg>,
    /// What landing a worktree requires beyond readiness.
    #[serde(default, skip_serializing_if = "LandPolicy::is_default")]
    pub land: LandPolicy,
    /// Whether `task finish` from a worker runs the project checks first.
    #[serde(default, skip_serializing_if = "FinishGate::is_default")]
    pub finish_gate: FinishGate,
    /// Settings of the project's flows by name (`<CONFIG>/flows/<id>/<name>.star`): mode,
    /// owner, approval. Changed only through the flow routes; kept off the wire views.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub flows: std::collections::BTreeMap<String, super::FlowSettingsCfg>,
    /// Agent-written flows need the user's approval before they turn on.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub flow_approval: bool,
}

impl Default for ProjectCfg {
    fn default() -> Self {
        Self {
            worktree_repository: None,
            id: String::new(),
            worktree_root: String::new(),
            name: String::new(),
            dir: String::new(),
            temp: false,
            mounts: Vec::new(),
            checks: Vec::new(),
            land: LandPolicy::default(),
            finish_gate: FinishGate::default(),
            flows: std::collections::BTreeMap::new(),
            flow_approval: true,
        }
    }
}

/// The finish gate (SW-518): a worker's finish runs the needed checks on its worktree,
/// and failures go back to the same worker up to `retries` times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinishGate {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_finish_retries")]
    pub retries: u32,
}

/// Most failed rounds a gate may send back before it settles anyway.
pub const MAX_FINISH_RETRIES: u32 = 10;

fn default_finish_retries() -> u32 {
    2
}

impl Default for FinishGate {
    fn default() -> Self {
        Self {
            enabled: false,
            retries: default_finish_retries(),
        }
    }
}

impl FinishGate {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Land gates a project can set. Both read only the daemon config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandPolicy {
    /// A passed run of every needed check on the exact tree being landed.
    #[serde(default = "yes")]
    pub require_checks: bool,
    /// A signature header on every landed commit (present, not verified).
    #[serde(default)]
    pub require_signed: bool,
}

impl Default for LandPolicy {
    fn default() -> Self {
        Self {
            require_checks: true,
            require_signed: false,
        }
    }
}

impl LandPolicy {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// One project check: `sh -c command` in the worktree, with a time limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckCfg {
    pub name: String,
    pub command: String,
    /// Path prefixes that make the check needed; empty means every change does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default = "default_check_timeout")]
    pub timeout_s: u64,
    /// The private network; checks run with none by default.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub network: bool,
}

fn default_check_timeout() -> u64 {
    1800
}

/// An agent is a command preset plus its process settings. Workspace mounts belong to the project
/// so every agent in the same project starts from the same directory view.
#[derive(Clone, Serialize, Deserialize)]
pub struct SessionCfg {
    // Identity and workspace.
    /// Empty selects the original project checkout.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worktree: String,
    pub name: String,
    /// A non-empty manual sidebar label disables automatic title summaries for this agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Stable private-state identity, independent of renames or reused session names.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state_id: String,
    /// The project supplies the workspace and shared mounts.
    #[serde(default)]
    pub project: String,

    // Launch command.
    /// Empty selects `[defaults] agent` unless `cmd` overrides it.
    #[serde(default)]
    pub command: String,
    /// An explicit command line that overrides the preset command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    /// Extra shell-quoted arguments appended to the resolved command line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,

    // Sandbox additions, storage, and resource policy.
    /// Sandbox presets added to the command's presets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox: Vec<String>,
    /// Sandbox switches this agent turns on or off; an absent switch follows the global setting.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub allow: std::collections::BTreeMap<String, bool>,
    /// The SlopWorld app profile this agent uses; empty means `default`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// Give this agent a durable, private `/tmp` instead of the sandbox's per-run tmpfs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub persistent_tmp: bool,
    /// Explicit network policy; omitted values use the agent default.
    #[serde(default)]
    pub network: NetworkMode,
    /// DNS for this agent. `resolved` retains the daemon's current resolver at launch.
    #[serde(default)]
    pub dns: DnsConfig,
    /// This agent's final resource caps. An unset field means no configured cap.
    #[serde(default, skip_serializing_if = "Limits::is_empty")]
    pub limits: Limits,

    // Startup behavior.
    #[serde(default)]
    pub autostart: bool,
    /// After a fresh process reaches its first settled prompt, select its latest conversation.
    #[serde(default)]
    pub auto_resume: bool,
    /// Library Prompt resolved when a new process starts.
    #[serde(default)]
    pub initial_prompt: String,

    /// Spawning settings are independent of current CLI/API permissions.
    #[serde(default)]
    pub workers: super::WorkerPolicy,
    #[serde(default)]
    pub permissions: super::AgentPermissions,

    // Worker identity, set only by delegated-task creation.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent_id: String,
    /// Ordinary session creation clears worker metadata.
    #[serde(default, skip_serializing_if = "is_false")]
    pub worker: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub task_id: String,
    /// Per-run scoped daemon credential; never persisted or exposed in session views.
    #[serde(skip)]
    pub(crate) daemon_token: Option<String>,
}

/// Persistent host shell, restored independently of agent sessions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostTerminalCfg {
    /// Stable identity for the host-shell record; omitted from the client wire view.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    /// A fixed sidebar label. Empty means the terminal application's title is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub project: String,
    /// Last directory reported by tmux; preserves navigation across daemon restarts.
    #[serde(default)]
    pub path: String,
    /// Recreate the tmux shell when slopd starts after the machine has rebooted.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub autostart: bool,
}

impl Default for HostTerminalCfg {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            label: None,
            project: String::new(),
            path: String::new(),
            autostart: true,
        }
    }
}

impl Default for SessionCfg {
    fn default() -> Self {
        Self {
            worktree: String::new(),
            name: String::new(),
            label: None,
            state_id: crate::storage_id::draft_identity(),
            project: String::new(),
            command: String::new(),
            cmd: None,
            args: None,
            sandbox: Vec::new(),
            allow: Default::default(),
            profile: String::new(),
            persistent_tmp: false,
            network: NetworkMode::default(),
            dns: DnsConfig::default(),
            limits: Limits::default(),
            autostart: false,
            auto_resume: false,
            initial_prompt: String::new(),
            workers: super::WorkerPolicy::default(),
            permissions: super::AgentPermissions::default(),
            parent_id: String::new(),
            worker: false,
            parent: String::new(),
            task_id: String::new(),
            daemon_token: None,
        }
    }
}

impl std::fmt::Debug for SessionCfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionCfg")
            .field("worktree", &self.worktree)
            .field("name", &self.name)
            .field("label", &self.label)
            .field("state_id", &self.state_id)
            .field("project", &self.project)
            .field("command", &self.command)
            .field("cmd", &self.cmd)
            .field("args", &self.args)
            .field("sandbox", &self.sandbox)
            .field("persistent_tmp", &self.persistent_tmp)
            .field("network", &self.network)
            .field("dns", &self.dns)
            .field("limits", &self.limits)
            .field("autostart", &self.autostart)
            .field("auto_resume", &self.auto_resume)
            .field("worker", &self.worker)
            .field("parent", &self.parent)
            .field("task_id", &self.task_id)
            .field("daemon_token", &super::TOKEN_REDACTED)
            .finish()
    }
}
