//! Library prompt lookup and contextual composition shared by manual and automated input.

use crate::config::Config;
use anyhow::{Result, anyhow};

mod template;

pub(crate) struct PromptVars<'a> {
    pub(crate) agent: &'a str,
    pub(crate) project: &'a str,
    pub(crate) directory: &'a str,
    pub(crate) command: &'a str,
}

impl<'a> PromptVars<'a> {
    fn resolve(&self, key: &str) -> Option<&'a str> {
        match key {
            "agent" => Some(self.agent),
            "project" => Some(self.project),
            "directory" => Some(self.directory),
            "command" => Some(self.command),
            _ => None,
        }
    }
}

/// Unknown placeholders are left in place.
pub(crate) fn render_prompt(text: &str, vars: &PromptVars) -> String {
    template::render(text, |key| vars.resolve(key))
}

/// A flow's `prompt(name, **vars)` (SW-693): its variables by name; unknown placeholders
/// are left in place, as in every prompt.
pub(crate) fn render_vars(text: &str, vars: &std::collections::BTreeMap<String, String>) -> String {
    template::render(text, |key| vars.get(key).map(String::as_str))
}

/// Compose a selected prompt from the caller's resolved session/project snapshot.
pub(crate) fn prepare_prompt(
    cfg: &Config,
    s: &crate::config::SessionCfg,
    p: &crate::config::ProjectCfg,
    prompt: &str,
) -> Result<String> {
    let b = cfg
        .library_item(prompt)
        .filter(|b| b.kind == crate::config::LibraryItemKind::Prompt)
        .ok_or_else(|| anyhow!("no such prompt: {prompt}"))?;
    let command = cfg.command_of(s);
    let directory = crate::config::expand(&p.dir);
    let vars = PromptVars {
        agent: &s.name,
        project: &p.name,
        directory: &directory,
        command: &command,
    };
    Ok(render_prompt(&b.text, &vars))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
