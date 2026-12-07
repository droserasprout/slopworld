//! Daemon services, launch defaults, and host application settings.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default HTTP listener address.
pub const DEFAULT_BIND: &str = "127.0.0.1:7717";
/// Global usage polling interval before provider minimums.
pub const DEFAULT_USAGE_POLL_SECS: u64 = 120;
/// This computer's own Claude Code login; usage falls back to it.
pub const DEFAULT_CLAUDE_CREDENTIALS: &str = "~/.claude/.credentials.json";
/// This computer's own Codex login; usage falls back to it.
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
    /// up token rotation. Empty: the default profile's login, else this computer's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub claude_credentials: String,
    /// Reread this key file per request; empty selects `OPENROUTER_API_KEY`.
    #[serde(default)]
    pub openrouter_key_file: String,
    /// Settings-file override for the Codex login usage reads; see `claude_credentials`.
    /// Credential contents stay off the API.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub openai_credentials: String,

    /// Radio output preference. Empty device follows the selected backend.
    #[serde(default)]
    pub audio_output: AudioOutputSettings,

    // Delegated workers.
    /// Instructions delivered to newly spawned workers.
    #[serde(default)]
    pub instructions: InstructionsCfg,
}

/// Settings for the prompt delivered to a new task worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstructionsCfg {
    /// Prompt submitted to a newly spawned task worker before it retrieves its mailbox task.
    #[serde(default = "default_worker_prompt")]
    pub worker_prompt: String,
}

/// Initial instructions for delegated task workers.
pub const DEFAULT_WORKER_PROMPT: &str = "You are a SlopWorld worker. Run `slopctl task show` once, then `slopctl task accept`. Use `slopctl task progress` while working and conclude with `slopctl task finish` or `slopctl task fail`. Do not search the task list or poll task status.";

fn default_worker_prompt() -> String {
    DEFAULT_WORKER_PROMPT.into()
}

impl Default for InstructionsCfg {
    fn default() -> Self {
        Self {
            worker_prompt: default_worker_prompt(),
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
    /// The Claude login to read usage with: an override, else the default profile's
    /// (the login agents use), else this computer's own.
    pub(crate) fn claude_credentials_path(&self) -> std::path::PathBuf {
        credentials_path(
            &self.claude_credentials,
            DEFAULT_CLAUDE_CREDENTIALS,
            "claude",
        )
    }

    /// The Codex login to read usage with; see [`Self::claude_credentials_path`].
    pub(crate) fn openai_credentials_path(&self) -> std::path::PathBuf {
        credentials_path(
            &self.openai_credentials,
            DEFAULT_OPENAI_CREDENTIALS,
            "codex",
        )
    }
}

fn credentials_path(configured: &str, host: &str, app: &str) -> std::path::PathBuf {
    // Settings saved before profiles spell the host default out; it is no override.
    let configured = configured.trim();
    if !configured.is_empty() && configured != host {
        return super::expand(configured).into();
    }
    crate::profiles::default_credentials(app)
        .filter(|profile| profile.exists())
        .unwrap_or_else(|| super::expand(host).into())
}

impl Default for Daemon {
    fn default() -> Self {
        Self {
            bind: DEFAULT_BIND.into(),
            token: String::new(),
            usage_poll_secs: default_usage_poll(),
            usage_items: BTreeMap::new(),
            claude_credentials: String::new(),
            openrouter_key_file: String::new(),
            openai_credentials: String::new(),
            instructions: InstructionsCfg::default(),
            audio_output: AudioOutputSettings::default(),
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
            .field("openrouter_key_file", &self.openrouter_key_file)
            .field("openai_credentials", &self.openai_credentials)
            .field("audio_output", &self.audio_output)
            .field("instructions", &self.instructions)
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
