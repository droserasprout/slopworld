//! Daemon services, launch defaults, and host application settings.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default HTTP listener address.
pub const DEFAULT_BIND: &str = "127.0.0.1:7717";
/// Global usage polling interval before provider minimums.
pub const DEFAULT_USAGE_POLL_SECS: u64 = 120;
/// This computer's own Claude Code login. Usage never reads it: a saved value equal to it is no
/// override (`usage::accounts`).
pub const DEFAULT_CLAUDE_CREDENTIALS: &str = "~/.claude/.credentials.json";
/// This computer's own Codex login. Usage never reads it: a saved value equal to it is no
/// override (`usage::accounts`).
pub const DEFAULT_OPENAI_CREDENTIALS: &str = "~/.codex/auth.json";
#[derive(Clone, Serialize, Deserialize)]
pub struct Daemon {
    // Listener and authentication.
    pub bind: String,
    /// Required nonblank credential. API reads redact it; writing the sentinel preserves it.
    #[serde(default)]
    pub token: String,

    // Usage polling and provider credentials.
    /// Global poll interval, subject to each provider's minimum.
    #[serde(default = "default_usage_poll")]
    pub usage_poll_secs: u64,
    /// Usage settings for each window. An explicit `interval_secs` overrides only the global interval.
    /// Polling is disabled until individual rows are explicitly enabled.
    #[serde(default)]
    pub usage_items: BTreeMap<String, UsageItem>,
    /// Settings-file override for the Claude login usage reads; reread per request to pick
    /// up token rotation. Empty: every profile's login, the default profile's first; this
    /// computer's own login is never read (`usage/accounts.rs`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub claude_credentials: String,
    /// Settings-file override for the Codex login usage reads; see `claude_credentials`.
    /// Credential contents stay off the API.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub openai_credentials: String,

    /// Radio output preference. Empty device follows the selected backend.
    #[serde(default)]
    pub audio_output: AudioOutputSettings,

    // Agent briefing and delegated workers.
    /// Rules every agent's briefing prints.
    #[serde(default)]
    pub instructions: InstructionsCfg,
    /// Admission for task-owned workers.
    #[serde(default)]
    pub workers: WorkersCfg,

    /// Which agent and task events notify, and where they appear.
    #[serde(default)]
    pub notifications: NotificationSettings,
}

/// Default minimum working time before a finished turn notifies.
pub const DEFAULT_NOTIFY_MIN_WORK_SECS: u64 = 30;

/// Global notification policy. Clients apply local rules (focus, permission) on top.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSettings {
    /// An agent went idle after working at least `min_work_secs`.
    #[serde(default = "NotifyChannels::all")]
    pub turn_ended: NotifyChannels,
    /// An agent rang the terminal bell, usually to ask for input or permission.
    #[serde(default = "NotifyChannels::all")]
    pub needs_input: NotifyChannels,
    #[serde(default = "NotifyChannels::all")]
    pub task_done: NotifyChannels,
    #[serde(default = "NotifyChannels::all")]
    pub task_failed: NotifyChannels,
    /// An agent's process exited without a stop request.
    #[serde(default = "NotifyChannels::all")]
    pub session_died: NotifyChannels,
    /// A new decision waits in the Inbox.
    #[serde(default = "NotifyChannels::all")]
    pub decision: NotifyChannels,
    /// A flow told the user something (`notify.host`).
    #[serde(default = "NotifyChannels::all")]
    pub flow_notice: NotifyChannels,
    /// A flow's run failed, unless a live run started it.
    #[serde(default = "NotifyChannels::all")]
    pub flow_failed: NotifyChannels,
    /// Shorter turns end silently.
    #[serde(default = "default_notify_min_work_secs")]
    pub min_work_secs: u64,
}

fn default_notify_min_work_secs() -> u64 {
    DEFAULT_NOTIFY_MIN_WORK_SECS
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            turn_ended: NotifyChannels::all(),
            needs_input: NotifyChannels::all(),
            task_done: NotifyChannels::all(),
            task_failed: NotifyChannels::all(),
            session_died: NotifyChannels::all(),
            decision: NotifyChannels::all(),
            flow_notice: NotifyChannels::all(),
            flow_failed: NotifyChannels::all(),
            min_work_secs: DEFAULT_NOTIFY_MIN_WORK_SECS,
        }
    }
}

/// Where one event appears. Both off disables the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyChannels {
    /// A toast in the workspace, plus the sidebar badge for events that persist.
    #[serde(default = "enabled")]
    pub in_app: bool,
    /// A system notification from the most recently focused client.
    #[serde(default = "enabled")]
    pub os: bool,
}

fn enabled() -> bool {
    true
}

impl NotifyChannels {
    fn all() -> Self {
        Self {
            in_app: true,
            os: true,
        }
    }

    pub fn any(self) -> bool {
        self.in_app || self.os
    }
}

/// Admission for task-owned workers (`application/worker_queue.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkersCfg {
    /// Most busy workers across the daemon; 0 means no limit. A worker is busy while it
    /// runs with its task open and is not waiting on a worker it spawned. Spawns beyond the
    /// cap wait in a queue and start, oldest first, when a slot frees.
    #[serde(default)]
    pub max_running: u32,
}

/// The editable rules of the agent briefing (`application/briefing.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionsCfg {
    #[serde(default)]
    pub worktrees: InstructionBlock,
    #[serde(default)]
    pub delegation: InstructionBlock,
    #[serde(default)]
    pub board: InstructionBlock,
    #[serde(default)]
    pub finishing: InstructionBlock,
    #[serde(default)]
    pub asking: InstructionBlock,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionBlock {
    /// Off prints nothing for this rule.
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// Blank uses the built-in text (`shared/briefing.rs`), which follows updates.
    #[serde(default)]
    pub text: String,
}

impl Default for InstructionBlock {
    fn default() -> Self {
        Self {
            enabled: true,
            text: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageItem {
    /// Whether this individual usage window should be fetched and displayed.
    #[serde(default)]
    pub poll: bool,
    /// None inherits the global interval; provider minimums still apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_secs: Option<u64>,
}

/// Largest accepted usage poll interval, matching the settings client's limit.
pub(crate) const MAX_USAGE_POLL_SECS: u64 = (1 << 31) - 1;

fn default_usage_poll() -> u64 {
    DEFAULT_USAGE_POLL_SECS
}

impl Daemon {
    /// The Claude login a usage poll reads. Usage fills the override with each account's
    /// profile login (`usage::accounts`), so the default here is only a placeholder.
    pub(crate) fn claude_credentials_path(&self) -> std::path::PathBuf {
        credentials_path(&self.claude_credentials, DEFAULT_CLAUDE_CREDENTIALS)
    }

    /// The Codex login a usage poll reads; see [`Self::claude_credentials_path`].
    pub(crate) fn openai_credentials_path(&self) -> std::path::PathBuf {
        credentials_path(&self.openai_credentials, DEFAULT_OPENAI_CREDENTIALS)
    }
}

fn credentials_path(configured: &str, host: &str) -> std::path::PathBuf {
    let configured = configured.trim();
    super::expand(if configured.is_empty() {
        host
    } else {
        configured
    })
    .into()
}

impl Default for Daemon {
    fn default() -> Self {
        Self {
            bind: DEFAULT_BIND.into(),
            token: String::new(),
            usage_poll_secs: default_usage_poll(),
            usage_items: BTreeMap::new(),
            claude_credentials: String::new(),
            openai_credentials: String::new(),
            instructions: InstructionsCfg::default(),
            workers: WorkersCfg::default(),
            audio_output: AudioOutputSettings::default(),
            notifications: NotificationSettings::default(),
        }
    }
}

/// Fallback agent and shell presets used when a launch omits them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Defaults {
    /// The default command preset for agents without an explicit command.
    pub agent: String,
    /// The shell agents should advertise to tools that run commands inside the sandbox.
    #[serde(default = "default_agent_shell")]
    pub agent_shell: String,
    /// Default shell preset for shell errands.
    #[serde(default = "default_shell")]
    pub shell: String,
    /// Sandbox switches turned on or off for every agent; an absent switch is off.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub allow: std::collections::BTreeMap<String, bool>,
}

pub(crate) fn default_agent() -> String {
    "claude".into()
}

fn default_agent_shell() -> String {
    "bash".into()
}

fn default_shell() -> String {
    "bash".into()
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            agent: default_agent(),
            agent_shell: default_agent_shell(),
            shell: default_shell(),
            allow: Default::default(),
        }
    }
}

impl std::fmt::Debug for Daemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Daemon")
            .field("bind", &self.bind)
            .field("token", &super::TOKEN_REDACTED)
            .field("usage_poll_secs", &self.usage_poll_secs)
            .field("usage_items", &self.usage_items)
            .field("claude_credentials", &self.claude_credentials)
            .field("openai_credentials", &self.openai_credentials)
            .field("audio_output", &self.audio_output)
            .field("instructions", &self.instructions)
            .field("workers", &self.workers)
            .field("notifications", &self.notifications)
            .finish()
    }
}

/// Machine-local radio routing. Explicit devices fall back through the backend policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioOutputSettings {
    #[serde(default)]
    pub backend: AudioBackend,
    #[serde(default)]
    pub device: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioBackend {
    #[default]
    Auto,
    Pulse,
    Default,
}
