//! Personal agent templates.
//!
//! Store templates separately from `config.toml`. A template contains portable settings for agent creation
//! and names its presets; agents resolve them from the live catalog at every start.
//! Later changes to a template do not change agents already created from it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

mod persistence;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::config::{DnsConfig, Limits, NetworkMode, SessionCfg};

// JSON readers in clients use double-precision numbers. Serialization and parsing must preserve token values exactly.
const MAX_VERSION: u64 = (1 << 53) - 1;

/// The daemon-owned personal template store. Each template is a TOML file in the committed generation, with the
/// monotonic version cursor kept separately in `.index.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentTemplateStore {
    /// A cursor for the entire store keeps versions unique after deletion, recreation, and daemon restarts.
    /// Store it beside the definitions. Deriving it from the current list could reuse versions after deletion.
    #[serde(default = "first_version")]
    pub(crate) next_version: u64,
    #[serde(default, rename = "template")]
    pub(crate) templates: Vec<AgentTemplate>,
}

impl Default for AgentTemplateStore {
    fn default() -> Self {
        Self {
            next_version: first_version(),
            templates: Vec::new(),
        }
    }
}

/// One standalone agent template. It contains reusable agent behavior, not a link to the agent
/// or project it may have been captured from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentTemplate {
    pub(crate) name: String,
    /// A version number that the daemon increases for each edit.
    /// Each edit receives a new value to prevent an outdated editor from overwriting a later definition.
    #[serde(default)]
    pub(crate) version: u64,
    #[serde(default)]
    pub(crate) description: String,
    pub(crate) defaults: AgentTemplateDefaults,
}

/// Explicit allowlist of reusable session behavior. Names, identity, hierarchy, credentials,
/// mounts tied to another project, and runtime state are intentionally absent.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentTemplateDefaults {
    #[serde(default)]
    pub(crate) workers: crate::config::WorkerPolicy,
    #[serde(default)]
    pub permissions: crate::config::AgentPermissions,
    /// The command preset's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) command: Option<String>,
    /// Raw command override, retaining any selected preset configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cmd: Option<String>,
    /// Extra shell-quoted arguments copied into agents and workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) args: Option<String>,
    /// Sandbox presets added to the command's presets.
    #[serde(default)]
    pub(crate) sandbox: Vec<String>,
    /// Sandbox switches agents made from this template turn on or off; an absent switch follows
    /// the global setting. Workers ignore them and take their parent's switches instead.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) allow: std::collections::BTreeMap<String, bool>,
    /// The SlopWorld app profile; absent means the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) profile: Option<String>,
    #[serde(default)]
    pub(crate) persistent_tmp: Option<bool>,
    #[serde(default)]
    pub(crate) network: Option<NetworkMode>,
    #[serde(default)]
    pub(crate) dns: Option<DnsConfig>,
    #[serde(default)]
    pub(crate) limits: Limits,
    #[serde(default)]
    pub(crate) autostart: Option<bool>,
    #[serde(default)]
    pub(crate) auto_resume: Option<bool>,
    #[serde(default)]
    pub(crate) initial_prompt: String,
}

fn first_version() -> u64 {
    1
}

#[derive(Debug)]
pub(crate) enum AgentTemplateError {
    Missing(String),
    Conflict {
        name: String,
        expected: u64,
        actual: u64,
    },
    Exists(String),
}

impl fmt::Display for AgentTemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "no such agent template: {name}"),
            Self::Conflict {
                name,
                expected,
                actual,
            } => write!(
                f,
                "agent template {name} changed (expected version {expected}, stored version {actual})"
            ),
            Self::Exists(name) => write!(f, "agent template {name} already exists"),
        }
    }
}

impl std::error::Error for AgentTemplateError {}

impl AgentTemplateStore {
    pub(crate) fn path_for(config_path: &Path) -> PathBuf {
        config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("agent_templates")
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let mut names = HashSet::new();
        let mut versions = HashSet::new();
        for template in &self.templates {
            if template.version == 0 {
                bail!("agent template {} has no version", template.name);
            }
            if !versions.insert(template.version) {
                bail!(
                    "Agent template version {} appears more than once.",
                    template.version
                );
            }
            validate_template_name(&template.name)?;
            if !names.insert(template.name.clone()) {
                bail!("Agent template {:?} appears more than once.", template.name);
            }
            validate_definition(template)?;
        }
        Ok(())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&AgentTemplate> {
        self.templates.iter().find(|template| template.name == name)
    }

    pub(crate) fn create(&mut self, mut template: AgentTemplate) -> Result<AgentTemplate> {
        if self.get(&template.name).is_some() {
            return Err(AgentTemplateError::Exists(template.name).into());
        }
        template.version = self.allocate_version()?;
        validate_template_name(&template.name)?;
        validate_definition(&template)?;
        self.templates.push(template.clone());
        self.templates.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(template)
    }

    pub(crate) fn replace(
        &mut self,
        old_name: &str,
        expected_version: u64,
        mut template: AgentTemplate,
    ) -> Result<AgentTemplate> {
        let index = self
            .templates
            .iter()
            .position(|existing| existing.name == old_name)
            .ok_or_else(|| AgentTemplateError::Missing(old_name.to_string()))?;
        let actual = self
            .templates
            .get(index)
            .ok_or_else(|| AgentTemplateError::Missing(old_name.to_string()))?
            .version;
        if actual != expected_version {
            return Err(AgentTemplateError::Conflict {
                name: old_name.to_string(),
                expected: expected_version,
                actual,
            }
            .into());
        }
        if template.name != old_name && self.get(&template.name).is_some() {
            return Err(AgentTemplateError::Exists(template.name).into());
        }
        template.version = self.allocate_version()?;
        validate_template_name(&template.name)?;
        validate_definition(&template)?;
        let target = self
            .templates
            .get_mut(index)
            .ok_or_else(|| AgentTemplateError::Missing(old_name.to_string()))?;
        *target = template.clone();
        self.templates.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(template)
    }

    pub(crate) fn remove(&mut self, name: &str, expected_version: u64) -> Result<()> {
        let Some(template) = self.get(name) else {
            return Err(AgentTemplateError::Missing(name.to_string()).into());
        };
        if template.version != expected_version {
            return Err(AgentTemplateError::Conflict {
                name: name.to_string(),
                expected: expected_version,
                actual: template.version,
            }
            .into());
        }
        self.templates.retain(|template| template.name != name);
        Ok(())
    }

    fn normalize_versions(&mut self) -> Result<()> {
        let mut next = self.next_version.max(first_version());
        for template in &self.templates {
            if template.version > MAX_VERSION {
                bail!("agent template {} has an exhausted version", template.name);
            }
            next = next.max(template.version.saturating_add(1));
        }
        for template in &mut self.templates {
            if template.version == 0 {
                template.version = next;
                next = next
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("agent template version exhausted"))?;
            }
        }
        self.next_version = next;
        Ok(())
    }

    fn allocate_version(&mut self) -> Result<u64> {
        let version = self.next_version;
        if version > MAX_VERSION {
            bail!("agent template version exhausted");
        }
        self.next_version = version + 1;
        Ok(version)
    }
}

impl AgentTemplate {
    /// Capture the source agent's portable settings. Project-owned mounts and all project
    /// runtime defaults are intentionally excluded.
    #[cfg(test)]
    pub(crate) fn from_session(
        name: String,
        description: String,
        source: &SessionCfg,
    ) -> Result<Self> {
        Self::capture(name, description, source)
    }

    pub(crate) fn capture(name: String, description: String, source: &SessionCfg) -> Result<Self> {
        let command = source.command.trim();
        let command = if command.is_empty() {
            None
        } else {
            if crate::presets::table().command(command).is_none()
                && !crate::sandbox::is_shell_command(command)
            {
                bail!("command preset {command:?} is unavailable");
            }
            Some(command.to_string())
        };
        let template = Self {
            name,
            version: 0,
            description,
            defaults: AgentTemplateDefaults {
                workers: source.workers.clone(),
                permissions: source.permissions.clone(),
                command,
                cmd: source.cmd.clone(),
                args: source.args.clone(),
                sandbox: source.sandbox.clone(),
                allow: source.allow.clone(),
                profile: (!source.profile.trim().is_empty()).then(|| source.profile.clone()),
                persistent_tmp: Some(source.persistent_tmp),
                network: Some(source.network),
                dns: Some(source.dns.clone()),
                limits: source.limits,
                autostart: Some(source.autostart),
                auto_resume: Some(source.auto_resume),
                initial_prompt: source.initial_prompt.clone(),
            },
        };
        validate_definition(&template)?;
        Ok(template)
    }

    pub(crate) fn instantiate(&self, name: String, project: String) -> SessionCfg {
        let defaults = &self.defaults;
        let baseline = SessionCfg::default();
        SessionCfg {
            name,
            project,
            workers: defaults.workers.clone(),
            permissions: defaults.permissions.clone(),
            initial_prompt: defaults.initial_prompt.clone(),
            command: defaults.command.clone().unwrap_or_default(),
            cmd: defaults.cmd.clone(),
            args: defaults.args.clone(),
            sandbox: defaults.sandbox.clone(),
            allow: defaults.allow.clone(),
            profile: defaults.profile.clone().unwrap_or_default(),
            persistent_tmp: defaults.persistent_tmp.unwrap_or(baseline.persistent_tmp),
            network: defaults.network.unwrap_or(baseline.network),
            dns: defaults.dns.clone().unwrap_or(baseline.dns),
            limits: defaults.limits,
            autostart: defaults.autostart.unwrap_or(baseline.autostart),
            auto_resume: defaults.auto_resume.unwrap_or(baseline.auto_resume),
            ..baseline
        }
    }

    /// Apply the form's portable fields. Exclude identity, label, state, hierarchy, and project mount fields.
    pub(crate) fn apply_overrides(&self, session: &mut SessionCfg, overrides: &SessionCfg) {
        session.workers = overrides.workers.clone();
        session.permissions.clone_from(&overrides.permissions);
        session.command.clone_from(&overrides.command);
        session.cmd.clone_from(&overrides.cmd);
        session.args.clone_from(&overrides.args);
        session.sandbox.clone_from(&overrides.sandbox);
        session.allow.clone_from(&overrides.allow);
        session.profile.clone_from(&overrides.profile);
        session.persistent_tmp = overrides.persistent_tmp;
        session.worktree.clone_from(&overrides.worktree);
        session.network = overrides.network;
        session.dns = overrides.dns.clone();
        session.limits = overrides.limits;
        session.autostart = overrides.autostart;
        session.auto_resume = overrides.auto_resume;
        session.initial_prompt.clone_from(&overrides.initial_prompt);
    }
}

fn validate_template_name(name: &str) -> Result<()> {
    if name.trim().is_empty() {
        bail!("agent template name must not be empty");
    }
    if name.chars().any(|c| {
        c.is_whitespace() || c == ':' || c == '.' || c == '/' || c == '\\' || c.is_control()
    }) {
        bail!("agent template name must be free of whitespace, ':', '.', or path separators");
    }
    Ok(())
}

/// Structure only: preset names resolve when an agent starts, so a template naming a
/// preset that is missing today still loads.
pub(crate) fn validate_definition(template: &AgentTemplate) -> Result<()> {
    validate_template_name(&template.name)?;
    if let Some(command) = &template.defaults.command
        && command.trim().is_empty()
    {
        bail!(
            "agent template {} has an empty command preset name",
            template.name
        );
    }
    if let Some(id) = template
        .defaults
        .allow
        .keys()
        .find(|id| crate::config::switches::switch(id).is_none())
    {
        bail!(
            "agent template {} names an unknown sandbox switch {id:?}",
            template.name
        );
    }
    if let Some(profile) = &template.defaults.profile {
        crate::profiles::check_name(profile)
            .with_context(|| format!("agent template {} profile {profile:?}", template.name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
