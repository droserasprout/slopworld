//! The live workspace checks of the check pipeline (`check::WorkspaceChecks`, stage
//! `workspace`): what a flow names must exist in the project now (agent templates, agents,
//! board columns by role or name, Library prompts), and its owner must hold every permission
//! the flow uses (board read of the project's board for card reads and column waits, board
//! write for card writes, the worker policy for `worker.spawn`,
//! `worktrees` and `land` for worktree calls, `host_commands` for the commands `host.run` is
//! limited to). Only literal arguments are checked; a name computed at run time is the
//! executor's to refuse.
//!
//! Pure over a [`LiveWorkspace`] snapshot that `application::flows` reads from live
//! configuration before a check; the static rules are `engine::check`'s.

use std::collections::BTreeSet;

use serde_json::Value as Json;

use super::access::Grant;
use super::api::decl::{FlowDecl, TriggerSpec};
use super::engine::check::{
    CallSite, Diagnostic, FlowFacts, Range, Severity, Stage, WorkspaceChecks,
};
use super::events::ColumnRef;
use crate::config::BoardAccess;

/// What a flow may name and its owner may do, read from live configuration.
#[derive(Clone, Debug)]
pub(crate) struct LiveWorkspace {
    /// The flow's project ID: its board is the one card calls reach.
    pub(crate) project: String,
    pub(crate) templates: BTreeSet<String>,
    /// Agent names.
    pub(crate) agents: BTreeSet<String>,
    /// The project board's columns; None when the project has no board (column names are not
    /// checked then).
    pub(crate) columns: Option<Vec<ColumnRef>>,
    /// Library prompts by name.
    pub(crate) prompts: BTreeSet<String>,
    pub(crate) owner: Owner,
}

/// The flow's owner as the checks see it.
#[derive(Clone, Debug)]
pub(crate) enum Owner {
    /// `label` is `host` or the agent's name.
    Present { label: String, grant: Grant },
    /// The owner agent no longer exists.
    Gone { name: String },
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
        match &self.owner {
            Owner::Gone { name } => push(
                "owner-gone",
                format!("the flow's owner {name} no longer exists; save the flow to make it yours"),
            ),
            Owner::Present { label, grant } => {
                let missing = grant.missing_commands(&decl.limits);
                if !missing.is_empty() {
                    push(
                        "owner-permission",
                        format!(
                            "{label} may not run host commands {}: limits(host_commands=) must be within the owner's host_commands",
                            missing.join(", ")
                        ),
                    );
                }
            }
        }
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
        let method = site.callee.rsplit('.').next().unwrap_or(&site.callee);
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
                self.card_write(&mut push, site);
            }
            "card.get" => self.card_read(&mut push, site),
            "card.wait_column" => {
                self.card_read(&mut push, site);
                let column = literal(site.positional.get(1).or_else(|| site.keyword("column")));
                if let Some(column) = column
                    && let Some(message) = self.unknown_column(column)
                {
                    push("unknown-column", format!("card.wait_column: {message}"));
                }
            }
            "worktree.create" | "worktree.remove" | "checks.run" => {
                self.owner_may(
                    &mut push,
                    &site.callee,
                    |grant| grant.permissions.worktrees,
                    "worktrees",
                );
            }
            // `host.run`'s commands: declared (`engine::check`) and within the owner's grant
            // (the declaration's check above).
            // Worktree handle methods: `wt.rebase(...)`, `wt.land()`.
            _ if method == "rebase" && site.callee.contains('.') => {
                self.owner_may(
                    &mut push,
                    &site.callee,
                    |grant| grant.permissions.worktrees,
                    "worktrees",
                );
            }
            _ if method == "land" && site.callee.contains('.') => {
                self.owner_may(
                    &mut push,
                    &site.callee,
                    |grant| grant.permissions.worktrees && grant.permissions.land,
                    "worktrees and land",
                );
            }
            _ => {}
        }
    }

    /// `worker.spawn`: a known template, within the owner's worker policy.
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
        self.owner_may(
            push,
            "worker.spawn",
            |grant| match template {
                Some(template) => grant.workers.allows(template),
                None => grant.workers.enabled,
            },
            "spawning workers with this template (its worker policy)",
        );
    }

    /// Card reads: board read access to the project's board, as the executor requires.
    fn card_read(&self, push: &mut impl FnMut(&str, String), site: &CallSite) {
        self.owner_may(
            push,
            &site.callee,
            |grant| {
                grant.permissions.board_access >= BoardAccess::Read
                    && grant
                        .permissions
                        .sees_board(&self.project, Some(&self.project))
            },
            "read access to the project board",
        );
    }

    /// Card writes: board write access, and a known column.
    fn card_write(&self, push: &mut impl FnMut(&str, String), site: &CallSite) {
        self.owner_may(
            push,
            &site.callee,
            |grant| {
                grant.permissions.board_access >= BoardAccess::Write
                    && grant.permissions.own_project_board
            },
            "board write access",
        );
        let column = literal(site.keyword("column"));
        if let Some(column) = column
            && let Some(message) = self.unknown_column(column)
        {
            push("unknown-column", format!("{}: {message}", site.callee));
        }
    }

    /// Reports when the owner (present) lacks what `granted` asks for.
    fn owner_may(
        &self,
        push: &mut impl FnMut(&str, String),
        callee: &str,
        granted: impl Fn(&Grant) -> bool,
        what: &str,
    ) {
        if let Owner::Present { label, grant } = &self.owner
            && !granted(grant)
        {
            push(
                "owner-permission",
                format!("{callee}: the flow's owner {label} lacks {what}"),
            );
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
