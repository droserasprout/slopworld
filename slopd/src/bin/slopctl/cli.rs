//! Owns the command tree, generated help, and task identity resolution.
//! Command and log modules own reusable argument schemas and execution.

use super::commands::{
    AgentAction, BoardArgs, CheckArgs, ConfigArgs, DecisionArgs, FlowArgs, InboxFilter,
    ProjectArgs, RemoteCommand, ResultSpec, SpawnArgs, TaskRef, UpdateAction, WebCommand,
    WorktreeArgs, parse_field,
};
use super::logs::{LogsArgs, LogsOptions};
use super::shared::application_paths::{self, Mode};
use clap::builder::StyledStr;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Help { usage: StyledStr },
    Completions { script: String },
    EndpointAdd { name: String, url: Option<String> },
    EndpointList,
    Paths { name: String },
    Logs { options: LogsOptions },
    Remote(RemoteCommand),
}

#[derive(Debug, Parser)]
#[command(
    name = "slopctl",
    styles = crate::cli_styles::styles(),
    about = "Delegate work and inspect SlopWorld diagnostics",
    version = env!("SLOPWORLD_VERSION"),
    after_long_help = "Connection precedence: --endpoint, SLOPD_URL/SLOPD_TOKEN, SLOPD_ENDPOINT, local.\n--sidecar selects the sidecar's paths, descriptor and logs; SLOPD_ENDPOINT relocates that descriptor, and SLOPD_URL is refused with it.\ncompletions takes neither flag; logs and paths other than paths endpoint refuse --endpoint.\nSave peers with slopctl endpoint add NAME [URL]; list them with slopctl endpoint list.\nSLOPWORLD_SESSION identifies the caller (default: host; requires the root token).\nSLOPWORLD_PROJECT supplies the default for --project.\nSLOPWORLD_TASK_ID names the launch task; without --id, task show and updates act on your one open task, else on it.\n\nKeep the task ID returned by task delegate or worker spawn, then run task wait ID.\nWait has no short timeout; do not poll task show, task list or status while it waits."
)]
struct Cli {
    /// Print JSON instead of human-readable output
    #[arg(long, global = true, help_heading = "Output", action = clap::ArgAction::SetTrue)]
    json: bool,
    /// Select the sidecar endpoint and log sources
    #[arg(long, global = true, help_heading = "Connection")]
    sidecar: bool,
    /// Select endpoints/NAME.toml
    #[arg(long, global = true, value_parser = endpoint_name, help_heading = "Connection")]
    endpoint: Option<String>,
    #[command(subcommand)]
    command: CliCommand,
}

#[derive(Debug, Subcommand)]
enum CliCommand {
    /// Print a shell completion script without contacting the daemon
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Create task-owned workers from agent templates
    #[command(subcommand)]
    Worker(WorkerCommand),
    /// Create agents and control their sessions
    #[command(subcommand)]
    Agent(AgentCommand),
    /// Inspect configured projects (requires the root token or SlopWorld control)
    #[command(subcommand)]
    Project(ProjectArgs),
    /// Collaborate on project boards and archives
    #[command(subcommand)]
    Board(BoardArgs),
    /// Discover and inspect agent templates
    #[command(subcommand)]
    Template(TemplateCommand),
    /// Manage project worktrees; mutations require worktree management permission
    #[command(subcommand)]
    Worktree(WorktreeArgs),
    /// Run the project's checks on a worktree in a sandbox, list runs and read their logs
    #[command(subcommand)]
    Check(CheckArgs),
    /// Manage delegated tasks; without an ID, show and updates act on your one open task
    #[command(subcommand)]
    Task(TaskCommand),
    /// Write, check, turn on and start flows, and follow their runs
    #[command(
        subcommand,
        after_help = "A flow is a project's NAME.star program that reacts to workspace events or is started with inputs.\nAgents need the flows permission to write, start or cancel flows; reading follows project access."
    )]
    Flow(FlowArgs),
    /// Ask the user questions in the Inbox and wait for answers; the user answers them
    #[command(
        subcommand,
        after_help = "Agents ask, read their own decisions and withdraw them; only the user answers, with the root token."
    )]
    Decision(DecisionArgs),
    /// Show account quota: each provider's usage windows, reset times and the reading's age
    #[command(
        after_help = "Readable by every agent. Serves the daemon's last reading and never polls a provider itself; the daemon polls only while a SlopWorld client is connected, so check the age.\nOnly windows enabled under Settings > Integrations > Usage are shown. --json prints the daemon's snapshot, with resets_at_ms (Unix millis) added to each row's window."
    )]
    Usage,
    /// List sessions visible to the caller, including host
    Peers,
    /// Show caller, endpoint, daemon reachability, and pending task counts
    #[command(after_help = "Exits 1 when the daemon does not answer, after printing the report.")]
    Status {
        /// Only ask whether the daemon answers, giving up after a few seconds (for health checks)
        #[arg(long)]
        check: bool,
    },
    /// Check that the daemon host can run sandboxed agents and is reached safely
    #[command(
        after_help = "Read-only (requires the root token or SlopWorld control). One ok, warn or fail line per check, with the fix for each warning and failure.\nThe daemon runs its checks from its own environment: sandbox (bwrap, user namespaces, pasta, /dev/net/tun), tmux, systemd, lingering, transport, and each template's command and profile login.\nExits 1 when any check fails, 0 otherwise. --json prints the same checks."
    )]
    Doctor,
    /// Print the agent briefing: identity, current task and cards, and the SlopWorld flow
    #[command(
        after_help = "App presets run this as a session-start hook; its output becomes agent context.\nIt shows your open tasks, or with none open the launch task from SLOPWORLD_TASK_ID. Unreadable sections become one line; it always exits 0 once connected."
    )]
    Prime,
    /// Inspect sanitized sandbox launch plans and live process trees
    #[command(subcommand)]
    Sandbox(SandboxCommand),
    /// Read or persist daemon settings (requires the root token or SlopWorld control)
    #[command(
        subcommand,
        after_help = "KEY uses dotted paths; escape dots in map keys as ~1 and tildes as ~0.\nString settings take literal text; other types take JSON.\nOnly individual values under daemon and defaults can be set.\nToken reads are redacted. Changing daemon.token invalidates the old token; reconnect saved peers.\nChanging daemon.bind takes effect after restarting the daemon."
    )]
    Config(ConfigArgs),
    /// Pair browsers and manage browser sessions (the user only: requires the root token)
    #[command(subcommand)]
    Web(WebCommand),
    /// Read local daemon logs, even while the daemon is down
    Logs(LogsArgs),
    /// Save and list remote daemon endpoints without contacting the default daemon
    #[command(subcommand)]
    Endpoint(EndpointCommand),
    /// Print an absolute application path without contacting the daemon
    Paths {
        #[arg(value_enum)]
        name: PathName,
    },
}

#[derive(Debug, Clone, ValueEnum)]
enum PathName {
    Config,
    Data,
    Cache,
    Endpoint,
}

#[derive(Debug, Subcommand)]
enum EndpointCommand {
    /// Verify a remote daemon and save it as endpoints/NAME.toml; prompt for its key if needed
    Add {
        #[arg(value_parser = endpoint_name)]
        name: String,
        url: Option<String>,
    },
    /// List saved endpoint names and URLs
    List,
}

impl PathName {
    fn name(&self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Data => "data",
            Self::Cache => "cache",
            Self::Endpoint => "endpoint",
        }
    }
}

#[derive(Debug, Subcommand)]
enum WorkerCommand {
    /// Spawn a worker and deliver TASK; its worktree remains until removed
    #[command(
        after_help = "Options end before TASK. Use -- before task text beginning with an option.\nWorkers are durable by default; --one-shot removes the session on exit.\nCreate checkouts with worktree create, then select one with --worktree.\nAgents need the Spawn workers permission."
    )]
    Spawn(SpawnOptions),
    /// List spawns waiting for a worker slot, oldest first
    #[command(
        after_help = "daemon.workers.max_running caps running workers; 0 means no limit.\nA worker holds a slot while its task is open, unless it waits on a worker it spawned.\nA spawn over the cap is queued: its task stays queued until a slot frees.\nCancel a queued spawn with task cancel ID. Agents see their own project's queue."
    )]
    Queue,
}

#[derive(Debug, Args)]
struct SpawnOptions {
    /// Include the card in the worker prompt and link the task and worktree
    #[arg(long, value_name = "KEY")]
    card: Option<String>,
    /// Exact worker name; omitted names are generated from the project or caller
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    name: Option<String>,
    #[command(flatten)]
    template: RequiredTemplate,
    /// Remove the worker session on exit
    #[arg(long)]
    one_shot: bool,
    /// Attach an existing worktree by ID or name
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    worktree: Option<String>,
    /// Declare a structured result field the worker finishes with --field; KIND is text,
    /// int, bool or a|b|c (repeatable)
    #[arg(long = "result", value_name = "NAME=KIND", value_parser = ResultSpec::parse)]
    result: Vec<ResultSpec>,
    /// Task text, including all following words and flags
    #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
    task: Vec<String>,
}

#[derive(Debug, Args)]
struct RequiredTemplate {
    /// Project that owns the agent
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    project: String,
    /// Agent template name
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    template: String,
}

#[derive(Debug, Subcommand)]
enum AgentCommand {
    #[command(flatten)]
    Action(AgentAction),
    /// Create an agent, stopped unless --start is supplied
    Create {
        name: String,
        #[command(flatten)]
        template: RequiredTemplate,
        #[arg(long)]
        start: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TemplateCommand {
    /// List templates enabled for the caller; root sees the full catalog
    List {
        /// Project to list templates for
        #[arg(long)]
        project: Option<String>,
    },
    /// Show one accessible template
    Show {
        /// Template name
        name: String,
        /// Project to look the template up for
        #[arg(long)]
        project: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum SandboxCommand {
    /// Show the saved sanitized plan and live process tree, when available
    Inspect { name: String },
}

#[derive(Debug, Subcommand)]
enum TaskCommand {
    /// Send TASK to AGENT
    Delegate {
        /// Link the new task to this card
        #[arg(long, value_name = "KEY")]
        card: Option<String>,
        /// Declare a structured result field the recipient finishes with --field; KIND is
        /// text, int, bool or a|b|c (repeatable)
        #[arg(long = "result", value_name = "NAME=KIND", value_parser = ResultSpec::parse)]
        result: Vec<ResultSpec>,
        /// Recipient, as `slopctl peers` lists it
        agent: String,
        /// Task text, including all following words and flags
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        task: Vec<String>,
    },
    /// List newest tasks first; terminal tasks are hidden unless --all or --status is used
    List(InboxFilter),
    /// Show one task by its exact ID; without one, your one open task
    Show {
        /// Task ID
        id: Option<String>,
    },
    /// Wait until the task ends or stalls; print status changes to stderr
    #[command(
        after_help = "The final result goes to stdout. Do not use a status loop or a short timeout.\nThe wait retries while the daemon is unreachable.\n\nExit status:\n  0  The task is done, failed or canceled.\n  1  The wait itself failed, for example because the task was removed.\n  3  The task is still open but stalled: its worker sits idle without a result, or a dialog\n     holds the recipient. Stderr says which. For a dialog, ask the user to answer it. For an\n     idle worker, look at it, then send a follow-up and wait again, or cancel the task and\n     spawn a worker from another template.\n\nID is required; it does not default to SLOPWORLD_TASK_ID."
    )]
    Wait {
        /// Task ID
        id: Option<String>,
    },
    /// Accept a queued task, with an optional note
    Accept(TaskUpdate),
    /// Set an accepted task to working, with an optional note
    Progress(TaskUpdate),
    /// Mark a task done, with an optional result. When the project's finish gate is on,
    /// the checks run first and a failure comes back as your next input
    Finish(TaskFinish),
    /// Mark a task failed, with an optional reason
    Fail(TaskUpdate),
    /// Send a follow-up prompt to the current worker run (requires follow-up permission);
    /// the words are the required message
    Followup(TaskUpdate),
    /// Cancel a task without stopping its worker; ID is required
    Cancel {
        /// Task ID
        id: Option<String>,
    },
    /// Remove one terminal task you sent; ID is required. The root token or SlopWorld control also removes others' and unfinished tasks
    Remove {
        /// Task ID
        id: Option<String>,
    },
    /// Remove terminal tasks the caller sent; received and unfinished tasks always stay
    Prune {
        /// Also remove every other participant's terminal tasks (requires the root token or SlopWorld control)
        #[arg(long)]
        all_participants: bool,
    },
}

#[derive(Debug, Args)]
struct TaskUpdate {
    /// Task ID (default: your one open task, else SLOPWORLD_TASK_ID; follow-ups: SLOPWORLD_TASK_ID)
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    id: Option<String>,
    /// Note text, including all following words and flags
    #[arg(num_args = 0.., trailing_var_arg = true)]
    note: Vec<String>,
}

impl TaskUpdate {
    fn resolve(
        self,
        action: UpdateAction,
        injected: Option<&str>,
    ) -> Result<RemoteCommand, String> {
        let id = current_or(self.id, injected);
        let note = (!self.note.is_empty()).then(|| self.note.join(" "));
        Ok(RemoteCommand::Update {
            action,
            id,
            note,
            skip_checks: None,
            fields: Vec::new(),
        })
    }
}

#[derive(Debug, Args)]
struct TaskFinish {
    /// Skip the project's finish gate, saying why; the sender sees the reason. Put it
    /// before the result text
    #[arg(long, value_name = "REASON", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    skip_checks: Option<String>,
    /// A structured result value the task declared (repeatable); put it before the result
    /// text
    #[arg(long = "field", value_name = "NAME=VALUE", value_parser = parse_field)]
    field: Vec<(String, String)>,
    #[command(flatten)]
    update: TaskUpdate,
}

impl TaskFinish {
    fn resolve(self, injected: Option<&str>) -> Result<RemoteCommand, String> {
        let mut command = self.update.resolve(UpdateAction::Finish, injected)?;
        if let RemoteCommand::Update {
            skip_checks,
            fields,
            ..
        } = &mut command
        {
            *skip_checks = self.skip_checks;
            *fields = self.field;
        }
        Ok(command)
    }
}

pub(crate) struct Parsed {
    pub(crate) command: Command,
    pub(crate) mode: Mode,
    pub(crate) endpoint: Option<String>,
    pub(crate) json: bool,
}

fn endpoint_name(value: &str) -> Result<String, String> {
    application_paths::validate_endpoint_name(value)?;
    Ok(value.to_owned())
}

// Apply defaults to the schema before parsing so required project options accept the
// injected project while explicit flags and trailing task text keep Clap semantics.
fn with_project_default(mut command: clap::Command, project: &str) -> clap::Command {
    if command.get_arguments().any(|arg| arg.get_id() == "project") {
        command = command.mut_arg("project", |arg| {
            arg.required(false).default_value(project.to_owned())
        });
    }
    command.mut_subcommands(|child| with_project_default(child, project))
}

#[cfg(test)]
pub(crate) fn parse(args: Vec<String>, task_id: Option<&str>) -> Result<Parsed, StyledStr> {
    parse_with_project(args, task_id, None)
}

pub(crate) fn parse_with_project(
    args: Vec<String>,
    task_id: Option<&str>,
    project: Option<&str>,
) -> Result<Parsed, StyledStr> {
    // clap_complete includes even hidden subcommands. These worker-only
    // commands always use the launch environment.
    if args == ["worker-hook"] || args == ["worker-prompt"] {
        return Ok(Parsed {
            command: Command::Remote(if args == ["worker-prompt"] {
                RemoteCommand::WorkerPrompt {
                    task: task_id.map(str::to_owned),
                }
            } else {
                RemoteCommand::WorkerHook {
                    task: task_id.map(str::to_owned),
                }
            }),
            mode: Mode::Native,
            endpoint: None,
            json: false,
        });
    }
    let no_args = args.is_empty();
    let mut schema = Cli::command();
    if let Some(project) = project.filter(|value| !value.is_empty()) {
        schema = with_project_default(schema, project);
    }
    let cli = match schema
        .try_get_matches_from(std::iter::once("slopctl".into()).chain(args))
        .and_then(|matches| Cli::from_arg_matches(&matches))
    {
        Ok(cli) => cli,
        Err(error)
            if !error.use_stderr()
                || (no_args
                    && error.kind()
                        == clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) =>
        {
            return Ok(Parsed {
                command: Command::Help {
                    usage: error.render(),
                },
                mode: Mode::Native,
                endpoint: None,
                json: false,
            });
        }
        Err(error) => return Err(error.render()),
    };
    let mode = if cli.sidecar {
        Mode::Sidecar
    } else {
        Mode::Native
    };
    let command = cli.command.resolve(task_id, mode)?;
    if (cli.sidecar || cli.endpoint.is_some()) && matches!(command, Command::Completions { .. }) {
        return Err(
            "--sidecar and --endpoint select a daemon or its files; completions uses neither"
                .into(),
        );
    }
    // Registration names its peer itself; listing reads every saved one.
    if cli.endpoint.is_some()
        && matches!(command, Command::EndpointAdd { .. } | Command::EndpointList)
    {
        return Err(
            "--endpoint selects a peer for other commands, not endpoint add or list".into(),
        );
    }
    if cli.endpoint.is_some()
        && match &command {
            Command::Logs { .. } => true,
            Command::Paths { name } => name != "endpoint",
            _ => false,
        }
    {
        return Err(
            "--endpoint selects a peer for daemon requests and paths endpoint; this command is local"
                .into(),
        );
    }
    Ok(Parsed {
        command,
        mode,
        endpoint: cli.endpoint,
        json: cli.json,
    })
}

impl CliCommand {
    fn resolve(self, task_id: Option<&str>, mode: Mode) -> Result<Command, String> {
        let remote = match self {
            Self::Completions { shell } => {
                return Ok(Command::Completions {
                    script: crate::cli_completions::render(Cli::command(), shell)?,
                });
            }
            Self::Worker(WorkerCommand::Spawn(args)) => RemoteCommand::Spawn(SpawnArgs {
                card: args.card,
                name: args.name.unwrap_or_default(),
                project: args.template.project,
                template: args.template.template,
                durable: !args.one_shot,
                body: args.task.join(" "),
                worktree: args.worktree.unwrap_or_default(),
                result: args.result,
            }),
            Self::Worker(WorkerCommand::Queue) => RemoteCommand::WorkerQueue,
            Self::Agent(AgentCommand::Action(action)) => RemoteCommand::AgentAction(action),
            Self::Project(args) => RemoteCommand::Project(args),
            Self::Board(args) => RemoteCommand::Board(args),
            Self::Agent(AgentCommand::Create {
                name,
                template,
                start,
            }) => RemoteCommand::AgentCreate {
                name,
                project: template.project,
                template: template.template,
                start,
            },
            Self::Template(TemplateCommand::List { project }) => {
                RemoteCommand::Templates { project }
            }
            Self::Template(TemplateCommand::Show { name, project }) => {
                RemoteCommand::TemplateShow { name, project }
            }
            Self::Sandbox(SandboxCommand::Inspect { name }) => {
                RemoteCommand::SandboxInspect { name }
            }
            Self::Worktree(args) => RemoteCommand::Worktree(args),
            Self::Check(args) => RemoteCommand::Check(args),
            Self::Flow(args) => RemoteCommand::Flow(args),
            Self::Decision(args) => RemoteCommand::Decision(args),
            Self::Config(args) => RemoteCommand::Config(args),
            Self::Web(command) => RemoteCommand::Web(command),
            Self::Usage => RemoteCommand::Usage,
            Self::Peers => RemoteCommand::Peers,
            Self::Status { check } => RemoteCommand::Status { check },
            Self::Doctor => RemoteCommand::Doctor,
            Self::Prime => RemoteCommand::Prime {
                task: task_id.map(str::to_owned),
            },
            Self::Paths { name } => {
                return Ok(Command::Paths {
                    name: name.name().into(),
                });
            }
            Self::Endpoint(EndpointCommand::Add { name, url }) => {
                return Ok(Command::EndpointAdd { name, url });
            }
            Self::Endpoint(EndpointCommand::List) => return Ok(Command::EndpointList),
            Self::Logs(args) => {
                return Ok(Command::Logs {
                    options: LogsOptions::from_args(args, mode),
                });
            }
            Self::Task(task) => task.resolve(task_id)?,
        };
        Ok(Command::Remote(remote))
    }
}

impl TaskCommand {
    fn resolve(self, injected: Option<&str>) -> Result<RemoteCommand, String> {
        let id = |value: Option<String>, name: &str| {
            value
                .or_else(|| injected.map(str::to_owned))
                .ok_or_else(|| format!("task {name} needs a task id"))
        };
        let explicit = |value: Option<String>, name: &str| {
            value.ok_or_else(|| {
                format!(
                    "task {name} needs the task ID returned by task delegate or worker spawn; it does not default to SLOPWORLD_TASK_ID"
                )
            })
        };
        Ok(match self {
            Self::Delegate {
                agent,
                task,
                card,
                result,
            } => RemoteCommand::Delegate {
                card,
                to: agent,
                body: task.join(" "),
                result,
            },
            Self::Followup(args) => {
                if args.note.is_empty() {
                    return Err("task followup needs a message".into());
                }
                RemoteCommand::Followup {
                    id: id(args.id, "followup")?,
                    body: args.note.join(" "),
                }
            }
            // A worker would wait on its own assignment forever; require an explicit ID.
            Self::Cancel { id: value } => RemoteCommand::Cancel {
                id: explicit(value, "cancel")?,
            },
            Self::List(filter) => RemoteCommand::Inbox { filter },
            Self::Show { id: value } => RemoteCommand::Task {
                id: current_or(value, injected),
            },
            Self::Wait { id: value } => RemoteCommand::Wait {
                id: explicit(value, "wait")?,
            },
            // The assignment's result is its sender's; a bare remove must not delete it.
            Self::Remove { id: value } => RemoteCommand::Remove {
                id: explicit(value, "remove")?,
            },
            Self::Prune { all_participants } => RemoteCommand::Prune {
                all: all_participants,
            },
            Self::Accept(args) => return args.resolve(UpdateAction::Accept, injected),
            Self::Progress(args) => return args.resolve(UpdateAction::Progress, injected),
            Self::Finish(args) => return args.resolve(injected),
            Self::Fail(args) => return args.resolve(UpdateAction::Fail, injected),
        })
    }
}

/// An explicit ID, or the caller's current task resolved against the daemon at run time.
fn current_or(id: Option<String>, injected: Option<&str>) -> TaskRef {
    id.map_or_else(
        || TaskRef::Current {
            launch: injected.map(str::to_owned),
        },
        TaskRef::Id,
    )
}

#[cfg(test)]
pub(crate) fn parse_command(args: &[String]) -> Result<Command, String> {
    parse_command_with_task_id(args, None)
}

#[cfg(test)]
pub(crate) fn parse_command_with_task_id(
    args: &[String],
    task_id: Option<&str>,
) -> Result<Command, String> {
    parse(args.to_vec(), task_id)
        .map(|parsed| parsed.command)
        .map_err(|error| error.to_string())
}

/// Whether `words`, walked from the top level, name a command that needs no further
/// subcommand; `None` when the first word is not a slopctl command at all. Keeps prose
/// that names commands, such as the prime briefing, honest.
#[cfg(test)]
pub(crate) fn names_command(words: &[&str]) -> Option<bool> {
    let (first, rest) = words.split_first()?;
    let mut command = Cli::command().find_subcommand(first)?.clone();
    for word in rest {
        let Some(next) = command.find_subcommand(word) else {
            return Some(false);
        };
        command = next.clone();
    }
    Some(!command.has_subcommands())
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
