//! The boundary between the engine (`flows::engine`, M2) and the daemon effects behind each API
//! call (`flows::executor`, M3). The engine owns replay, journaling, waits and guards; an
//! [`Executor`] owns what one call does to the workspace and how a wait is re-checked.
//!
//! Contract: `execute` is called at most once per journal entry (the engine records `started`
//! before and the outcome after). Expected failures are values (`RebaseResult { ok: false }`);
//! `Outcome::Error` raises in the script and fails the run unless the call says otherwise.

use std::future::Future;

use serde_json::Value as Json;

use super::api::call::Call;
use super::engine::evaluate::Place;
use super::events::{Actor, WorkspaceEvent};
use super::store::{FlowMode, Outcome, WaitSpec};

/// Who and where a call runs as. Built by the engine per step from the run row and the
/// run's grant.
#[derive(Clone, Debug)]
pub(crate) struct RunContext {
    pub(crate) run: String,
    pub(crate) project: String,
    pub(crate) flow: String,
    /// The run's own identity: `Actor::Run`, labelled `flow:NAME#RUN` on board activity, task
    /// senders and worker parents.
    pub(crate) actor: Actor,
    /// The `limits()` the run pinned at its start (`None` for a run from before limits were
    /// pinned): a queued worker spawn reads its grant at dispatch within these.
    pub(crate) limits: Option<super::api::decl::LimitsSpec>,
    /// Full permissions in the project, narrowed by the pinned `limits()`.
    pub(crate) permissions: crate::config::AgentPermissions,
    /// Commands `host.run` may execute (the pinned `limits(host_commands=)`).
    pub(crate) host_commands: Vec<String>,
    /// `DryRun`: reads execute, writes return a placeholder value and touch nothing.
    pub(crate) mode: FlowMode,
    /// After `run reassign`: replaces the run's `agent` input as task recipient.
    pub(crate) agent_override: Option<Json>,
    /// Journal index of the call being executed or checked. With `run`, the idempotency key of
    /// repeatable writes (board edits), so a retried call after a crash does not apply twice.
    pub(crate) index: u32,
    /// Where the executed call is in the flow's source: the same for each repeat of a call in
    /// a loop, unlike `index`. `None` outside `execute`, or when its journal entry has none.
    pub(crate) place: Option<Place>,
    /// Deadline of the parked call during a wait re-check.
    pub(crate) wait_deadline_ms: Option<u64>,
    pub(crate) now_ms: u64,
}

/// What executing a call produced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Executed {
    /// Finished now: journal the outcome and evaluate again.
    Done(Outcome),
    /// The call's effect happened (a task was sent, a decision asked) and the run now waits.
    /// `effect` is recorded in the waits row so a restart does not repeat the effect.
    Wait {
        spec: WaitSpec,
        deadline_ms: Option<u64>,
        effect: Json,
    },
}

/// Re-checks of a parked wait.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Checked {
    /// Failed to read state. Retry even when the deadline has passed.
    Unavailable,
    /// Still waiting.
    Pending,
    /// Satisfied: this outcome becomes the waiting call's journal result.
    Ready(Outcome),
}

pub(crate) trait Executor: Send + Sync {
    /// Executes one call not yet in the journal.
    fn execute(&self, ctx: &RunContext, call: &Call) -> impl Future<Output = Executed> + Send;

    /// Re-checks a wait: on a matching event (`event` set) or on the maintenance tick (None;
    /// deadlines are the engine's: past `deadline_ms` it records a timeout itself).
    /// `call` is the waiting call (its name and arguments shape the result: `task.wait` vs
    /// `worker.result`, `run.wait` vs `run.result`, group order).
    fn check(
        &self,
        ctx: &RunContext,
        call: &Call,
        spec: &WaitSpec,
        event: Option<&WorkspaceEvent>,
    ) -> impl Future<Output = Checked> + Send;

    /// The deadline of a wait that returns on a timeout (`Call::returns_on_timeout`) passed:
    /// what it waited for as it stands now, `error` in each unfinished part. Whatever ended
    /// since the last check keeps its result. `Pending`: nothing to return, so the timeout is
    /// the call's error.
    fn expire(
        &self,
        ctx: &RunContext,
        call: &Call,
        spec: &WaitSpec,
        error: &str,
    ) -> impl Future<Output = Checked> + Send;

    /// Whether a recorded-as-started call may be retried automatically after a crash (reads,
    /// idempotent board edits). Others make the run `uncertain`.
    fn repeatable(&self, call: &Call) -> bool;

    /// The engine recorded a timeout for a wait on `spec`: ends the work that only this wait
    /// was for.
    fn timed_out(&self, spec: &WaitSpec) -> impl Future<Output = ()> + Send;

    /// Withdraws what a cancelled run left open: its decisions, its unfinished checks and the
    /// unfinished tasks it sent.
    fn cancel(&self, ctx: &RunContext) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Child runs, owned by the engine (M2) and used by the executor (M3) for `flows.start`,
/// `run.wait`, `run.result` and the run half of `wait_any`/`wait_all`.
pub(crate) trait ChildRuns: Send + Sync {
    /// Starts `flow` in the parent's project with `inputs` (by name), caused by the parent run:
    /// the result is a `Run` value, or an error (unknown flow, invalid input, live key, limits).
    fn start(
        &self,
        ctx: &RunContext,
        flow: &str,
        inputs: &Json,
    ) -> impl Future<Output = Outcome> + Send;

    /// The child's final outcome once it ended (`RunOutcome` value: id, status, ok, value,
    /// error), None while it is live. Unknown run, or one of another project than the calling
    /// run's (`ctx`): an error outcome.
    fn ended(&self, ctx: &RunContext, run: &str) -> impl Future<Output = Option<Outcome>> + Send;
}
