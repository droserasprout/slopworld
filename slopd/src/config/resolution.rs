//! Effective launch settings and editor previews, resolved from the live preset catalog.
//! Resolution does not prepare private state or start processes.
use super::{Config, DnsConfig, Limits, NetworkMode, ProjectCfg, SessionCfg, default_agent};
use serde_json::{Value, json};

/// Execution precedence shared by launch and editor labels. Preset policy selection
/// remains independent: an explicit command keeps the selected preset's sandbox.
enum CommandSelection<'a> {
    Explicit(&'a str),
    Selected,
    Default,
}

impl CommandSelection<'_> {
    fn source(&self) -> &'static str {
        match self {
            Self::Explicit(_) => "agent command line",
            Self::Selected => "selected command preset",
            Self::Default => "daemon default",
        }
    }
}

impl SessionCfg {
    fn command_selection(&self) -> CommandSelection<'_> {
        if let Some(command) = self.cmd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            CommandSelection::Explicit(command)
        } else if !self.command.trim().is_empty() {
            CommandSelection::Selected
        } else {
            CommandSelection::Default
        }
    }
}

impl Config {
    // Shared launch and preview resolvers.

    /// Agent-owned policy; the project argument keeps resolver signatures consistent.
    pub fn network_of(&self, s: &SessionCfg, _p: &ProjectCfg) -> NetworkMode {
        s.network
    }

    pub fn dns_of(&self, s: &SessionCfg, _p: &ProjectCfg) -> DnsConfig {
        s.dns.clone()
    }

    /// Resource limits are final agent settings. They do not provide an isolation boundary.
    pub fn limits_of(&self, s: &SessionCfg, _p: &ProjectCfg) -> Limits {
        s.limits
    }

    /// Resolve the command preset; a standalone command line inherits no preset mounts.
    pub fn command_name(&self, s: &SessionCfg) -> String {
        let own = s.command.trim();
        if !own.is_empty() {
            return own.to_string();
        }
        if s.cmd
            .as_deref()
            .map(str::trim)
            .is_some_and(|c| !c.is_empty())
        {
            return String::new();
        }
        match self.defaults.agent.trim() {
            "" => default_agent(),
            a => a.to_string(),
        }
    }

    /// Return the command to execute: the explicit command line or the command preset.
    /// Append the agent's shell-quoted arguments after resolving the base command.
    /// A shell's name (`bash`) resolves through the login shell list. A missing
    /// preset gives an empty command, which `start` rejects.
    /// Reads `/etc/shells` for a shell choice: under a state lock, use [`Self::command_in`].
    pub fn command_of(&self, s: &SessionCfg) -> String {
        self.command_with_shell(s, preset_cmd, crate::shells::command)
    }

    /// Resolve the command with the features supported by this launch's mounts.
    pub(crate) fn command_for_launch(&self, s: &SessionCfg, shared_memory: bool) -> String {
        self.command_with_shell(
            s,
            |name| {
                crate::presets::table()
                    .command_for_launch(name, shared_memory)
                    .map(|preset| preset.cmd.clone())
            },
            crate::shells::command,
        )
    }

    /// [`Self::command_of`] against a shell catalog snapshot taken before the caller's locks.
    pub(crate) fn command_in(&self, s: &SessionCfg, shells: &crate::shells::Catalog) -> String {
        self.command_with(s, preset_cmd, shells)
    }

    /// [`Self::command_in`] with the caller resolving an app preset's name to its
    /// launch command line, so a list of sessions can flatten each app once.
    pub(crate) fn command_with(
        &self,
        s: &SessionCfg,
        preset_cmd: impl FnOnce(&str) -> Option<String>,
        shells: &crate::shells::Catalog,
    ) -> String {
        self.command_with_shell(s, preset_cmd, |name| shells.command(name))
    }

    fn command_with_shell(
        &self,
        s: &SessionCfg,
        preset_cmd: impl FnOnce(&str) -> Option<String>,
        shell_path: impl FnOnce(&str) -> Option<String>,
    ) -> String {
        let command = match s.command_selection() {
            CommandSelection::Explicit(command) => command.to_string(),
            CommandSelection::Selected | CommandSelection::Default => {
                let name = self.command_name(s);
                preset_cmd(&name)
                    .or_else(|| shell_path(&name).map(|path| crate::sandbox::shell_quote(&path)))
                    .unwrap_or_default()
            }
        };
        // Arguments cannot turn an unavailable preset into a standalone command.
        match s
            .args
            .as_deref()
            .map(str::trim)
            .filter(|args| !args.is_empty())
        {
            Some(args) if !command.trim().is_empty() => format!("{command} {args}"),
            _ => command,
        }
    }

    /// Whether the agent runs an interactive shell rather than an agent app: a shell
    /// command preset, a shell by name, or a command line whose program is a shell
    /// (`bash -l`), as follow-ups judge it. Text typed into a shell runs as commands, so
    /// prompts are never delivered to one.
    pub fn runs_shell(&self, s: &SessionCfg) -> bool {
        self.runs_shell_with(s, crate::shells::runs)
    }

    /// [`Self::runs_shell`] against a shell catalog snapshot taken before the caller's locks.
    pub(crate) fn runs_shell_in(&self, s: &SessionCfg, shells: &crate::shells::Catalog) -> bool {
        self.runs_shell_with(s, |name| shells.runs(name))
    }

    fn runs_shell_with(&self, s: &SessionCfg, runs: impl Fn(&str) -> bool) -> bool {
        match s.command_selection() {
            CommandSelection::Explicit(command) => {
                command.split_whitespace().next().is_some_and(runs)
            }
            CommandSelection::Selected | CommandSelection::Default => {
                let name = self.command_name(s);
                match crate::presets::table().command(&name) {
                    Some(preset) => preset.kind == crate::presets::CommandKind::Shell,
                    None => runs(&name),
                }
            }
        }
    }

    /// Whether the agent's own token carries administrative authority: its SlopWorld control
    /// switch is on now. Never for a worker, whichever template or default turned it on: its
    /// task credential must remain its only daemon access.
    pub(crate) fn controls(&self, s: &SessionCfg) -> bool {
        use super::switches::{CONTROL, allowed};
        !s.worker && allowed(CONTROL, &self.defaults.allow, &s.allow)
    }

    /// What the agent may do now: its saved permissions, or everything with SlopWorld control.
    pub(crate) fn acting_permissions(&self, s: &SessionCfg) -> super::AgentPermissions {
        if self.controls(s) {
            super::AgentPermissions::full()
        } else {
            s.permissions.clone()
        }
    }

    /// Resolve global, command, then agent presets, deduplicated with dependencies first.
    pub fn sandbox_of(&self, s: &SessionCfg, _p: &ProjectCfg) -> Vec<String> {
        self.sandbox_in(s, &crate::presets::table())
    }

    /// [`Self::sandbox_of`] against a given catalog.
    pub(crate) fn sandbox_in(&self, s: &SessionCfg, t: &crate::presets::Table) -> Vec<String> {
        let command_sandbox = t
            .command(&self.command_name(s))
            .map(|c| c.sandbox.clone())
            .unwrap_or_default();
        let switches = super::switches::switch_presets(&self.defaults.allow, &s.allow);
        let owned = super::switches::switch_owned(t);
        // Global and the switches may apply switch-owned presets; app and agent lists may not.
        let asked = std::iter::once(("global".to_string(), false))
            .chain(switches.into_iter().map(|name| (name.to_string(), false)))
            .chain(command_sandbox.into_iter().map(|name| (name, true)))
            .chain(s.sandbox.iter().map(|name| (name.clone(), true)));

        fn add(
            name: &str,
            table: &crate::presets::Table,
            owned: Option<&std::collections::BTreeSet<String>>,
            out: &mut Vec<String>,
            visiting: &mut Vec<String>,
        ) {
            if out.iter().any(|seen| seen == name) {
                return;
            }
            if owned.is_some_and(|owned| owned.contains(name)) {
                tracing::warn!(
                    "ignoring sandbox preset {name:?}: only its sandbox switch applies it"
                );
                return;
            }
            if visiting.iter().any(|seen| seen == name) {
                tracing::warn!(
                    "sandbox preset dependency cycle at {name:?}, ignoring its back-edge"
                );
                return;
            }
            visiting.push(name.to_string());
            if let Some(preset) = table.sandbox(name) {
                for required in &preset.requires {
                    add(required, table, owned, out, visiting);
                }
            }
            visiting.pop();
            if !out.iter().any(|seen| seen == name) {
                out.push(name.to_string());
            }
        }

        let mut names = Vec::new();
        for (name, restricted) in asked {
            add(
                &name,
                t,
                restricted.then_some(&owned),
                &mut names,
                &mut Vec::new(),
            );
        }
        names
    }

    // Editor projection of the resolved settings.

    pub(crate) fn settings_preview(
        &self,
        s: &SessionCfg,
        p: &ProjectCfg,
        recipe: bool,
    ) -> anyhow::Result<Value> {
        let mut fields = Vec::new();
        self.append_basic_preview_fields(s, p, recipe, &mut fields);
        let table = crate::presets::table();
        let effective = crate::sandbox::presets_for(self, s, p, &table)?;
        self.append_sandbox_contribution_field(s, p, &table, &mut fields);
        Self::append_startup_and_mount_fields(s, p, &mut fields);
        Self::append_preset_detail_fields(&effective, &mut fields);
        Ok(json!({
            "title": if recipe { "Template recipe" } else { "Effective settings for next start" },
            "subtitle": if recipe { "Portable agent settings. The destination project applies project mounts.".to_string() } else { format!("Project: {} — {}", p.name, p.dir) },
            "notes": ["This is saved or draft configuration. It does not describe a running process. The daemon checks mount existence and protected paths at launch."],
            "fields": fields
        }))
    }

    fn append_basic_preview_fields(
        &self,
        s: &SessionCfg,
        p: &ProjectCfg,
        recipe: bool,
        fields: &mut Vec<Value>,
    ) {
        let command = self.command_of(s);
        let command = if command.is_empty() {
            "Unavailable command preset. Choose an installed command.".into()
        } else {
            command
        };
        let selection = s.command_selection();
        let command_source = selection.source();
        Self::preview_field(
            fields,
            "Command",
            vec![
                if recipe && matches!(selection, CommandSelection::Default) {
                    match s
                        .args
                        .as_deref()
                        .map(str::trim)
                        .filter(|args| !args.is_empty())
                    {
                        Some(args) => format!(
                            "Use destination daemon's default command; append arguments: {args}"
                        ),
                        None => "Use destination daemon's default command".into(),
                    }
                } else {
                    format!("{command} — {command_source}")
                },
            ],
        );
        let network = self.network_of(s, p);
        let network_name = match network {
            NetworkMode::None => crate::shared::protocol::enums::network_mode::NONE,
            NetworkMode::Private => crate::shared::protocol::enums::network_mode::PRIVATE,
            NetworkMode::Host => crate::shared::protocol::enums::network_mode::HOST,
        };
        Self::preview_field(
            fields,
            "Network",
            vec![format!("{network_name} — agent setting")],
        );
        let dns = self.dns_of(s, p);
        let dns_label = match &dns {
            DnsConfig::Resolved => "System resolver".into(),
            DnsConfig::Servers { servers } => servers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        };
        Self::preview_field(fields, "DNS", vec![format!("{dns_label} — agent setting")]);
        let limits = self.limits_of(s, p);
        let mut caps = Vec::new();
        for (label, effective) in [
            ("Memory (MiB)", limits.memory_mb),
            ("Processes", limits.pids),
            ("Open files", limits.nofile),
            ("CPU (%)", limits.cpu_pct),
        ] {
            caps.push(format!(
                "{label}: {} — agent setting",
                effective
                    .map(|v| v.to_string())
                    .unwrap_or("no configured cap".into())
            ));
        }
        Self::preview_field(fields, "Resource limits", caps);
    }

    fn append_sandbox_contribution_field(
        &self,
        s: &SessionCfg,
        p: &ProjectCfg,
        table: &crate::presets::Table,
        fields: &mut Vec<Value>,
    ) {
        let command_presets = table
            .command(&self.command_name(s))
            .map(|c| c.sandbox.clone())
            .unwrap_or_default();
        let switched = super::switches::switch_presets(&self.defaults.allow, &s.allow);
        let mut selections = Vec::new();
        for name in self.sandbox_of(s, p) {
            let mut owners = Vec::new();
            if name == "global" {
                owners.push("global");
            }
            if switched.contains(&name.as_str()) {
                owners.push("switch");
            }
            if command_presets.contains(&name) {
                owners.push("command");
            }
            if s.sandbox.contains(&name) {
                owners.push("agent");
            }
            if owners.is_empty() {
                owners.push("dependency");
            }
            selections.push(format!("{name} — {}", owners.join(" + ")));
        }
        let owned = super::switches::switch_owned(table);
        for name in command_presets.iter().chain(&s.sandbox) {
            if owned.contains(name) {
                selections.push(format!(
                    "{name} — ignored: only its sandbox switch applies it"
                ));
            }
        }
        Self::preview_field(fields, "Sandbox contributions", selections);
        let mut allowed = Vec::new();
        for switch in super::switches::SWITCHES {
            if super::switches::allowed(switch.id, &self.defaults.allow, &s.allow) {
                let from = if s.allow.contains_key(switch.id) {
                    "agent"
                } else {
                    "global"
                };
                allowed.push(format!("{} — {from}", switch.label));
            }
        }
        if allowed.is_empty() {
            allowed.push("Nothing: every switch is off".into());
        }
        Self::preview_field(fields, "Allowed", allowed);
    }

    fn append_startup_and_mount_fields(s: &SessionCfg, p: &ProjectCfg, fields: &mut Vec<Value>) {
        Self::preview_field(
            fields,
            "Startup and session behavior",
            vec![
                format!("Start with daemon: {}", s.autostart),
                format!("Auto-resume: {}", s.auto_resume),
                format!("Persistent /tmp: {}", s.persistent_tmp),
                "Library prompts are inserted manually from the terminal context menu".into(),
            ],
        );
        Self::preview_field(
            fields,
            "Project mounts (next start)",
            if p.mounts.is_empty() {
                vec!["none".into()]
            } else {
                p.mounts
                    .iter()
                    .map(|mount| {
                        let mode = match mount.mode {
                            super::MountMode::Ro => "read-only",
                            super::MountMode::Rw => "read-write",
                            super::MountMode::Cache => "shared cache",
                            super::MountMode::Hide => return format!("{} — hidden", mount.to),
                        };
                        format!("{} → {} — {mode}", mount.from, mount.to)
                    })
                    .collect()
            },
        );
    }

    fn append_preset_detail_fields(
        effective: &[&crate::presets::SandboxPreset],
        fields: &mut Vec<Value>,
    ) {
        for (label, pick) in [
            (
                "Hidden paths",
                (|v: &crate::presets::SandboxPreset| &v.hide)
                    as fn(&crate::presets::SandboxPreset) -> &Vec<String>,
            ),
            ("Read-only paths", |v: &crate::presets::SandboxPreset| &v.ro),
            ("Writable paths", |v: &crate::presets::SandboxPreset| &v.rw),
            (
                "Requested device binds",
                |v: &crate::presets::SandboxPreset| &v.dev,
            ),
            ("Seed paths", |v: &crate::presets::SandboxPreset| &v.seed),
            ("Excluded paths", |v: &crate::presets::SandboxPreset| {
                &v.skip
            }),
            ("Shared files", |v: &crate::presets::SandboxPreset| {
                &v.shared
            }),
            ("Private paths", |v: &crate::presets::SandboxPreset| {
                &v.private
            }),
            ("Hidden environment", |v: &crate::presets::SandboxPreset| {
                &v.hide_env
            }),
            (
                "Re-exposed environment",
                |v: &crate::presets::SandboxPreset| &v.env,
            ),
        ] {
            let mut values = Vec::new();
            for preset in effective {
                for value in pick(preset) {
                    if !values.contains(value) {
                        values.push(value.clone());
                    }
                }
            }
            Self::preview_field(fields, label, values);
        }
        let mut environment = std::collections::BTreeMap::new();
        for preset in effective {
            environment.extend(preset.setenv.clone());
        }
        Self::preview_field(
            fields,
            "Set environment (final)",
            environment
                .into_iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect(),
        );
    }

    fn preview_field(fields: &mut Vec<Value>, label: &str, values: Vec<String>) {
        fields.push(json!({"label": label, "values": Value::from(values)}));
    }
}

/// An app preset's launch command line from the current catalog.
fn preset_cmd(name: &str) -> Option<String> {
    crate::presets::table()
        .command(name)
        .map(|preset| preset.cmd.clone())
}

#[cfg(test)]
#[path = "resolution_tests.rs"]
mod tests;
