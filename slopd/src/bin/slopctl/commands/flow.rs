//! Flow requests: list, read, save, check, test, dry run, settings, starts and runs. The
//! daemon owns checking, storage, permissions and execution; this module owns the CLI's
//! argument schema, reading local `.star` files for `apply` and `check`, and which project
//! a bare flow name means. `flow_inputs` turns dynamic `--INPUT VALUE` flags into the start's
//! inputs; `flow_text` formats replies.

use super::super::HOST;
use super::super::format::{one_line, print_json, terminal_safe};
use super::super::http::{Endpoint, FailureKind, TIMEOUTS, request, send};
use super::common::encode_component;
use super::flow_inputs::{Required, inputs_json, parse_flags};
use super::flow_text as text;
use crate::shared::protocol::routes;
use crate::shared::wire::{
    FlowCheckReply, FlowDryRunReply, FlowSource, FlowSummary, FlowsReply, RunDetail, RunSummary,
    RunsReply,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PROJECT_HELP: &str = "Project ID or name; an agent's own project by default";

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum FlowArgs {
    /// List flows: mode, approval, validity and live runs
    List {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
    },
    /// Show a flow: summary, triggers, inputs, mode, approval and diagnostics
    Show(FlowName),
    /// Save a local NAME.star, and NAME_test.star beside it, as the project's flow NAME
    #[command(
        after_help = "The flow's name is the file stem ([a-z0-9][a-z0-9_-]*). A new flow is created; an existing one is replaced only if nobody saved it since this command read it, otherwise nothing is saved.\nWithout a NAME_test.star beside the file, the saved tests are kept.\nDiagnostics never block saving; errors block turning the flow on."
    )]
    Apply {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// The flow file, NAME.star
        file: PathBuf,
    },
    /// List the built-in flow templates (Deliver first)
    Templates,
    /// Create the project's flow NAME as a copy of a built-in template, with its tests
    #[command(
        after_help = "The copy is the project's own flow: later changes to the template never reach it. It starts off; check its diagnostics, then `slopctl flow enable NAME`.\nAn existing flow NAME is never replaced."
    )]
    New {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// The template's name, from `flow templates`
        #[arg(long, value_name = "TEMPLATE")]
        template: String,
        /// The new flow's name ([a-z0-9][a-z0-9_-]*)
        name: String,
    },
    /// Check a local NAME.star and its tests without saving; exits 1 on errors or failed tests
    Check {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// The flow file, NAME.star
        file: PathBuf,
    },
    /// Run a saved flow's tests; exits 1 on errors or failed tests
    Test(FlowName),
    /// Run a saved flow against a recorded event or given inputs, with no side effects
    #[command(
        after_help = "Inputs are flags after NAME, as for flow start: every word after NAME is an input except --event, which may also come before NAME. Other options go before NAME.\nWith --event, missing inputs are left to the event."
    )]
    DryRun {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// Replay this recorded event as the trigger: board:SEQ or workspace:SEQ
        #[arg(long, value_name = "OUTBOX:SEQ")]
        event: Option<String>,
        /// The flow name, then its inputs: NAME --INPUT VALUE ...
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "NAME [--INPUT VALUE]"
        )]
        words: Vec<String>,
    },
    /// Turn a flow on; it must be valid and not await approval
    Enable {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// Handle real events but only record what the flow would do
        #[arg(long)]
        dry_run: bool,
        /// Flow name
        name: String,
    },
    /// Turn a flow off; live runs continue
    Disable(FlowName),
    /// Approve the version of a flow you reviewed, named by its review hash (the user only: requires the root token)
    #[command(
        after_help = "Review the source and the files it loads first (`slopctl flow show NAME` prints the review hash as `review`), then pass that hash. If the flow or a file it loads changed since, nothing is approved."
    )]
    Approve {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// The review hash of the reviewed version (its source and every file it loads), from `flow show`
        #[arg(long, value_name = "HASH")]
        hash: Option<String>,
        /// Flow name
        name: String,
    },
    /// Start a flow; its inputs are flags after NAME
    #[command(
        after_help = "Inputs are the flow's own flags after NAME, e.g. `slopctl flow start deliver --worktree W`; `flow show NAME` lists them. Every word after NAME is an input; options such as --project and --json go before NAME.\nAn agent input that defaults to the attached agent is you when an agent starts the flow.\nUnknown inputs and missing required ones are refused before anything starts."
    )]
    Start {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// The flow name, then its inputs: NAME --INPUT VALUE ...
        #[arg(
            required = true,
            num_args = 1..,
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "NAME [--INPUT VALUE]"
        )]
        words: Vec<String>,
    },
    /// List runs, newest first; with NAME, only that flow's
    Runs {
        #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
        project: Option<String>,
        /// Only runs that have not ended (running, waiting, needing you, uncertain)
        #[arg(long)]
        live: bool,
        /// Only this flow's runs
        name: Option<String>,
    },
    /// Inspect and steer one run
    #[command(subcommand)]
    Run(RunArgs),
}

#[derive(Debug, PartialEq, Eq, clap::Args)]
pub(crate) struct FlowName {
    #[arg(long, help = PROJECT_HELP, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    project: Option<String>,
    /// Flow name: the file stem of NAME.star
    name: String,
}

#[derive(Debug, PartialEq, Eq, clap::Subcommand)]
pub(crate) enum RunArgs {
    /// Show a run: its timeline of calls, current wait and deadline, log and what it created
    Show {
        /// Run ID, from `flow runs` or `flow start`
        id: String,
    },
    /// Cancel a run; agents, worktrees and tasks it created stay
    Cancel { id: String },
    /// Re-execute an uncertain run's last call
    Retry { id: String },
    /// Record an uncertain run's last call as skipped and go on
    Skip { id: String },
    /// Send the run's fix tasks to AGENT from now on
    Reassign {
        id: String,
        /// Agent name
        agent: String,
    },
}

pub(super) fn run(
    endpoint: &Endpoint,
    session: &str,
    json_output: bool,
    args: FlowArgs,
) -> Result<(), String> {
    let flows = Flows {
        endpoint,
        session,
        json_output,
    };
    match args {
        FlowArgs::List { project } => flows.list(project.as_deref()),
        FlowArgs::Show(flow) => flows.show(&flow),
        FlowArgs::Apply { project, file } => flows.apply(project, &file),
        FlowArgs::Templates => flows.templates(),
        FlowArgs::New {
            project,
            template,
            name,
        } => flows.new_from_template(project, &template, &name),
        FlowArgs::Check { project, file } => {
            flows.check(project.as_deref().unwrap_or_default(), &file)
        }
        FlowArgs::Test(flow) => flows.test(&flow),
        FlowArgs::DryRun {
            project,
            event,
            words,
        } => flows.dry_run(project, event, &words),
        FlowArgs::Enable {
            project,
            dry_run,
            name,
        } => flows.set_mode(
            &FlowName { project, name },
            if dry_run { "dry_run" } else { "on" },
        ),
        FlowArgs::Disable(flow) => flows.set_mode(&flow, "off"),
        FlowArgs::Approve {
            project,
            hash,
            name,
        } => flows.approve(&FlowName { project, name }, hash.as_deref()),
        FlowArgs::Start { project, words } => flows.start(project, &words),
        FlowArgs::Runs {
            project,
            live,
            name,
        } => flows.runs(project.as_deref(), name.as_deref(), live),
        FlowArgs::Run(RunArgs::Show { id }) => flows.run_show(&id),
        FlowArgs::Run(RunArgs::Cancel { id }) => flows.run_action(&id, "cancel", None),
        FlowArgs::Run(RunArgs::Retry { id }) => flows.run_action(&id, "retry", None),
        FlowArgs::Run(RunArgs::Skip { id }) => flows.run_action(&id, "skip", None),
        FlowArgs::Run(RunArgs::Reassign { id, agent }) => {
            flows.run_action(&id, "reassign", Some(&agent))
        }
    }
}

/// A flow file on disk and the tests beside it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct LocalFlow {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) text: String,
    pub(super) test_text: Option<String>,
}

impl LocalFlow {
    /// Reads `NAME.star` and, if present, `NAME_test.star` in the same directory.
    pub(super) fn read(file: &Path) -> Result<Self, String> {
        let shown = file.display();
        let (Some(stem), Some("star")) = (
            file.file_stem().and_then(|stem| stem.to_str()),
            file.extension().and_then(|extension| extension.to_str()),
        ) else {
            return Err(format!("{shown} is not a NAME.star flow file."));
        };
        if stem.ends_with("_test") {
            return Err(format!(
                "{shown} holds a flow's tests; pass the flow file, and its tests beside it are read too."
            ));
        }
        if !valid_name(stem) {
            return Err(format!(
                "{shown}: a flow name is lowercase letters, digits, `_` and `-`, starting with a letter or digit."
            ));
        }
        // The named file gets the same reader as its tests: a link or FIFO in a checkout must
        // not upload another file's contents or hang the command.
        let text = read_regular(file)?.ok_or_else(|| format!("reading {shown}: no such file"))?;
        let test_text = read_regular(&file.with_file_name(format!("{stem}_test.star")))?;
        Ok(Self {
            name: stem.to_owned(),
            path: format!("{stem}.star"),
            text,
            test_text,
        })
    }
}

/// The flow name and the words after it. Clap hands over everything from NAME on, so a
/// flow input that shares a name with a slopctl option (`--project`, `--endpoint`) after
/// NAME stays an input and never selects another project or daemon.
fn split_name(project: Option<String>, words: &[String]) -> Result<(FlowName, &[String]), String> {
    match words.split_first() {
        Some((name, rest)) if !name.starts_with('-') => Ok((
            FlowName {
                project,
                name: name.clone(),
            },
            rest,
        )),
        _ => Err(
            "Give the flow name first, then its inputs: slopctl flow start NAME --INPUT VALUE."
                .into(),
        ),
    }
}

/// A flow or test file, `None` when absent. Both may come from a checkout, which could put
/// a link there to any file the user can read and have `check` or `apply` upload it, or a
/// FIFO that blocks: only a regular file is read, opened without following links.
fn read_regular(path: &Path) -> Result<Option<String>, String> {
    use std::io::Read;
    let shown = path.display();
    let refused = || {
        format!("{shown} is not a regular file; flow files and their tests must be plain files.")
    };
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK keeps a planted FIFO from blocking the open; the type check refuses it.
        options.custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => return Err(refused()),
        _ => {}
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(nix::libc::ELOOP) => return Err(refused()),
        Err(error) => return Err(format!("reading {shown}: {error}")),
    };
    let metadata = file
        .metadata()
        .map_err(|error| format!("reading {shown}: {error}"))?;
    if !metadata.is_file() {
        return Err(refused());
    }
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|error| format!("reading {shown}: {error}"))?;
    Ok(Some(text))
}

/// `[a-z0-9][a-z0-9_-]*`, the daemon's flow name rule.
pub(super) fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub(super) fn flow_path(route: &str, project: &str, name: &str) -> String {
    route
        .replace(":project", &encode_component(project))
        .replace(":name", &encode_component(name))
}

fn run_path(id: &str) -> String {
    routes::FLOW_RUN.replace(":id", &encode_component(id))
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("unexpected reply: {error}"))
}

/// A list route with the daemon's optional filters (`project` is an ID or name); absent
/// filters are left out of the query.
fn filtered(route: &str, filters: &[(&str, Option<&str>)]) -> String {
    let query: Vec<String> = filters
        .iter()
        .filter_map(|(key, value)| value.map(|value| format!("{key}={}", encode_component(value))))
        .collect();
    if query.is_empty() {
        route.to_owned()
    } else {
        format!("{route}?{}", query.join("&"))
    }
}

fn in_project(route: &str, project: Option<&str>) -> String {
    filtered(route, &[("project", project)])
}

/// The caller's flows, in `project` when given.
pub(super) fn list_flows(
    endpoint: &Endpoint,
    session: &str,
    project: Option<&str>,
) -> Result<Vec<FlowSummary>, String> {
    let path = in_project(routes::FLOWS, project);
    let reply: FlowsReply = decode(request(endpoint, session, "GET", &path, None)?)?;
    Ok(reply.flows)
}

struct Flows<'a> {
    endpoint: &'a Endpoint,
    session: &'a str,
    json_output: bool,
}

impl Flows<'_> {
    fn get(&self, path: &str) -> Result<Value, String> {
        request(self.endpoint, self.session, "GET", path, None)
    }

    fn write(&self, method: &str, path: &str, body: Value) -> Result<Value, String> {
        request(self.endpoint, self.session, method, path, Some(body))
    }

    /// Print the reply as JSON, or decode it and print its text.
    fn emit<T: DeserializeOwned>(
        &self,
        value: Value,
        render: impl FnOnce(&T) -> String,
    ) -> Result<T, String> {
        if self.json_output {
            print_json(&value);
            decode(value)
        } else {
            let typed = decode(value)?;
            outln!("{}", terminal_safe(&render(&typed)));
            Ok(typed)
        }
    }

    /// The project a flow name means: `--project`, else the only project with a flow of
    /// that name among the caller's flows.
    fn project_of(&self, flow: &FlowName) -> Result<String, String> {
        if let Some(project) = &flow.project {
            return Ok(project.clone());
        }
        let projects: Vec<String> = list_flows(self.endpoint, self.session, None)?
            .into_iter()
            .filter(|summary| summary.name == flow.name)
            .map(|summary| summary.project)
            .collect();
        match projects.as_slice() {
            [project] => Ok(project.clone()),
            [] => Err(format!(
                "No flow named {}; `slopctl flow list` shows the flows you can see.",
                flow.name
            )),
            several => Err(format!(
                "Flows named {} exist in projects {}; pass --project.",
                flow.name,
                several.join(", ")
            )),
        }
    }

    fn source(&self, project: &str, name: &str) -> Result<Value, String> {
        self.get(&flow_path(routes::FLOW, project, name))
    }

    fn list(&self, project: Option<&str>) -> Result<(), String> {
        let reply = self.get(&in_project(routes::FLOWS, project))?;
        self.emit(reply, |reply: &FlowsReply| text::flow_list(&reply.flows))?;
        Ok(())
    }

    fn show(&self, flow: &FlowName) -> Result<(), String> {
        let project = self.project_of(flow)?;
        let reply = self.source(&project, &flow.name)?;
        self.emit(reply, text::flow_source)?;
        Ok(())
    }

    /// Create the flow, or replace exactly the version read here: the daemon refuses a
    /// stale `base_hash`, so a version saved in between is never silently replaced. Local
    /// tests replace the saved ones only as read here too (`base_tests_hash`, the read's
    /// `tests_hash`: empty when it had none).
    fn apply(&self, project: Option<String>, file: &Path) -> Result<(), String> {
        let local = LocalFlow::read(file)?;
        let project = project.ok_or_else(|| {
            "flow apply needs --project (agents default to their own project).".to_owned()
        })?;
        let read = send(
            self.endpoint,
            self.session,
            "GET",
            &flow_path(routes::FLOW, &project, &local.name),
            None,
            TIMEOUTS,
        );
        // (base_hash, base_tests_hash) of the version read; None creates.
        let base = match read {
            Ok(value) => {
                let summary = decode::<FlowSource>(value)?.summary.unwrap_or_default();
                Some((summary.hash, summary.tests_hash))
            }
            Err(error) if error.kind == FailureKind::Refused(404) => None,
            Err(error) => return Err(error.message),
        };
        let created = base.is_none();
        let mut body = serde_json::Map::new();
        body.insert("project".to_owned(), json!(project));
        body.insert("name".to_owned(), json!(local.name));
        body.insert("text".to_owned(), json!(local.text));
        body.insert("test_text".to_owned(), json!(local.test_text));
        if let Some((hash, tests_hash)) = base {
            body.insert("base_hash".to_owned(), json!(hash));
            if local.test_text.is_some() {
                body.insert("base_tests_hash".to_owned(), json!(tests_hash));
            }
        }
        let body = Value::Object(body);
        let saved = match send(
            self.endpoint,
            self.session,
            "POST",
            routes::FLOWS,
            Some(body),
            TIMEOUTS,
        ) {
            Ok(value) => value,
            Err(error) if error.kind == FailureKind::Refused(409) => {
                let what = if created {
                    "was created by someone else meanwhile"
                } else {
                    "was saved again since this command read it"
                };
                return Err(format!(
                    "Nothing saved: flow {} {what} ({}). Review it with `slopctl flow show {}`, then apply again.",
                    local.name, error.message, local.name
                ));
            }
            Err(error) => return Err(error.message),
        };
        self.emit(saved, |source: &FlowSource| text::saved(source, created))?;
        Ok(())
    }

    fn templates(&self) -> Result<(), String> {
        let reply = self.get(routes::FLOWS)?;
        self.emit(reply, |reply: &FlowsReply| {
            text::templates(&reply.templates)
        })?;
        Ok(())
    }

    /// Copies a built-in template's text and tests into a new flow. The save carries no
    /// `base_hash`, so the daemon creates the flow or refuses: an existing one is never replaced.
    fn new_from_template(
        &self,
        project: Option<String>,
        template: &str,
        name: &str,
    ) -> Result<(), String> {
        if !valid_name(name) {
            return Err(format!(
                "{name}: a flow name is lowercase letters, digits, `_` and `-`, starting with a letter or digit."
            ));
        }
        let project = project.ok_or_else(|| {
            "flow new needs --project (agents default to their own project).".to_owned()
        })?;
        let reply: FlowsReply = decode(self.get(routes::FLOWS)?)?;
        let Some(found) = reply.templates.into_iter().find(|t| t.name == template) else {
            return Err(format!(
                "No flow template named {template}; `slopctl flow templates` lists them."
            ));
        };
        let body = json!({
            "project": project,
            "name": name,
            "text": found.text,
            "test_text": found.test_text,
        });
        let saved = match send(
            self.endpoint,
            self.session,
            "POST",
            routes::FLOWS,
            Some(body),
            TIMEOUTS,
        ) {
            Ok(value) => value,
            Err(error) if error.kind == FailureKind::Refused(409) => {
                return Err(format!(
                    "Nothing saved: flow {name} already exists in {project} ({}). Pick another name.",
                    error.message
                ));
            }
            Err(error) => return Err(error.message),
        };
        self.emit(saved, |source: &FlowSource| text::saved(source, true))?;
        Ok(())
    }

    fn check(&self, project: &str, file: &Path) -> Result<(), String> {
        let local = LocalFlow::read(file)?;
        let body = json!({
            "project": project,
            "name": local.name,
            "text": local.text,
            "test_text": local.test_text,
            "run_tests": true,
        });
        let reply = self.write("POST", routes::FLOW_CHECK, body)?;
        let reply = self.emit(reply, |reply: &FlowCheckReply| {
            text::check_reply(reply, &local.path)
        })?;
        check_verdict(&reply, &local.name)
    }

    fn test(&self, flow: &FlowName) -> Result<(), String> {
        let project = self.project_of(flow)?;
        let reply = self.write(
            "POST",
            &flow_path(routes::FLOW_TEST, &project, &flow.name),
            json!({}),
        )?;
        let path = format!("{}.star", flow.name);
        let reply = self.emit(reply, |reply: &FlowCheckReply| {
            text::check_reply(reply, &path)
        })?;
        check_verdict(&reply, &flow.name)
    }

    /// The inputs object for a start or dry run, checked against the flow's declared inputs.
    fn inputs(
        &self,
        project: &str,
        name: &str,
        flags: Vec<(String, Option<String>)>,
        required: Required,
    ) -> Result<String, String> {
        let source: FlowSource = decode(self.source(project, name)?)?;
        let declared = source
            .summary
            .map(|summary| summary.inputs)
            .unwrap_or_default();
        let caller = (self.session != HOST).then_some(self.session);
        inputs_json(name, &declared, flags, caller, required)
    }

    /// Every word after NAME is an input except `--event`, the documented event selector,
    /// which may come on either side of NAME but only once.
    fn dry_run(
        &self,
        project: Option<String>,
        event: Option<String>,
        words: &[String],
    ) -> Result<(), String> {
        let (flow, rest) = split_name(project, words)?;
        let mut flags = parse_flags(rest)?;
        let after = match flags.iter().position(|(name, _)| name == "event") {
            Some(at) => Some(
                flags
                    .remove(at)
                    .1
                    .ok_or_else(|| "--event needs OUTBOX:SEQ, such as board:42.".to_owned())?,
            ),
            None => None,
        };
        let event = match (event, after) {
            (Some(_), Some(_)) => return Err("--event is given twice.".into()),
            (before, after) => before.or(after),
        };
        let (outbox, seq) = match &event {
            Some(event) => parse_event(event)?,
            None => (String::new(), 0),
        };
        let project = self.project_of(&flow)?;
        let required = if event.is_some() {
            Required::None
        } else {
            Required::All
        };
        let inputs_json = self.inputs(&project, &flow.name, flags, required)?;
        let body = json!({"outbox": outbox, "seq": seq, "inputs_json": inputs_json});
        let reply = self.write(
            "POST",
            &flow_path(routes::FLOW_DRY_RUN, &project, &flow.name),
            body,
        )?;
        self.emit(reply, |reply: &FlowDryRunReply| text::dry_run(reply))?;
        Ok(())
    }

    fn set_mode(&self, flow: &FlowName, mode: &str) -> Result<(), String> {
        let project = self.project_of(flow)?;
        let reply = self.write(
            "PUT",
            &flow_path(routes::FLOW_SETTINGS, &project, &flow.name),
            json!({"mode": mode}),
        )?;
        self.emit(reply, text::settings)?;
        Ok(())
    }

    /// Approve exactly the version the user reviewed, named by its review hash (the source and
    /// every file it loads): the daemon refuses when either changed, so a replacement made
    /// before or during the review is never approved in its place, and when one does not parse.
    fn approve(&self, flow: &FlowName, hash: Option<&str>) -> Result<(), String> {
        let hash = hash.map(str::trim).unwrap_or_default();
        if hash.is_empty() {
            return Err(format!(
                "flow approve needs --hash HASH, the review hash `slopctl flow show {}` prints for the version you reviewed.",
                flow.name
            ));
        }
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!(
                "`{hash}` is not a full review hash; pass the 64-character `review` hash `slopctl flow show {}` prints.",
                flow.name
            ));
        }
        let project = self.project_of(flow)?;
        let reply = send(
            self.endpoint,
            self.session,
            "PUT",
            &flow_path(routes::FLOW_SETTINGS, &project, &flow.name),
            Some(json!({"approved": true, "approved_hash": hash})),
            TIMEOUTS,
        );
        match reply {
            Ok(value) => {
                self.emit(value, |summary: &FlowSummary| {
                    format!("Approved {hash}. {}", text::settings(summary))
                })?;
                Ok(())
            }
            Err(error) if error.kind == FailureKind::Refused(409) => Err(format!(
                "Nothing approved for flow {} at {hash}: {} Review it again with `slopctl flow show {}`.",
                flow.name, error.message, flow.name
            )),
            Err(error) => Err(error.message),
        }
    }

    fn start(&self, project: Option<String>, words: &[String]) -> Result<(), String> {
        let (flow, rest) = split_name(project, words)?;
        let flags = parse_flags(rest)?;
        let project = self.project_of(&flow)?;
        let inputs_json = self.inputs(&project, &flow.name, flags, Required::All)?;
        let reply = self.write(
            "POST",
            &flow_path(routes::FLOW_START, &project, &flow.name),
            json!({"inputs_json": inputs_json, "dry_run": false}),
        )?;
        let run: RunSummary = self.emit(reply, text::run_summary)?;
        if !self.json_output {
            outln!("next      slopctl flow run show {}", one_line(&run.id));
        }
        Ok(())
    }

    /// Runs as the daemon filters them by project, flow name and liveness.
    fn runs(&self, project: Option<&str>, name: Option<&str>, live: bool) -> Result<(), String> {
        let path = filtered(
            routes::FLOW_RUNS,
            &[
                ("project", project),
                ("flow", name),
                ("live", live.then_some("true")),
            ],
        );
        let reply = self.get(&path)?;
        self.emit(reply, |reply: &RunsReply| text::run_list(&reply.runs))?;
        Ok(())
    }

    fn run_show(&self, id: &str) -> Result<(), String> {
        let reply = self.get(&run_path(id))?;
        self.emit(reply, |detail: &RunDetail| text::run_detail(detail))?;
        Ok(())
    }

    fn run_action(&self, id: &str, action: &str, agent: Option<&str>) -> Result<(), String> {
        let reply = self.write(
            "POST",
            &run_path(id),
            json!({"action": action, "agent": agent}),
        )?;
        self.emit(reply, text::run_summary)?;
        Ok(())
    }
}

/// Exit 1 when the check found errors or tests failed, after the report is printed.
fn check_verdict(reply: &FlowCheckReply, name: &str) -> Result<(), String> {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match text::check_failures(reply) {
        (0, 0) => Ok(()),
        (errors, 0) => Err(format!(
            "flow {name}: {}",
            plural(errors, "error", "errors")
        )),
        (0, failed) => Err(format!(
            "flow {name}: {}",
            plural(failed, "failed test", "failed tests")
        )),
        (errors, failed) => Err(format!(
            "flow {name}: {}, {}",
            plural(errors, "error", "errors"),
            plural(failed, "failed test", "failed tests")
        )),
    }
}

/// `board:42` into the outbox and sequence number of a recorded event.
pub(super) fn parse_event(event: &str) -> Result<(String, u64), String> {
    let usage =
        || format!("--event takes OUTBOX:SEQ, such as board:42 or workspace:7, not `{event}`.");
    let (outbox, seq) = event.split_once(':').ok_or_else(usage)?;
    if !matches!(outbox, "board" | "workspace") {
        return Err(usage());
    }
    let seq = seq.parse::<u64>().map_err(|_error| usage())?;
    Ok((outbox.to_owned(), seq))
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
