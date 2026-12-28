//! Evaluation isolation (`priv/notes/flows-contracts.md`, "Evaluation isolation"): flow text
//! never runs in the daemon process. Starlark builtins allocate or loop inside one operation
//! (`[0] * 2000000000`), so no in-process budget bounds them; a child process does.
//!
//! The daemon's side builds an [`EvalRequest`] and runs `slopd flows-eval` (a hidden
//! subcommand dispatched in `main` before the runtime starts) with the request on stdin. The
//! child ([`serve`]) limits itself (`RLIMIT_AS`, `RLIMIT_CPU`) before reading anything, runs
//! the request in this process's engine (`super::check`, `super::testing`,
//! `super::evaluate`) and writes the reply on stdout after [`REPLY_MARKER`]. The parent kills
//! the child's process group at [`EVAL_DEADLINE`] and caps what it reads. At most
//! [`max_children`] children run at once, so concurrent checks and steps cannot exhaust the
//! host's memory or processes; a request that finds no free slot within its deadline is turned
//! away as busy.
//!
//! A child that fails is one of three things ([`ChildFailure`]). `Limit`: the flow's evaluation
//! was killed, went over a limit or crashed; a check reports it and a step fails with it.
//! `Unavailable`: the host could not run the evaluation (busy, spawn or pipe failure); a
//! check says to try again and a step is retried, never failed. `TimedOut`: as `Limit`, but the
//! host's load may be the cause, so a kept result of it is read again later ([`Kept`]). A reply that does not decode
//! is `Limit`: the same request would give it again. Values never nest deeper than
//! `MAX_VALUE_DEPTH` (refused in the child where they are made, and in step requests here),
//! so replies and requests stay within serde_json's decoding limit.
//!
//! The live workspace checks need daemon state, so they stay in the parent and run on the
//! call sites the child returns (`check::finish_check`).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::MAX_REQUEST_BYTES;
use super::check::{
    self, CheckReport, CheckRequest, CheckedText, Diagnostic, Range, Severity, Stage,
    WorkspaceChecks,
};
use super::evaluate::{
    Evaluation, Limits, Place, Sources, Step, call_too_deep, evaluate_with, larger_than, too_deep,
    too_deep_message,
};
use super::replay::Replay;
use super::runs::JournalEntry;
use super::testing::{TestFileError, TestResult, run_tests};
use crate::flows::api::call::Call;
use crate::flows::library::{Loads, parse_loads};
use crate::flows::store::{JournalState, Outcome};
use crate::process::{CaptureLimits, TimedOut, run_bounded_with_stdin_until_exit};
use crate::shared::wire::FlowDiagram;
use std::os::unix::process::ExitStatusExt;

/// The hidden subcommand: `slopd flows-eval`.
pub(crate) const SUBCOMMAND: &str = "flows-eval";

/// Address space of a child: the binary, the heap and every value a flow builds.
pub(crate) const EVAL_MEMORY: u64 = 1 << 30;
/// CPU seconds of a child (`RLIMIT_CPU`: SIGXCPU, then SIGKILL one second later).
const EVAL_CPU_SECONDS: u64 = 10;
/// Stack of the thread that evaluates, inside [`EVAL_MEMORY`].
const EVAL_STACK: usize = 64 << 20;
/// Wall-clock life of a child; the parent kills its process group then.
pub(crate) const EVAL_DEADLINE: Duration = crate::clock::budget(Duration::from_secs(10));
/// The most reply the parent reads; a larger one (huge call arguments) is refused.
const REPLY_LIMIT: usize = 64 << 20;
const STDERR_LIMIT: usize = 16 << 10;

/// The child's exit code when it failed before evaluating (`EX_TEMPFAIL`): setting its
/// limits, reading or decoding the request, or starting its thread. Always `Unavailable`.
pub(crate) const SETUP_FAILED: i32 = 75;

/// Precedes the reply (one line of JSON), so output before it (a test harness's banner, on
/// the same line too) is skipped.
const REPLY_MARKER: &str = "slopd-flows-eval-reply ";

/// How a step fails when its child did not reply (`Step::Failed`), and what a check reports.
pub(crate) const LIMIT_MESSAGE: &str = "evaluation exceeded its memory or time limit";
/// What a check reports when no child slot frees up within the deadline.
pub(crate) const BUSY_MESSAGE: &str = "evaluation busy, try again";

/// Children that may run at once: the CPU count, at most 4 (each may take 1 GiB).
pub(crate) fn max_children() -> usize {
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(4)
}

/// The process-wide child slots.
static SLOTS: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(max_children()));

/// Why a child gave no usable reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ChildFailure {
    /// The evaluation was killed (CPU, a signal while reading its request), went
    /// over its memory limit, crashed, exited without a reply, replied too much or
    /// undecodably, or its request is over `MAX_REQUEST_BYTES`: the flow's doing.
    Limit(String),
    /// No reply within the wall-clock deadline: the flow's doing, or a host too loaded to run
    /// it. A step fails with it, and a check reports it, but what is kept of it is read again
    /// ([`Kept`]).
    TimedOut(String),
    /// The host could not run it: no free slot in time, a spawn or pipe failure, a child that
    /// exited with [`SETUP_FAILED`], or one that stopped reading its request without being
    /// killed. Nothing is known about the flow; try again later.
    Unavailable(String),
}

/// A child's result kept across reads. One whose child ran out of time is good only for a
/// while: a loaded host would otherwise condemn the file until it is edited. The wait doubles,
/// so a file that always takes too long does not keep a child slot busy.
#[derive(Debug)]
pub(crate) struct Kept<T> {
    result: T,
    /// After a timeout: when to read it again, and the wait that led there.
    retry: Option<(Instant, Duration)>,
}

impl<T> Kept<T> {
    const FIRST_WAIT: Duration = Duration::from_secs(30);
    const LONGEST_WAIT: Duration = Duration::from_secs(3600);

    /// What to keep of `result`, read at `now`, and what was kept meanwhile. A timeout does not
    /// replace a result that is still good: another reader of the same text left it, and either
    /// knows more or has already counted this wait.
    pub(crate) fn next(previous: Option<Self>, result: T, timed_out: bool, now: Instant) -> Self {
        if !timed_out {
            return Self {
                result,
                retry: None,
            };
        }
        let wait = match previous {
            Some(good) if good.get(now).is_some() => return good,
            Some(Self {
                retry: Some((_, wait)),
                ..
            }) => wait.saturating_mul(2).min(Self::LONGEST_WAIT),
            _ => Self::FIRST_WAIT,
        };
        Self {
            result,
            retry: Some((now + wait, wait)),
        }
    }

    pub(crate) fn result(&self) -> &T {
        &self.result
    }

    /// The result while it is good; None once it is to be read again.
    pub(crate) fn get(&self, now: Instant) -> Option<&T> {
        self.retry
            .is_none_or(|(at, _)| now < at)
            .then_some(&self.result)
    }
}

/// [`evaluate_isolated`] could not evaluate; the engine retries the step later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EvalUnavailable(pub(crate) String);

impl std::error::Error for EvalUnavailable {}

impl std::fmt::Display for EvalUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How children run: the slots they take, their deadline and the program. Production uses
/// [`Runner::shared`]; tests swap in their own slots or an unrunnable program.
pub(crate) struct Runner<'s> {
    slots: &'s Semaphore,
    deadline: Duration,
    program: PathBuf,
}

impl Runner<'static> {
    fn shared() -> Self {
        Self {
            slots: &SLOTS,
            deadline: EVAL_DEADLINE,
            program: own_binary(),
        }
    }
}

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
    /// What each file `load()`s (`library::parse_loads`), by path.
    Loads { files: Sources },
    /// The child's own resource limits, for tests.
    #[cfg(test)]
    Limits,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reply", rename_all = "snake_case")]
enum EvalReply {
    Check(CheckedText),
    Tests(Result<Vec<TestResult>, TestFileError>),
    Step(Evaluation),
    Loads(BTreeMap<String, Loads>),
    /// `(resource, soft, hard)`.
    #[cfg(test)]
    Limits(Vec<(String, u64, u64)>),
}

/// A journal entry on the wire (`JournalState` is stored as text and has no serde form).
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct JournalRecord {
    idx: usize,
    call: Call,
    state: String,
    outcome: Option<Outcome>,
    place: Option<Place>,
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
            place: entry.place.clone(),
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
            place: record.place,
            started_ms: record.started_ms,
            finished_ms: record.finished_ms,
        })
    }
}

// ── The daemon's side ──────────────────────────────────────────────────

/// The check pipeline with flow text evaluated in children: the check stages in one, the
/// tests (when asked and the text parses) in another, then the live checks here. The store
/// runs the parts itself (`check_parts_isolated`), to answer an unsettled check as
/// unavailable.
#[cfg(test)]
pub(crate) async fn check_isolated(
    request: &CheckRequest<'_>,
    workspace: &(dyn WorkspaceChecks + Sync),
) -> CheckReport {
    check_with(&Runner::shared(), request, workspace).await
}

#[cfg(test)]
async fn check_with(
    runner: &Runner<'_>,
    request: &CheckRequest<'_>,
    workspace: &(dyn WorkspaceChecks + Sync),
) -> CheckReport {
    parts_with(runner, request)
        .await
        .finish(request.path, workspace)
}

/// The children's part of a check, not yet finished with the live workspace checks: the flow
/// store keeps it by the checked texts and finishes it against live configuration on every
/// read (`check::finish_check`).
#[derive(Clone, Debug)]
pub(crate) struct CheckParts {
    pub(crate) checked: CheckedText,
    pub(crate) tests: Option<Result<Vec<TestResult>, TestFileError>>,
    /// False when a child was unavailable (busy host, spawn or pipe failure): the result says
    /// nothing about the flow, so it must not be kept.
    pub(crate) settled: bool,
    /// A child ran out of time: a verdict, but one to check again later ([`Kept`]).
    pub(crate) timed_out: bool,
}

impl CheckParts {
    pub(crate) fn finish(
        self,
        path: &str,
        workspace: &(dyn WorkspaceChecks + Sync),
    ) -> CheckReport {
        check::finish_check(path, self.checked, self.tests, workspace)
    }
}

/// The check stages and, when asked and the text parses, the tests, each in a child.
pub(crate) async fn check_parts_isolated(request: &CheckRequest<'_>) -> CheckParts {
    parts_with(&Runner::shared(), request).await
}

async fn parts_with(runner: &Runner<'_>, request: &CheckRequest<'_>) -> CheckParts {
    let asked = EvalRequest::Check {
        path: request.path.to_owned(),
        text: request.text.to_owned(),
        others: request.others.clone(),
    };
    let checked = match runner.run(&asked).await {
        Ok(EvalReply::Check(checked)) => checked,
        Ok(other) => return stopped_parts(request, &unexpected(&other)),
        Err(failure) => return stopped_parts(request, &failure),
    };
    let (tests, failure) = match (request.run_tests, request.test_text, &checked.facts) {
        (true, Some(test_text), Some(_)) => {
            let mut sources = request.others.clone();
            sources.insert(request.path.to_owned(), request.text.to_owned());
            let (tests, failure) = test_parts(runner, &sources, request.path, test_text).await;
            (Some(tests), failure)
        }
        _ => (None, None),
    };
    CheckParts {
        checked,
        tests,
        settled: failure.as_ref().is_none_or(ChildFailure::settles),
        timed_out: matches!(failure, Some(ChildFailure::TimedOut(_))),
    }
}

/// The flow `entry`'s test file in a child; a child that did not reply is a test-file error.
#[expect(
    dead_code,
    reason = "the flow store's test route (M2 wave 2a) runs saved tests"
)]
pub(crate) async fn run_tests_isolated(
    sources: &Sources,
    entry: &str,
    test_text: &str,
) -> Result<Vec<TestResult>, TestFileError> {
    tests_with(&Runner::shared(), sources, entry, test_text).await
}

async fn tests_with(
    runner: &Runner<'_>,
    sources: &Sources,
    entry: &str,
    test_text: &str,
) -> Result<Vec<TestResult>, TestFileError> {
    test_parts(runner, sources, entry, test_text).await.0
}

/// The tests' results, and why their child gave none.
async fn test_parts(
    runner: &Runner<'_>,
    sources: &Sources,
    entry: &str,
    test_text: &str,
) -> (Result<Vec<TestResult>, TestFileError>, Option<ChildFailure>) {
    let asked = EvalRequest::Tests {
        sources: sources.clone(),
        entry: entry.to_owned(),
        test_path: check::test_path(entry),
        test_text: test_text.to_owned(),
    };
    let failure = match runner.run(&asked).await {
        Ok(EvalReply::Tests(result)) => return (result, None),
        Ok(other) => unexpected(&other),
        Err(failure) => failure,
    };
    (
        Err(TestFileError {
            message: failure.message(),
            line: None,
        }),
        Some(failure),
    )
}

/// One step of a run in a child: [`super::evaluate::evaluate`] over a [`Replay`] of
/// `journal`. The engine loop (M2 wave 2) journals what it returns: a child over its limits is
/// a failed step with [`LIMIT_MESSAGE`]. `Err` means the step was not evaluated (busy host,
/// spawn or pipe failure): retry it, never fail the run.
pub(crate) async fn evaluate_isolated(
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    journal: &[JournalEntry],
) -> Result<Evaluation, EvalUnavailable> {
    step_with(
        &Runner::shared(),
        sources,
        entry,
        inputs,
        trigger_event,
        journal,
    )
    .await
}

async fn step_with(
    runner: &Runner<'_>,
    sources: &Sources,
    entry: &str,
    inputs: &Json,
    trigger_event: Option<&Json>,
    journal: &[JournalEntry],
) -> Result<Evaluation, EvalUnavailable> {
    // The child could not decode values this deep; refusing them here fails the step with
    // the reason instead of an evaluation that can never run.
    if let Some(what) = too_deep_input(inputs, trigger_event, journal) {
        return Ok(failed_evaluation(format!(
            "{what} is a {}",
            too_deep_message()
        )));
    }
    let asked = EvalRequest::Step {
        sources: sources.clone(),
        entry: entry.to_owned(),
        inputs: inputs.clone(),
        trigger_event: trigger_event.cloned(),
        journal: journal.iter().map(JournalRecord::from).collect(),
    };
    let message = match runner.run(&asked).await {
        Ok(EvalReply::Step(evaluation)) => return Ok(evaluation),
        Ok(other) => return Err(EvalUnavailable(unexpected(&other).message())),
        Err(ChildFailure::Unavailable(message)) => return Err(EvalUnavailable(message)),
        Err(ChildFailure::Limit(message) | ChildFailure::TimedOut(message)) => message,
    };
    Ok(failed_evaluation(message))
}

/// What in a step's request nests deeper than `MAX_VALUE_DEPTH`, if anything.
fn too_deep_input(
    inputs: &Json,
    trigger_event: Option<&Json>,
    journal: &[JournalEntry],
) -> Option<String> {
    if too_deep(inputs) {
        return Some("a run input".to_owned());
    }
    if trigger_event.is_some_and(too_deep) {
        return Some("the trigger event".to_owned());
    }
    journal.iter().find_map(|entry| {
        let outcome = match &entry.outcome {
            Some(Outcome::Value(value)) => too_deep(value),
            _ => false,
        };
        (call_too_deep(&entry.call) || outcome)
            .then(|| format!("journal entry {} ({})", entry.idx, entry.call.name))
    })
}

/// A step that ran and failed without a position: the run fails with `message`.
fn failed_evaluation(message: String) -> Evaluation {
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
        place: None,
    }
}

/// What children read of files' loads.
#[derive(Debug, Default)]
pub(crate) struct LoadsRead {
    /// What each file loads, by path.
    pub(crate) loads: BTreeMap<String, Loads>,
    /// The files whose child ran out of time: counted as not parsing until read again.
    pub(crate) timed_out: BTreeSet<String>,
}

/// What each of `files` loads, read in children: one for all, and when that one stops on a
/// limit, one per file, so a file the parser cannot survive counts as not parsing (loading
/// every file) without hiding the others. A child that could not run is [`EvalUnavailable`]:
/// try again.
pub(crate) async fn loads_isolated(files: &Sources) -> Result<LoadsRead, EvalUnavailable> {
    loads_with(&Runner::shared(), files).await
}

async fn loads_with(runner: &Runner<'_>, files: &Sources) -> Result<LoadsRead, EvalUnavailable> {
    if files.len() > 1 {
        match loads_in_one(runner, files).await {
            Ok(loads) => {
                return Ok(LoadsRead {
                    loads,
                    timed_out: BTreeSet::new(),
                });
            }
            Err(failure) if !failure.settles() => return Err(EvalUnavailable(failure.message())),
            Err(_) => {}
        }
    }
    let mut read = LoadsRead::default();
    for (path, text) in files {
        let one = Sources::from([(path.clone(), text.clone())]);
        let loads = match loads_in_one(runner, &one).await {
            Ok(mut loads) => loads.remove(path).flatten(),
            Err(failure) if !failure.settles() => return Err(EvalUnavailable(failure.message())),
            Err(failure) => {
                if matches!(failure, ChildFailure::TimedOut(_)) {
                    read.timed_out.insert(path.clone());
                }
                None
            }
        };
        read.loads.insert(path.clone(), loads);
    }
    Ok(read)
}

/// The loads of `files` from one child.
async fn loads_in_one(
    runner: &Runner<'_>,
    files: &Sources,
) -> Result<BTreeMap<String, Loads>, ChildFailure> {
    let asked = EvalRequest::Loads {
        files: files.clone(),
    };
    match runner.run(&asked).await? {
        EvalReply::Loads(loads) => Ok(loads),
        other => Err(unexpected(&other)),
    }
}

/// The parts of a check whose child was unavailable (a busy host), for the flow store's tests.
#[cfg(test)]
pub(crate) fn unavailable_parts(request: &CheckRequest) -> CheckParts {
    stopped_parts(
        request,
        &ChildFailure::Unavailable("no free evaluation slot".to_owned()),
    )
}

/// A check whose child did not reply: one error saying why, and a summary of nothing.
fn stopped_parts(request: &CheckRequest, failure: &ChildFailure) -> CheckParts {
    let code = match failure {
        ChildFailure::Limit(_) | ChildFailure::TimedOut(_) => "evaluation-limit",
        ChildFailure::Unavailable(_) => "evaluation-unavailable",
    };
    let mut summary = check::check_text(request.path, "", &Sources::new())
        .report
        .summary;
    summary.hash = crate::digest::sha256_hex(request.text);
    CheckParts {
        checked: CheckedText {
            report: CheckReport {
                diagnostics: vec![Diagnostic::new(
                    Severity::Error,
                    Stage::Workspace,
                    code,
                    request.path,
                    Range::default(),
                    failure.message(),
                )],
                tests: Vec::new(),
                summary,
                // A stopped child drew nothing either.
                diagram: FlowDiagram::default(),
            },
            facts: None,
        },
        tests: None,
        settled: failure.settles(),
        timed_out: matches!(failure, ChildFailure::TimedOut(_)),
    }
}

/// A reply of the wrong kind: a protocol problem, not the flow's.
fn unexpected(reply: &EvalReply) -> ChildFailure {
    ChildFailure::Unavailable(format!(
        "the evaluation process answered the wrong request: {reply:?}"
    ))
}

impl ChildFailure {
    /// Whether it says something about the flow; otherwise the host could not run the child.
    fn settles(&self) -> bool {
        !matches!(self, ChildFailure::Unavailable(_))
    }

    fn message(&self) -> String {
        match self {
            ChildFailure::Limit(message) | ChildFailure::TimedOut(message) => message.clone(),
            ChildFailure::Unavailable(message) if message == BUSY_MESSAGE => message.clone(),
            ChildFailure::Unavailable(message) => {
                format!("evaluation unavailable, try again: {message}")
            }
        }
    }
}

impl Runner<'_> {
    /// Runs `request` in a child once a slot is free; the wait and the child each get the
    /// deadline. The slot is held until the child is reaped.
    async fn run(&self, request: &EvalRequest) -> Result<EvalReply, ChildFailure> {
        let slot = match tokio::time::timeout(self.deadline, self.slots.acquire()).await {
            Ok(Ok(slot)) => slot,
            Ok(Err(closed)) => return Err(ChildFailure::Unavailable(closed.to_string())),
            Err(_) => return Err(ChildFailure::Unavailable(BUSY_MESSAGE.to_owned())),
        };
        let reply = self.run_child(request).await;
        drop(slot);
        reply
    }

    async fn run_child(&self, request: &EvalRequest) -> Result<EvalReply, ChildFailure> {
        // Measured before it is built: a request this large would only grow with the run.
        if larger_than(request, MAX_REQUEST_BYTES) {
            return Err(ChildFailure::Limit(format!(
                "{LIMIT_MESSAGE}: its input (sources, inputs and journal) is larger than {} MiB",
                MAX_REQUEST_BYTES >> 20
            )));
        }
        let input = serde_json::to_vec(request).map_err(|error| {
            ChildFailure::Unavailable(format!("encoding the evaluation request: {error}"))
        })?;
        let mut command = child_command(&self.program);
        let output = match run_bounded_with_stdin_until_exit(
            &mut command,
            &input,
            self.deadline,
            CaptureLimits {
                stdout: REPLY_LIMIT,
                stderr: STDERR_LIMIT,
            },
        )
        .await
        {
            Ok(output) => output,
            Err(error) if error.is::<TimedOut>() => {
                return Err(ChildFailure::TimedOut(format!(
                    "{LIMIT_MESSAGE}: no result within {} s",
                    self.deadline.as_secs()
                )));
            }
            // Spawning or a pipe failed: the host's problem (EAGAIN, ENOMEM, a missing binary).
            Err(error) => {
                return Err(ChildFailure::Unavailable(format!(
                    "running the evaluation process: {error:#}"
                )));
            }
        };
        // The child could not start evaluating: the host's problem, whatever the request.
        if output.status.code() == Some(SETUP_FAILED) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let why = stderr.lines().map(str::trim).find(|line| !line.is_empty());
            return Err(ChildFailure::Unavailable(format!(
                "the evaluation process could not start: {}",
                why.unwrap_or("no reason given")
            )));
        }
        // The child stopped reading its request. Killed by a signal (the memory limit aborts):
        // the request's doing. Otherwise it went away for a reason of the host's.
        if output.stdin_broken && output.status.signal().is_none() {
            return Err(ChildFailure::Unavailable(format!(
                "the evaluation process closed its input early ({})",
                output.status
            )));
        }
        if output.stdout_truncated {
            return Err(ChildFailure::Limit(format!(
                "the evaluation's result is larger than {} MiB",
                REPLY_LIMIT >> 20
            )));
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
            return Err(ChildFailure::Limit(match why {
                Some(why) => format!("{LIMIT_MESSAGE} ({}: {why})", output.status),
                None => format!("{LIMIT_MESSAGE} ({})", output.status),
            }));
        };
        // The same request always gives the same undecodable reply: the flow's doing (a
        // value past a limit), so retrying would never end.
        serde_json::from_str(reply).map_err(|error| {
            ChildFailure::Limit(format!(
                "{LIMIT_MESSAGE}: its result could not be read: {error}"
            ))
        })
    }
}

/// `slopd flows-eval`, from the running binary even after an upgrade replaced its file. A
/// cleared environment keeps tokens and endpoints out of the child.
#[cfg(not(test))]
fn child_command(program: &std::path::Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command.arg(SUBCOMMAND).env_clear();
    command
}

/// Unit tests run in the test binary, which has no `slopd` subcommands: the child is that
/// binary running only `tests::flows_eval_child`, which serves the request.
#[cfg(test)]
fn child_command(program: &std::path::Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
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

fn own_binary() -> PathBuf {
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
    // Before the request is evaluated, a failure is the host's (a hard rlimit below ours, a
    // broken pipe, no thread): exit with SETUP_FAILED so the parent retries, not blames.
    let evaluating = match setup() {
        Ok(evaluating) => evaluating,
        Err(error) => {
            drop(writeln!(std::io::stderr(), "flows-eval setup: {error:#}"));
            std::process::exit(SETUP_FAILED);
        }
    };
    let reply = evaluating.join().map_err(|panic| {
        let why = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        anyhow::anyhow!("the evaluation panicked: {why}")
    })??;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(REPLY_MARKER.as_bytes())?;
    serde_json::to_writer(&mut stdout, &reply)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

/// Limits this process, reads the request and starts evaluating it.
fn setup() -> anyhow::Result<std::thread::JoinHandle<anyhow::Result<EvalReply>>> {
    limit_self()?;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: EvalRequest = serde_json::from_str(&input)?;
    drop(input);
    // Parsing, typechecking and value conversion recurse with nesting: a stack of its own,
    // the same whoever calls (a test harness thread has 2 MiB). Past it the child aborts,
    // which is a limit like any other.
    Ok(std::thread::Builder::new()
        .name("flows-eval".to_owned())
        .stack_size(EVAL_STACK)
        .spawn(move || answer(request))?)
}

fn limit_self() -> anyhow::Result<()> {
    use nix::sys::resource::{Resource, setrlimit};
    // No core dumps: an over-limit child dies by abort or SIGXCPU, and a core of up to 1 GiB
    // per keystroke would load the host's coredump handling.
    setrlimit(Resource::RLIMIT_CORE, 0, 0)?;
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
        EvalRequest::Loads { files } => EvalReply::Loads(
            files
                .iter()
                .map(|(path, text)| (path.clone(), parse_loads(path, text)))
                .collect(),
        ),
        #[cfg(test)]
        EvalRequest::Limits => {
            use nix::sys::resource::{Resource, getrlimit};
            let mut limits = Vec::new();
            for (name, resource) in [
                ("as", Resource::RLIMIT_AS),
                ("cpu", Resource::RLIMIT_CPU),
                ("core", Resource::RLIMIT_CORE),
            ] {
                let (soft, hard) = getrlimit(resource)?;
                limits.push((name.to_owned(), soft, hard));
            }
            EvalReply::Limits(limits)
        }
    })
}

#[cfg(test)]
#[path = "isolate_tests.rs"]
mod tests;
