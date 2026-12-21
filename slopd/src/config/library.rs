//! Library entries, supplied content, and catalog lookups.

use super::{Config, is_false};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryItemKind {
    #[default]
    Prompt,
    /// Handed to an interactive shell inside the project's sandbox.
    Shell,
    /// A command offered for the selected path in the Files sidebar.
    FileAction,
}

impl LibraryItemKind {
    pub(crate) const ALL: [Self; 3] = [Self::Prompt, Self::FileAction, Self::Shell];

    pub(crate) fn from_config_dir(directory: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.config_dir() == directory)
    }

    pub fn config_dir(self) -> &'static str {
        match self {
            Self::Prompt => "prompts",
            Self::Shell => "shell_scripts",
            Self::FileAction => "file_actions",
        }
    }
}

crate::wire_enum!(LibraryItemKind, {
    LibraryItemKind::Prompt => crate::shared::protocol::enums::library_kind::PROMPT,
    LibraryItemKind::Shell => crate::shared::protocol::enums::library_kind::SHELL,
    LibraryItemKind::FileAction => crate::shared::protocol::enums::library_kind::FA,
});

/// How a library item selects its project for each run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryItemLink {
    /// Use the configured project when an entry does not specify a link mode.
    #[default]
    Project,
    /// Create a temporary workspace, optionally based on the named project.
    Temp,
    /// Let the caller select the project for each run.
    Ask,
}

crate::wire_enum!(LibraryItemLink, {
    LibraryItemLink::Project => crate::shared::protocol::enums::library_link::PROJECT,
    LibraryItemLink::Temp => crate::shared::protocol::enums::library_link::TEMP,
    LibraryItemLink::Ask => crate::shared::protocol::enums::library_link::ASK,
});

/// What the Files sidebar does after a file action is selected. `Ask` is the default mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileActionMode {
    #[default]
    Ask,
    ShowResult,
    OpenTerminal,
    Nothing,
}

crate::wire_enum!(FileActionMode, {
    FileActionMode::Ask => crate::shared::protocol::enums::file_action_mode::ASK,
    FileActionMode::ShowResult => crate::shared::protocol::enums::file_action_mode::SHOW_RESULT,
    FileActionMode::OpenTerminal => crate::shared::protocol::enums::file_action_mode::OPEN_TERMINAL,
    FileActionMode::Nothing => crate::shared::protocol::enums::file_action_mode::NOTHING,
});

/// Reusable prompt, shell command, or file action.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibraryItemCfg {
    // Display identity and workspace selection.
    /// Button label, also used to derive a new session name.
    pub name: String,
    #[serde(default)]
    pub kind: LibraryItemKind,
    pub link: LibraryItemLink,
    /// Selected project, or the base project for a temporary workspace.
    #[serde(default)]
    pub project: String,

    // Content and execution target.
    /// Prompt text or a shell command line.
    #[serde(default)]
    pub text: String,
    /// Empty means `[defaults] agent` or `[defaults] shell`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Runnable entries explicitly choose host execution or a portable agent template.
    /// An entry without either selection cannot run.
    #[serde(default, skip_serializing_if = "is_false")]
    pub host: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent_template: String,

    // File-action behavior and catalog ownership.
    /// `ask` prompts for an action on each invocation.
    #[serde(default, skip_serializing_if = "is_file_action_mode_default")]
    pub mode: FileActionMode,
}

fn is_file_action_mode_default(mode: &FileActionMode) -> bool {
    *mode == FileActionMode::Ask
}

impl Config {
    pub fn library_item(&self, name: &str) -> Option<LibraryItemCfg> {
        self.library.iter().find(|s| s.name == name).cloned()
    }
}

pub(crate) fn check_library_item(cfg: &Config, sc: &LibraryItemCfg) -> Result<()> {
    if sc.name.trim().is_empty() {
        bail!("Enter a name for the library item.");
    }
    if sc.host && !sc.agent_template.trim().is_empty() {
        bail!(
            "Choose either Host or an agent template for library item {:?}.",
            sc.name
        );
    }
    if sc.kind == LibraryItemKind::FileAction {
        if sc
            .command
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            bail!("Enter a command for file action {:?}.", sc.name);
        }
        if !sc.text.trim().is_empty() {
            bail!("Remove text from file action {:?}.", sc.name);
        }
        return Ok(());
    }
    let reusable_prompt =
        sc.kind == LibraryItemKind::Prompt && !sc.host && sc.agent_template.trim().is_empty();
    if !reusable_prompt && sc.link == LibraryItemLink::Project && sc.project.trim().is_empty() {
        bail!("Choose a project for library item {:?}.", sc.name);
    }
    if !sc.project.trim().is_empty() && cfg.project(&sc.project).is_none() {
        bail!("Project {:?} does not exist.", sc.project);
    }
    if sc.text.trim().is_empty() {
        bail!("Enter text for library item {:?}.", sc.name);
    }
    Ok(())
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
