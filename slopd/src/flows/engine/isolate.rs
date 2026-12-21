//! Evaluation isolation (`priv/notes/flows-contracts.md`, "Evaluation isolation"): flow text
//! never runs in the daemon process. Starlark builtins allocate or loop inside one operation
//! (`[0] * 2000000000`), so no in-process budget bounds them; a child process does.
//!
//! The daemon's side builds an [`EvalRequest`] and runs `slopd flows-eval` (a hidden
//! subcommand dispatched in `main` before the runtime starts) with the request on stdin. The
//! child ([`serve`]) limits itself (`RLIMIT_AS`, `RLIMIT_CPU`) before reading anything, runs
//! the request in this process's engine (`super::check`, `super::testing`,
//! `super::evaluate`) and writes the reply on stdout after [`REPLY_MARKER`]. The parent kills
//! the child's process group at [`EVAL_DEADLINE`] and caps what it reads. A killed, over-limit
//! or crashed child becomes a diagnostic or a failed step; the daemon never fails with it.
//!
//! The live workspace checks need daemon state, so they stay in the parent and run on the
//! call sites the child returns (`check::finish_check`).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::check::{
    self, CheckReport, CheckRequest, CheckedText, Diagnostic, Range, Severity, Stage,
    WorkspaceChecks,
};
use super::evaluate::{Evaluation, Limits, Sources, Step, evaluate_with};
use super::replay::Replay;
use super::runs::JournalEntry;
use super::testing::{TestFileError, TestResult, run_tests};
use crate::flows::api::call::Call;
use crate::flows::store::{JournalState, Outcome};
use crate::process::{CaptureLimits, TimedOut, run_bounded_with_stdin};

/// The hidden subcommand: `slopd flows-eval`.
pub(crate) const SUBCOMMAND: &str = "flows-eval";

/// Address space of a child: the binary, the heap and every value a flow builds.
pub(crate) const EVAL_MEMORY: u64 = 1 << 30;
/// CPU seconds of a child (`RLIMIT_CPU`: SIGXCPU, then SIGKILL one second later).
const EVAL_CPU_SECONDS: u64 = 10;
/// Wall-clock life of a child; the parent kills its process group then.
pub(crate) const EVAL_DEADLINE: Duration = Duration::from_secs(10);
/// The most reply the parent reads; a larger one (huge call arguments) is refused.
const REPLY_LIMIT: usize = 64 << 20;
const STDERR_LIMIT: usize = 16 << 10;

/// Precedes the reply (one line of JSON), so output before it (a test harness's banner, on
/// the same line too) is skipped.
const REPLY_MARKER: &str = "slopd-flows-eval-reply ";

/// How a step fails when its child did not reply (`Step::Failed`), and what a check reports.
pub(crate) const LIMIT_MESSAGE: &str = "evaluation exceeded its memory or time limit";

/// What a child evaluates.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum EvalRequest {
    /// The check stages up to the static workspace checks (`check::check_text`).
    Check {
        path: String,
        text: String,
        others: Sources,
    },
    /// A flow's test file, under the check's test limits.
    Tests {
        sources: Sources,
        entry: String,
        test_path: String,
        test_text: String,
    },
    /// One step of a run, replaying its journal.
    Step {
        sources: Sources,
        entry: String,
        inputs: Json,
        trigger_event: Option<Json>,
        journal: Vec<JournalRecord>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reply", rename_all = "snake_case")]
enum EvalReply {
    Check(CheckedText),
    Tests(Result<Vec<TestResult>, TestFileError>),
    Step(Evaluation),
}

/// A journal entry on the wire (`JournalState` is stored as text and has no serde form).
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct JournalRecord {
    idx: usize,
    call: Call,
    state: String,
    outcome: Option<Outcome>,
    line: Option<u32>,
    started_ms: u64,
    finished_ms: Option<u64>,
}

impl From<&JournalEntry> for JournalRecord {
    fn from(entry: &JournalEntry) -> Self {
        Self {
            idx: entry.idx,
            call: entry.call.clone(),
            state: entry.state.as_str().to_owned(),
            outcome: entry.outcome.clone(),
            line: entry.line,
            started_ms: entry.started_ms,
            finished_ms: entry.finished_ms,
        }
    }
}

impl TryFrom<JournalRecord> for JournalEntry {
    type Error = anyhow::Error;

    fn try_from(record: JournalRecord) -> anyhow::Result<Self> {
        let state = JournalState::parse(&record.state)
            .ok_or_else(|| anyhow::anyhow!("unknown journal state `{}`", record.state))?;
        Ok(Self {
            idx: record.idx,
            call: record.call,
            state,
            outcome: record.outcome,
            line: record.line,
            started_ms: record.started_ms,
            finished_ms: record.finished_ms,
        })
    }
}

// ── The daemon's side ──────────────────────────────────────────────────

/// The check pipeline with flow text evaluated in children: the check stages in one, the
/// tests (when asked and the text parses) in another, then the live checks here.
pub(crate) async fn check_isolated(
    request: &CheckRequest<'_>,
    workspace: &(dyn WorkspaceChecks + Sync),
) -> CheckReport {
    let asked = EvalRequest::Check {
        path: request.path.to_owned(),
        text: request.text.to_owned(),
        others: request.others.clone(),
    };
    let checked = match run_child(&asked, EVAL_DEADLINE).await {
        Ok(EvalReply::Check(checked)) => checked,
        Ok(other) => return stopped_check(request, &unexpected(&other)),
        Err(message) => return stopped_check(request, &message),
    };
    let tests = match (request.run_tests, request.test_text, &checked.facts) {
        (true, Some(test_text), Some(_)) => {
            let mut sources = request.others.clone();
            sources.insert(request.path.to_owned(), request.text.to_owned());
            Some(run_tests_isolated(&sources, request.path, test_text).await)
        }
        _ => None,
    };
    check::finish_check(request.path, checked, tests, workspace)
}

/// The flow `entry`'s test file in a child; a child that did not reply is a test-file error.
pub(crate) async fn run_tests_isolated(
    sources: &Sources,
    entry: &str,
    test_text: &str,
) -> Result<Vec<TestResult>, TestFileError> {
    let asked = EvalRequest::Tests {
        sources: sources.clone(),
        entry: entry.to_owned(),
        test_path: check::test_path(entry),
        test_text: test_text.to_owned(),
    };
    match run_child(&asked, EVAL_DEADLINE).await {
        Ok(EvalReply::Tests(result)) => result,
        Ok(other) => Err(TestFileError {
            message: unexpected(&other),
            line: None,
        }),
        Err(message) => Err(TestFileError {
            message,
            line: None,
        }),
    }
}

/// One step of a run in a child: [`super::evaluate::evaluate`] over a [`Replay`] of
/// `journal`. The engine loop (M2 wave 2) journals what it returns. A child that did not reply
/// is a failed step with [`LIMIT_MESSAGE`].
pub(crate) async fn evaluate_isolated(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    journal: &[JournalEntry],
) -> Evaluation {
    let asked = EvalRequest::Step {
        sources: sources.clone(),
        entry: entry.to_owned(),
        inputs: inputs.clone(),
        trigger_event: trigger_event.cloned(),
        journal: journal.iter().map(JournalRecord::from).collect(),
    };
    let message = match run_child(&asked, EVAL_DEADLINE).await {
        Ok(EvalReply::Step(evaluation)) => return evaluation,
        Ok(other) => unexpected(&other),
        Err(message) => message,
    };
    Evaluation {
        step: Step::Failed {
            message,
            line: None,
        },
        diverged: false,
        log: Vec::new(),
        declaration: None,
        loads: BTreeMap::new(),
        calls: 0,
        operations: 0,
        line: None,
    }
}

/// A check whose child did not reply: one error, and a summary of nothing.
fn stopped_check(request: &CheckRequest, message: &str) -> CheckReport {
    let checked = CheckedText {
        report: CheckReport {
            diagnostics: vec![Diagnostic::new(
                Severity::Error,
                Stage::Workspace,
                "evaluation-limit",
                request.path,
                Range::default(),
                message.to_owned(),
            )],
            tests: Vec::new(),
            summary: check::check_text(request.path, "", &Sources::new())
                .report
                .summary,
        },
        facts: None,
    };
    let mut report = check::finish_check(request.path, checked, None, &check::NoWorkspaceChecks);
    report.summary.hash = super::evaluate::sha256_hex(request.text);
    report
}

fn unexpected(reply: &EvalReply) -> String {
    format!("the evaluation process answered the wrong request: {reply:?}")
}

/// Runs `request` in a child; `Err` is the message for a child that did not reply.
async fn run_child(request: &EvalRequest, deadline: Duration) -> Result<EvalReply, String> {
    let input = serde_json::to_vec(request)
        .map_err(|error| format!("encoding the evaluation request: {error}"))?;
    let mut command = child_command();
    let output = match run_bounded_with_stdin(
        &mut command,
        &input,
        deadline,
        CaptureLimits {
            stdout: REPLY_LIMIT,
            stderr: STDERR_LIMIT,
        },
    )
    .await
    {
        Ok(output) => output,
        Err(error) if error.is::<TimedOut>() => {
            return Err(format!(
                "{LIMIT_MESSAGE}: no result within {} s",
                deadline.as_secs()
            ));
        }
        Err(error) => return Err(format!("{LIMIT_MESSAGE}: {error:#}")),
    };
    if output.stdout_truncated {
        return Err(format!(
            "the evaluation's result is larger than {} MiB",
            REPLY_LIMIT >> 20
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let reply = stdout
        .find(REPLY_MARKER)
        .and_then(|at| stdout.get(at.saturating_add(REPLY_MARKER.len())..))
        .and_then(|rest| rest.lines().next());
    let Some(reply) = reply else {
        // No reply: the memory or CPU limit (an allocation failure aborts), or a crash.
        let stderr = String::from_utf8_lossy(&output.stderr);
        // The first line says why ("memory allocation of N bytes failed"); notes follow.
        let why = stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with("note:"));
        return Err(match why {
            Some(why) => format!("{LIMIT_MESSAGE} ({}: {why})", output.status),
            None => format!("{LIMIT_MESSAGE} ({})", output.status),
        });
    };
    serde_json::from_str(reply).map_err(|error| format!("reading the evaluation's result: {error}"))
}

/// `slopd flows-eval`, from the running binary even after an upgrade replaced its file. A
/// cleared environment keeps tokens and endpoints out of the child.
#[cfg(not(test))]
fn child_command() -> tokio::process::Command {
    let mut command = tokio::process::Command::new(own_binary());
    command.arg(SUBCOMMAND).env_clear();
    command
}

/// Unit tests run in the test binary, which has no `slopd` subcommands: the child is that
/// binary running only `tests::flows_eval_child`, which serves the request.
#[cfg(test)]
fn child_command() -> tokio::process::Command {
    let mut command = tokio::process::Command::new(own_binary());
    command
        .args([
            "--exact",
            "flows::engine::isolate::tests::flows_eval_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env(CHILD_ENV, "1");
    command
}

/// Set in a test child (`tests::flows_eval_child`).
#[cfg(test)]
const CHILD_ENV: &str = "SLOPD_FLOWS_EVAL_CHILD";

fn own_binary() -> std::path::PathBuf {
    let proc = std::path::Path::new("/proc/self/exe");
    if proc.exists() {
        return proc.to_path_buf();
    }
    std::env::current_exe().unwrap_or_else(|_| proc.to_path_buf())
}

// ── The child's side ───────────────────────────────────────────────────

/// `slopd flows-eval`: limit this process, read one request from stdin, write the reply.
/// Called from `main` before any runtime or thread starts.
pub(crate) fn serve() -> anyhow::Result<()> {
    limit_self()?;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: EvalRequest = serde_json::from_str(&input)?;
    drop(input);
    let reply = answer(request)?;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(REPLY_MARKER.as_bytes())?;
    serde_json::to_writer(&mut stdout, &reply)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

fn limit_self() -> anyhow::Result<()> {
    use nix::sys::resource::{Resource, setrlimit};
    setrlimit(Resource::RLIMIT_AS, EVAL_MEMORY, EVAL_MEMORY)?;
    setrlimit(
        Resource::RLIMIT_CPU,
        EVAL_CPU_SECONDS,
        EVAL_CPU_SECONDS.saturating_add(1),
    )?;
    Ok(())
}

fn answer(request: EvalRequest) -> anyhow::Result<EvalReply> {
    Ok(match request {
        EvalRequest::Check { path, text, others } => {
            EvalReply::Check(check::check_text(&path, &text, &others))
        }
        EvalRequest::Tests {
            sources,
            entry,
            test_path,
            test_text,
        } => EvalReply::Tests(run_tests(
            &sources,
            &entry,
            &test_path,
            &test_text,
            check::test_limits(),
        )),
        EvalRequest::Step {
            sources,
            entry,
            inputs,
            trigger_event,
            journal,
        } => {
            let journal = journal
                .into_iter()
                .map(JournalEntry::try_from)
                .collect::<anyhow::Result<Vec<_>>>()?;
            let replay = Replay::new(&journal);
            EvalReply::Step(evaluate_with(
                &sources,
                &entry,
                &inputs,
                trigger_event.as_ref(),
                &replay,
                Limits::default(),
            ))
        }
    })
}

#[cfg(test)]
#[path = "isolate_tests.rs"]
mod tests;
