//! Remote execution requests and dispatch. Command modules may own reusable Clap
//! argument schemas; `cli` owns the command tree, help, and task ID resolution.

mod agent;
mod board;
mod board_resolve;
mod board_text;
pub(crate) use board::BoardArgs;
mod check;
mod codex_commands;
pub(crate) use check::CheckArgs;
mod common;
mod config;
mod decision;
pub(crate) use decision::DecisionArgs;
mod diagnostics;
mod doctor;
mod flow;
pub(crate) use flow::FlowArgs;
mod flow_inputs;
mod flow_text;
mod prime;
mod project;
mod task;
mod templates;
mod usage;
mod web;
mod worker;
mod worktree;

use super::http::{Endpoint, StatusScope};

pub(crate) use agent::AgentAction;
#[cfg(test)]
pub(crate) use agent::run_agent_create;
pub(crate) use config::ConfigArgs;
pub(crate) use project::ProjectArgs;
pub(crate) use task::task_id_from_env;
pub(crate) use task::{
    InboxFilter, ResultSpec, TaskDirection, TaskRef, UpdateAction, parse_field, task_list_path,
};
#[cfg(test)]
pub(crate) use task::{task_is_terminal, wait_for_task, wait_state};
pub(crate) use web::WebCommand;
pub(crate) use worker::SpawnArgs;
#[cfg(test)]
pub(crate) use worker::run_spawn;
pub(crate) use worktree::WorktreeArgs;

/// A failed command and the exit status it ends with: 1, unless a command documents another
/// (`decision wait`: 1 withdrawn, 2 timed out; `task wait`: 3 stalled).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Exit {
    pub(crate) status: u8,
    pub(crate) message: String,
}

impl From<String> for Exit {
    fn from(message: String) -> Self {
        Self { status: 1, message }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RemoteCommand {
    Config(config::ConfigArgs),
    Flow(flow::FlowArgs),
    Decision(decision::DecisionArgs),
    Worktree(worktree::WorktreeArgs),
    Check(check::CheckArgs),
    Web(WebCommand),
    Delegate {
        card: Option<String>,
        to: String,
        body: String,
        /// Declared structured result fields.
        result: Vec<task::ResultSpec>,
    },
    Spawn(SpawnArgs),
    WorkerQueue,
    Usage,
    Templates {
        project: Option<String>,
    },
    TemplateShow {
        name: String,
        project: Option<String>,
    },
    AgentAction(AgentAction),
    Project(ProjectArgs),
    Board(BoardArgs),
    AgentCreate {
        name: String,
        project: String,
        template: String,
        start: bool,
    },
    Inbox {
        filter: InboxFilter,
    },
    Task {
        id: TaskRef,
    },
    Wait {
        id: String,
    },
    Update {
        action: UpdateAction,
        id: TaskRef,
        note: Option<String>,
        /// Why a finish skips the project's finish gate.
        skip_checks: Option<String>,
        /// A finish's structured result values (`--field NAME=VALUE`).
        fields: Vec<(String, String)>,
    },
    Followup {
        id: String,
        body: String,
    },
    Cancel {
        id: String,
    },
    Remove {
        id: String,
    },
    Prune {
        all: bool,
    },
    Peers,
    Status {
        check: bool,
    },
    Doctor,
    WorkerPrompt {
        task: Option<String>,
    },
    WorkerHook {
        task: Option<String>,
    },
    Prime {
        task: Option<String>,
    },
    SandboxInspect {
        name: String,
    },
}

impl RemoteCommand {
    /// Run the command; the error carries its exit status.
    pub(crate) fn execute(
        self,
        endpoint: &Endpoint,
        session: &str,
        json_output: bool,
    ) -> Result<(), Exit> {
        let result = match self {
            Self::Decision(args) => decision::run(endpoint, session, json_output, args),
            Self::Wait { id } => task::run_wait(endpoint, session, json_output, &id),
            command => command
                .run(endpoint, session, json_output)
                .map_err(Exit::from),
        };
        // Refusals quote daemon text, which can carry agents' words: keep its controls
        // from reaching the terminal.
        result.map_err(|exit| Exit {
            status: exit.status,
            message: super::format::terminal_safe(&exit.message),
        })
    }

    /// Run the command; any failure exits 1.
    pub(crate) fn run(
        self,
        endpoint: &Endpoint,
        session: &str,
        json_output: bool,
    ) -> Result<(), String> {
        match self {
            // These have exit statuses of their own.
            command @ (Self::Decision(_) | Self::Wait { .. }) => command
                .execute(endpoint, session, json_output)
                .map_err(|exit| exit.message),
            Self::Flow(args) => flow::run(endpoint, session, json_output, args),
            Self::Config(args) => config::run(endpoint, session, json_output, args),
            Self::Worktree(args) => worktree::run(endpoint, session, json_output, args),
            Self::Check(args) => check::run(endpoint, session, json_output, args),
            Self::Web(command) => command.run(endpoint, session, json_output),
            Self::Delegate {
                to,
                body,
                card,
                result,
            } => task::run_delegate(
                endpoint,
                session,
                json_output,
                &to,
                &body,
                card.as_deref(),
                &result,
            ),
            Self::Spawn(args) => worker::run_spawn(endpoint, session, json_output, &args),
            Self::WorkerQueue => worker::run_queue(endpoint, session, json_output),
            Self::Usage => usage::run(endpoint, session, json_output),
            Self::Templates { project } => {
                templates::run_templates(endpoint, session, json_output, project.as_deref())
            }
            Self::TemplateShow { name, project } => templates::run_template_show(
                endpoint,
                session,
                json_output,
                &name,
                project.as_deref(),
            ),
            Self::AgentAction(action) => action.run(endpoint, session, json_output),
            Self::Project(args) => project::run(endpoint, session, json_output, args),
            Self::Board(args) => board::run(endpoint, session, json_output, args),
            Self::AgentCreate {
                name,
                project,
                template,
                start,
            } => agent::run_agent_create(
                endpoint,
                session,
                json_output,
                &name,
                &project,
                &template,
                start,
            ),
            Self::Inbox { filter } => task::run_inbox(endpoint, session, json_output, &filter),
            Self::Task { id } => {
                let id = id.resolve(endpoint, session)?;
                task::run_task(endpoint, session, json_output, &id)
            }
            Self::Update {
                action,
                id,
                note,
                skip_checks,
                fields,
            } => {
                let id = id.resolve(endpoint, session)?;
                let report = task::UpdateReport {
                    note: note.as_deref(),
                    skip_checks: skip_checks.as_deref(),
                    fields: &fields,
                };
                task::run_update(endpoint, session, json_output, &action, &id, &report)
            }
            Self::Followup { id, body } => {
                task::run_followup(endpoint, session, json_output, &id, &body)
            }
            Self::Cancel { id } => task::run_cancel(endpoint, session, json_output, &id),
            Self::Remove { id } => task::run_remove(endpoint, session, json_output, &id),
            Self::Prune { all } => task::run_prune(endpoint, session, json_output, all),
            Self::Peers => diagnostics::run_peers(endpoint, session, json_output),
            Self::Status { check } => {
                let scope = if check {
                    StatusScope::Health
                } else {
                    StatusScope::Full
                };
                diagnostics::run_status(endpoint, session, json_output, scope)
            }
            Self::Doctor => doctor::run_doctor(endpoint, session, json_output),
            Self::WorkerPrompt { task } => task::worker_prompt(endpoint, session, task.as_deref()),
            Self::WorkerHook { task } => task::hook(endpoint, session, task.as_deref()),
            Self::Prime { task } => {
                prime::run_prime(endpoint, session, json_output, task.as_deref())
            }
            Self::SandboxInspect { name } => {
                diagnostics::run_sandbox_inspect(endpoint, session, json_output, &name)
            }
        }
    }
}

#[cfg(test)]
pub(crate) use diagnostics::peer_names;
