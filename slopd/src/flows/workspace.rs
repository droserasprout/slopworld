//! The live workspace checks of the check pipeline (`check::WorkspaceChecks`, stage
//! `workspace`): what a flow names must exist in the project now (agent templates, agents,
//! board columns by role or name, Library prompts). Only literal
//! arguments are checked; a name computed at run time is the executor's to refuse.
//!
//! Pure over a [`LiveWorkspace`] snapshot that `application::flows` reads from live
//! configuration before a check; the static rules are `engine::check`'s.

use std::collections::BTreeSet;

use serde_json::Value as Json;

use super::api::decl::{FlowDecl, TriggerSpec};
use super::engine::check::{
    CallSite, Diagnostic, FlowFacts, Range, Severity, Stage, WorkspaceChecks,
};
use super::events::ColumnRef;

/// What a flow may name, read from live configuration.
#[derive(Clone, Debug)]
pub(crate) struct LiveWorkspace {
    pub(crate) templates: BTreeSet<String>,
    /// Agent names.
    pub(crate) agents: BTreeSet<String>,
    /// The project board's columns; None when the project has no board (column names are not
    /// checked then).
    pub(crate) columns: Option<Vec<ColumnRef>>,
    /// Library prompts by name.
    pub(crate) prompts: BTreeSet<String>,
}

impl WorkspaceChecks for LiveWorkspace {
    fn check(&self, flow: &FlowFacts) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let declared_range = flow
            .calls
            .iter()
            .find(|site| site.callee == "flow" && site.path == flow.path)
            .map_or_else(Range::default, |site| site.range);
        if let Some(decl) = &flow.declaration {
            self.declaration(&flow.path, declared_range, decl, &mut out);
        }
        for site in &flow.calls {
            self.call(site, &mut out);
        }
        out
    }
}

impl LiveWorkspace {
    fn declaration(&self, path: &str, range: Range, decl: &FlowDecl, out: &mut Vec<Diagnostic>) {
        let mut push = |code: &str, message: String| {
            out.push(Diagnostic::new(
                Severity::Error,
                Stage::Workspace,
                code,
                path,
                range,
                message,
            ));
        };
        // Column filters of card event triggers.
        for trigger in &decl.triggers {
            let TriggerSpec::Event { kind, filter } = trigger else {
                continue;
            };
            if !kind.starts_with("card.") || kind == "card.assigned" {
                continue;
            }
            for key in ["to", "from", "column"] {
                if let Some(Json::String(column)) = filter.get(key)
                    && let Some(message) = self.unknown_column(column)
                {
                    push("unknown-column", format!("{kind}({key}=): {message}"));
                }
            }
        }
    }

    fn call(&self, site: &CallSite, out: &mut Vec<Diagnostic>) {
        let mut push = |code: &str, message: String| {
            out.push(Diagnostic::new(
                Severity::Error,
                Stage::Workspace,
                code,
                &site.path,
                site.range,
                message,
            ));
        };
        match site.callee.as_str() {
            "worker.spawn" => self.spawn(&mut push, site),
            "task.send" => self.agent(&mut push, "task.send", literal(site.keyword("to"))),
            "agent.get" | "agent.prompt" | "agent.stop" => {
                let name = literal(site.positional.first().or_else(|| {
                    site.keyword(if site.callee == "agent.get" {
                        "name"
                    } else {
                        "agent"
                    })
                }));
                self.agent(&mut push, &site.callee, name);
            }
            "prompt" => {
                let name = literal(site.positional.first().or_else(|| site.keyword("name")));
                if let Some(name) = name
                    && !self.prompts.contains(name)
                {
                    push(
                        "unknown-prompt",
                        format!("prompt: no Library prompt `{name}`"),
                    );
                }
            }
            "card.create" | "card.update" | "card.comment" | "card.check_add" | "card.link" => {
                self.card_column(&mut push, site);
            }
            "card.wait_column" => {
                let column = literal(site.positional.get(1).or_else(|| site.keyword("column")));
                if let Some(column) = column
                    && let Some(message) = self.unknown_column(column)
                {
                    push("unknown-column", format!("card.wait_column: {message}"));
                }
            }
            _ => {}
        }
    }

    /// `worker.spawn`: a known template.
    fn spawn(&self, push: &mut impl FnMut(&str, String), site: &CallSite) {
        let template = literal(site.keyword("template"));
        if let Some(template) = template
            && !self.templates.contains(template)
        {
            push(
                "unknown-template",
                format!("worker.spawn: no agent template `{template}`"),
            );
        }
    }

    /// Card writes: a known column.
    fn card_column(&self, push: &mut impl FnMut(&str, String), site: &CallSite) {
        let column = literal(site.keyword("column"));
        if let Some(column) = column
            && let Some(message) = self.unknown_column(column)
        {
            push("unknown-column", format!("{}: {message}", site.callee));
        }
    }

    fn agent(&self, push: &mut impl FnMut(&str, String), callee: &str, name: Option<&str>) {
        if let Some(name) = name
            && name != crate::tasks::HOST
            && !self.agents.contains(name)
        {
            push("unknown-agent", format!("{callee}: no agent `{name}`"));
        }
    }

    /// Why `column` names no column of the project board (a role or a name), if it does not.
    fn unknown_column(&self, column: &str) -> Option<String> {
        let columns = self.columns.as_ref()?;
        (!columns.iter().any(|known| known.matches(column))).then(|| {
            let known: Vec<String> = columns
                .iter()
                .map(|known| match &known.role {
                    Some(role) if !role.eq_ignore_ascii_case(&known.name) => {
                        format!("{} ({role})", known.name)
                    }
                    _ => known.name.clone(),
                })
                .collect();
            format!(
                "the project board has no column `{column}` (its columns: {})",
                known.join(", ")
            )
        })
    }
}

/// A literal string argument.
fn literal(value: Option<&Option<Json>>) -> Option<&str> {
    match value {
        Some(Some(Json::String(text))) => Some(text),
        _ => None,
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
