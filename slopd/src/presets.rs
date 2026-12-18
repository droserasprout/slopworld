//! Preset model and catalog snapshots. `presets/edit.rs` owns mutation transactions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

/// The two top-level preset collections exposed by the HTTP API and stored in config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetKind {
    SandboxPresets,
    AppPresets,
}

impl PresetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SandboxPresets => "sandbox_presets",
            Self::AppPresets => "app_presets",
        }
    }
}

impl fmt::Display for PresetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PresetKind {
    type Err = String;

    fn from_str(kind: &str) -> Result<Self, Self::Err> {
        match kind {
            "sandbox_presets" => Ok(Self::SandboxPresets),
            "app_presets" => Ok(Self::AppPresets),
            _ => Err(format!("unknown preset kind: {kind}")),
        }
    }
}

/// Display severity for explicitly declared access. This is not an authorization policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningLevel {
    #[default]
    None,
    Sensitive,
    HostControl,
}

/// Access rules for a sandbox. The host is visible and writable by default; presets hide,
/// protect or re-expose paths, and the narrowest path wins. Missing paths create no rule.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxPreset {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Presets that this preset requires. Resolve them before this preset to supply its dependencies.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Paths the sandbox cannot see: directories become empty, files read as empty.
    #[serde(default)]
    pub hide: Vec<String>,
    /// Visible, read-only paths: protects host files, or exposes them under a hidden path.
    #[serde(default)]
    pub ro: Vec<String>,
    /// Visible, writable paths: exposes them under a hidden or read-only path.
    /// Include sockets here because bus communication requires write access.
    #[serde(default)]
    pub rw: Vec<String>,
    /// Older files' `cache` list, applied as `rw`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache: Vec<String>,
    /// Device nodes that need `--dev-bind` to remain accessible with the `--dev` tmpfs.
    #[serde(default)]
    pub dev: Vec<String>,
    /// Private copies for each session, such as Claude settings and MCP files.
    /// Agent writes to these copies do not change host state. See `sandbox::private_binds`.
    #[serde(default)]
    pub private: Vec<String>,
    /// Home paths an app keeps its configuration in. Each agent gets them from its chosen
    /// SlopWorld profile instead of the host (`profiles`), so agents never change the host's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile: Vec<String>,
    /// Paths to copy into a new `private` directory.
    /// The daemon copies top-level files, such as credentials, automatically.
    /// This list selects subdirectories or individual files.
    #[serde(default)]
    pub seed: Vec<String>,
    /// Paths to exclude from `seed` and private top-level files.
    /// Use this list to exclude large or temporary data, such as `~/.pi/agent` transcripts.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Host-owned regular files to bind read-write inside private state.
    /// Shared directories could expose hooks or MCP configuration.
    /// Sharing these files permits changes to host data, but does not permit host execution.
    #[serde(default)]
    pub shared: Vec<String>,
    /// Explain the access declared by `warning_level` or generated host-control capabilities.
    #[serde(default)]
    pub escapes: String,
    #[serde(default)]
    pub warning_level: WarningLevel,
    /// Host environment variables the sandbox does not inherit. `*` matches any run of
    /// characters, so `*_TOKEN` hides every token variable.
    #[serde(default)]
    pub hide_env: Vec<String>,
    /// Host environment variables to inherit again after an earlier preset hid them, with
    /// the same patterns. Every other host variable is inherited already.
    #[serde(default)]
    pub env: Vec<String>,
    /// Literal environment values for the sandbox.
    /// Apply these after forwarded variables so preset values take precedence over the slopd environment.
    #[serde(default)]
    pub setenv: BTreeMap<String, String>,
    /// Bind slopd's private tmux socket into the sandbox's same-UID socket directory. This
    /// is deliberately opt-in: the socket is a live control channel to host terminals.
    #[serde(default)]
    pub tmux: bool,
    /// Bind native and sidecar config.toml and endpoints/local.toml read-only for diagnostics. Ordinary
    /// path lists still cannot reach either secret-bearing file.
    #[serde(default)]
    pub daemon_config: bool,
}

impl SandboxPreset {
    /// Generated host-control capabilities cannot be downgraded by descriptive metadata.
    /// Clients apply this floor themselves (`presetWarnings.ts`); the tests pin the rule here.
    #[cfg(test)]
    pub fn warning_level(&self) -> WarningLevel {
        if self.tmux || self.daemon_config {
            WarningLevel::HostControl
        } else {
            self.warning_level
        }
    }
}

/// Whether a command is an agent CLI or an interactive shell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    #[default]
    Agent,
    Shell,
}

/// The session command and its sandbox presets.
/// For example, the Claude Code preset supplies `~/.claude` to its sandbox.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandPreset {
    pub name: String,
    pub kind: CommandKind,
    #[serde(default)]
    pub description: String,
    pub cmd: String,
    #[serde(default)]
    pub sandbox: Vec<String>,
    /// Flag that receives the merged `settings` of enabled features as one JSON value.
    /// Required when a feature carries settings: CLIs such as Claude Code keep only
    /// the last occurrence of the flag, so features cannot each append their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings_flag: Option<String>,
    /// Optional launch tuning, applied in order. The catalog entry keeps the bare
    /// command line; `Table::command` returns the flattened launch definition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<CommandFeature>,
}

/// One toggle of an app's launch tuning. Enabled features append `args` to the
/// command line and contribute `settings` to the app's merged settings flag.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommandFeature {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    /// A JSON object as text, in the CLI's own settings format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
}

fn enabled_by_default() -> bool {
    true
}

/// A concrete preset selected for a domain operation. Keeping the variants typed means the
/// sandbox validator never has to recover a schema from JSON.
#[derive(Debug, Clone)]
pub enum PresetDefinition {
    Sandbox(Box<SandboxPreset>),
    Command(Box<CommandPreset>),
}

#[derive(Debug, Clone, Copy)]
pub enum PresetDefinitionRef<'a> {
    Sandbox(&'a SandboxPreset),
    Command(&'a CommandPreset),
}

impl PresetDefinition {
    fn rename(&mut self, name: String) {
        match self {
            Self::Sandbox(preset) => preset.name = name,
            Self::Command(preset) => preset.name = name,
        }
    }
}

/// Each file defines the sandbox and command presets for one application.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetFile {
    #[serde(default)]
    sandbox: Vec<SandboxPreset>,
    #[serde(default)]
    command: Vec<CommandPreset>,
}

/// Compile built-in presets into the binary to keep their versions consistent after deployment.
const BUILTIN: &[(&str, &str)] = &[
    ("global", include_str!("../presets/global.toml")),
    ("hide-ssh", include_str!("../presets/hide-ssh.toml")),
    ("hide-gpg", include_str!("../presets/hide-gpg.toml")),
    ("hide-secrets", include_str!("../presets/hide-secrets.toml")),
    ("hide-cloud", include_str!("../presets/hide-cloud.toml")),
    ("hide-forges", include_str!("../presets/hide-forges.toml")),
    ("hide-agents", include_str!("../presets/hide-agents.toml")),
    (
        "hide-browsers",
        include_str!("../presets/hide-browsers.toml"),
    ),
    ("hide-sockets", include_str!("../presets/hide-sockets.toml")),
    (
        "protect-startup",
        include_str!("../presets/protect-startup.toml"),
    ),
    ("ssh", include_str!("../presets/ssh.toml")),
    ("containers", include_str!("../presets/containers.toml")),
    ("desktop", include_str!("../presets/desktop.toml")),
    ("x11", include_str!("../presets/x11.toml")),
    (
        "slopworld-control",
        include_str!("../presets/slopworld-control.toml"),
    ),
    ("gpg", include_str!("../presets/gpg.toml")),
    ("forges", include_str!("../presets/forges.toml")),
    ("cloud", include_str!("../presets/cloud.toml")),
    ("wayland", include_str!("../presets/wayland.toml")),
    ("audio", include_str!("../presets/audio.toml")),
    ("devices", include_str!("../presets/devices.toml")),
    ("claude", include_str!("../presets/claude.toml")),
    ("codex", include_str!("../presets/codex.toml")),
    ("opencode", include_str!("../presets/opencode.toml")),
    ("pi", include_str!("../presets/pi.toml")),
];

#[derive(Debug, Clone, Default)]
pub struct Table {
    pub sandbox: Vec<SandboxPreset>,
    pub commands: Vec<CommandPreset>,
}

/// Where an effective definition came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetSource {
    System,
    User,
    Override,
    Unknown,
}

impl PresetSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Override => "override",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_presence(has_builtin: bool, has_user: bool) -> Self {
        match (has_builtin, has_user) {
            (true, true) => Self::Override,
            (true, false) => Self::System,
            (false, true) => Self::User,
            (false, false) => Self::Unknown,
        }
    }
}

impl Table {
    /// The root directory for user presets. Built-in presets remain compiled into the daemon.
    /// Each file under `sandbox_presets/` or `app_presets/` contains one user definition.
    pub fn dir() -> PathBuf {
        crate::paths::config_root()
    }

    pub fn dir_for(kind: PresetKind) -> PathBuf {
        Self::dir().join(kind.as_str())
    }

    pub fn stamp() -> Option<std::time::SystemTime> {
        [PresetKind::SandboxPresets, PresetKind::AppPresets]
            .into_iter()
            .filter_map(|kind| crate::paths::dir_stamp(&Self::dir_for(kind)))
            .max()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::dir())
    }

    /// Startup keeps every valid definition, but drops a user sandbox definition that
    /// closes a `requires` cycle: the built-in of that name comes back, or nothing.
    fn load_from(root: &Path) -> Self {
        let builtins = Self::builtins();
        let mut users = Self::default();
        users.merge_user_dirs(root);
        let user_sandbox = users.sandbox.iter().map(|p| p.name.clone()).collect();
        let mut t = builtins.clone();
        t.merge(PresetFile {
            sandbox: users.sandbox,
            command: users.commands,
        });
        t.drop_user_requires_cycles(&builtins, user_sandbox);
        t
    }

    /// Break every `requires` cycle by reverting one user definition on it. Each pass
    /// reverts a different user definition, so the loop ends.
    fn drop_user_requires_cycles(&mut self, builtins: &Self, mut users: BTreeSet<String>) {
        while let Some(cycle) = self.requires_cycle() {
            let Some(name) = cycle.iter().find(|name| users.contains(*name)).cloned() else {
                tracing::error!(
                    "built-in sandbox presets form a requires cycle: {}",
                    cycle.join(" -> ")
                );
                return;
            };
            users.remove(&name);
            tracing::warn!(
                "ignoring user sandbox preset {name:?}: requires cycle {}",
                cycle.join(" -> ")
            );
            match builtins.sandbox(&name) {
                Some(builtin) => self.merge(PresetFile {
                    sandbox: vec![builtin.clone()],
                    command: Vec::new(),
                }),
                None => self.sandbox.retain(|preset| preset.name != name),
            }
        }
    }

    /// The first `requires` cycle among sandbox presets, as a path that ends where it
    /// starts. Missing requirements are not cycles; preset validation reports them.
    pub fn requires_cycle(&self) -> Option<Vec<String>> {
        fn visit<'a>(
            table: &'a Table,
            name: &'a str,
            path: &mut Vec<&'a str>,
            done: &mut BTreeSet<&'a str>,
        ) -> Option<Vec<String>> {
            if let Some(start) = path.iter().position(|seen| *seen == name) {
                let mut cycle: Vec<String> = path
                    .iter()
                    .skip(start)
                    .map(|seen| seen.to_string())
                    .collect();
                cycle.push(name.to_string());
                return Some(cycle);
            }
            if done.contains(name) {
                return None;
            }
            let preset = table.sandbox(name)?;
            path.push(name);
            for required in &preset.requires {
                if let Some(cycle) = visit(table, required, path, done) {
                    return Some(cycle);
                }
            }
            path.pop();
            done.insert(name);
            None
        }
        let mut done = BTreeSet::new();
        self.sandbox
            .iter()
            .find_map(|preset| visit(self, &preset.name, &mut Vec::new(), &mut done))
    }

    fn try_load_from(dir: &Path) -> anyhow::Result<Self> {
        let mut t = Self::builtins();
        t.read_user_dir(
            PresetKind::SandboxPresets,
            &dir.join("sandbox_presets"),
            true,
        )?;
        t.read_user_dir(PresetKind::AppPresets, &dir.join("app_presets"), true)?;
        if let Some(cycle) = t.requires_cycle() {
            anyhow::bail!(
                "sandbox presets form a requires cycle: {}",
                cycle.join(" -> ")
            );
        }
        Ok(t)
    }

    /// The compiled table without user files.
    /// The settings page distinguishes system presets, user presets, and user overrides.
    /// This table lets clients identify each source without examining filenames.
    pub fn builtins() -> Self {
        let mut t = Self::default();
        for (name, text) in BUILTIN {
            let parsed = toml::from_str::<PresetFile>(text)
                .map_err(anyhow::Error::from)
                .and_then(|file| {
                    for command in &file.command {
                        command.validate_features()?;
                    }
                    Ok(file)
                });
            match parsed {
                Ok(f) => t.merge(f),
                Err(e) => tracing::error!("builtin preset {name} is invalid: {e}"),
            }
        }
        t
    }

    /// Only the files in the user directory, for the API's source labels and for editing.
    pub fn users() -> Self {
        let mut t = Self::default();
        t.merge_user_dirs(&Self::dir());
        t
    }

    fn merge_user_dirs(&mut self, root: &Path) {
        for kind in [PresetKind::SandboxPresets, PresetKind::AppPresets] {
            drop(self.read_user_dir(kind, &root.join(kind.as_str()), false));
        }
    }

    /// Startup keeps valid definitions; reload and mutations reject partial catalogs.
    fn read_user_dir(&mut self, kind: PresetKind, dir: &Path, strict: bool) -> anyhow::Result<()> {
        let paths = crate::paths::read_sorted_dir(dir, |error| {
            if strict {
                return Err(error);
            }
            tracing::warn!("reading {}: {error}", dir.display());
            Ok(())
        })
        .map_err(|error| anyhow::anyhow!("reading {}: {error}", dir.display()))?;
        for path in paths
            .into_iter()
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        {
            let result = std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|text| self.parse_user_definition(kind, &path, &text));
            if let Err(error) = result {
                let error = error.context(format!("definition {}", path.display()));
                if strict {
                    return Err(error);
                }
                tracing::warn!("reading {error:#}");
            }
        }
        Ok(())
    }

    fn parse_user_definition(
        &mut self,
        kind: PresetKind,
        path: &Path,
        text: &str,
    ) -> anyhow::Result<()> {
        let file_name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        match kind {
            PresetKind::SandboxPresets => {
                // Sandbox presets carry literal `setenv` values.
                let preset: SandboxPreset = crate::shared::secret_toml::from_str(text)?;
                valid_name(&preset.name)?;
                if file_name != preset.name {
                    anyhow::bail!("file name does not match sandbox name {:?}", preset.name);
                }
                self.merge(PresetFile {
                    sandbox: vec![preset],
                    command: Vec::new(),
                });
            }
            PresetKind::AppPresets => {
                let preset: CommandPreset = crate::shared::secret_toml::from_str(text)?;
                valid_name(&preset.name)?;
                preset.validate_features()?;
                if file_name != preset.name {
                    anyhow::bail!("file name does not match app name {:?}", preset.name);
                }
                self.merge(PresetFile {
                    sandbox: Vec::new(),
                    command: vec![preset],
                });
            }
        }
        if file_name.is_empty() {
            anyhow::bail!("definition file has no name");
        }
        Ok(())
    }

    /// Replace entries with matching names in place.
    /// For example, a user file named `claude` replaces the built-in entry so the GUI shows only one entry.
    fn merge(&mut self, f: PresetFile) {
        for p in f.sandbox {
            match self.sandbox.iter_mut().find(|x| x.name == p.name) {
                Some(slot) => *slot = p,
                None => self.sandbox.push(p),
            }
        }
        for c in f.command {
            match self.commands.iter_mut().find(|x| x.name == c.name) {
                Some(slot) => *slot = c,
                None => self.commands.push(c),
            }
        }
    }

    pub fn sandbox(&self, name: &str) -> Option<&SandboxPreset> {
        self.sandbox.iter().find(|p| p.name == name)
    }

    /// The stored app definition with its features, as files and editors see it.
    pub fn app(&self, name: &str) -> Option<&CommandPreset> {
        self.commands.iter().find(|c| c.name == name)
    }

    /// Resolve a launchable command: the app with its enabled features flattened
    /// into the command line.
    pub fn command(&self, name: &str) -> Option<std::borrow::Cow<'_, CommandPreset>> {
        self.command_for_launch(name, true)
    }

    /// The shared-memory feature requires the sandbox's per-project profile mount.
    pub(crate) fn command_for_launch(
        &self,
        name: &str,
        shared_memory: bool,
    ) -> Option<std::borrow::Cow<'_, CommandPreset>> {
        use std::borrow::Cow;
        let app = self.app(name)?;
        if app.features.is_empty() {
            return Some(Cow::Borrowed(app));
        }
        let mut app = Cow::Borrowed(app);
        if name == "claude" && !shared_memory {
            app.to_mut()
                .features
                .retain(|feature| feature.name != "shared-memory");
        }
        // Catalog admission validated the features; a failure here means the
        // definition bypassed it, and launching half of its tuning would be worse.
        match app.flattened() {
            Ok(flat) => Some(Cow::Owned(flat)),
            Err(error) => {
                tracing::error!("app preset {name} has invalid features: {error}");
                None
            }
        }
    }

    pub fn definition(&self, kind: PresetKind, name: &str) -> Option<PresetDefinitionRef<'_>> {
        match kind {
            PresetKind::SandboxPresets => self.sandbox(name).map(PresetDefinitionRef::Sandbox),
            PresetKind::AppPresets => self.app(name).map(PresetDefinitionRef::Command),
        }
    }

    pub fn contains(&self, kind: PresetKind, name: &str) -> bool {
        self.definition(kind, name).is_some()
    }

    pub fn source(&self, kind: PresetKind, name: &str, users: &Self) -> PresetSource {
        PresetSource::from_presence(self.contains(kind, name), users.contains(kind, name))
    }
}

mod edit;
mod features;
use edit::valid_name;
pub use edit::{PresetError, copy_builtin, delete_user, validate_and_save};
#[cfg(test)]
use edit::{check_delete, copy_definition, save_definition_in};

static TABLE: OnceLock<RwLock<Arc<Table>>> = OnceLock::new();

fn cell() -> &'static RwLock<Arc<Table>> {
    TABLE.get_or_init(|| RwLock::new(Arc::new(Table::load())))
}

/// Keep a shared reference to this table during the call.
/// This preserves the table if presets reload while a caller builds command arguments.
pub fn table() -> Arc<Table> {
    cell()
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

pub fn reload() -> bool {
    let fresh = match Table::try_load_from(&Table::dir()) {
        Ok(table) => Arc::new(table),
        Err(e) => {
            tracing::warn!("presets changed on disk but are not reloadable: {e:#}");
            return false;
        }
    };
    *cell().write().unwrap_or_else(|error| error.into_inner()) = fresh;
    true
}

#[cfg(test)]
#[path = "presets_tests.rs"]
mod tests;
