//! `flows.start`, `run.wait` and `run.result`: child runs through the engine's
//! [`ChildRuns`]. The engine owns starting (keys, limits, chain depth) and run state; this
//! side shapes the waiting call's result.
use anyhow::{Result, anyhow};
use serde::Deserialize;
use serde_json::Value as Json;

use super::args::decode;
use super::{deadline, dry};
use crate::flows::api::call::Call;
use crate::flows::api::values::RunOutcome;
use crate::flows::exec::{Checked, ChildRuns, Executed, RunContext};
use crate::flows::store::{Outcome, WaitSpec};

pub(super) async fn execute<R: ChildRuns>(
    runs: &R,
    ctx: &RunContext,
    call: &Call,
) -> Result<Executed> {
    match call.name.as_str() {
        "flows.start" => start(runs, ctx, call).await,
        "run.wait" | "run.result" => wait(runs, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

#[derive(Deserialize)]
struct StartArgs {
    flow: String,
    #[serde(default)]
    inputs: Json,
}

async fn start<R: ChildRuns>(runs: &R, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: StartArgs = decode(call)?;
    let inputs = match args.inputs {
        Json::Null => Json::Object(serde_json::Map::new()),
        inputs => inputs,
    };
    Ok(Executed::Done(runs.start(ctx, &args.flow, &inputs).await))
}

#[derive(Deserialize)]
struct WaitArgs {
    run: String,
    #[serde(default)]
    timeout: Option<String>,
}

async fn wait<R: ChildRuns>(runs: &R, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: WaitArgs = decode(call)?;
    let deadline = deadline(ctx, args.timeout.as_deref())?;
    match ended(runs, ctx, &args.run).await {
        Some(outcome) => Ok(Executed::Done(shape(call, outcome))),
        None => Ok(Executed::Wait {
            spec: WaitSpec::Run { run: args.run },
            deadline_ms: deadline,
            effect: Json::Null,
        }),
    }
}

/// The child's final outcome (`RunOutcome`), None while it is live. A dry run's placeholder
/// child has ended as soon as it is asked.
pub(super) async fn ended<R: ChildRuns>(runs: &R, ctx: &RunContext, run: &str) -> Option<Outcome> {
    if let Some(outcome) = dry::run_outcome(run) {
        return Some(
            serde_json::to_value(outcome)
                .map_or_else(|error| Outcome::Error(error.to_string()), Outcome::Value),
        );
    }
    runs.ended(ctx, run).await
}

/// A child that is still live when the group that waits for it runs out of time.
pub(super) fn unfinished(run: &str, error: &str) -> Result<Json> {
    Ok(serde_json::to_value(RunOutcome {
        id: run.to_owned(),
        status: "running".to_owned(),
        ok: false,
        value: Json::Null,
        error: Some(error.to_owned()),
    })?)
}

/// `run.result` answers the child's value, or raises unless it ended done; `run.wait` and
/// group waits answer the `RunOutcome`.
pub(super) fn shape(call: &Call, outcome: Outcome) -> Outcome {
    let Outcome::Value(json) = outcome else {
        return outcome;
    };
    if call.name != "run.result" {
        return Outcome::Value(json);
    }
    match serde_json::from_value::<RunOutcome>(json) {
        Ok(child) if child.ok => Outcome::Value(child.value),
        Ok(child) => Outcome::Error(format!(
            "child run {} ended {}{}",
            child.id,
            child.status,
            child
                .error
                .map(|error| format!(": {error}"))
                .unwrap_or_default()
        )),
        Err(error) => Outcome::Error(format!("child run outcome does not decode: {error}")),
    }
}

pub(super) async fn check<R: ChildRuns>(
    runs: &R,
    ctx: &RunContext,
    call: &Call,
    run: &str,
) -> Checked {
    match ended(runs, ctx, run).await {
        Some(outcome) => Checked::Ready(shape(call, outcome)),
        None => Checked::Pending,
    }
}

#[cfg(test)]
#[path = "runs_tests.rs"]
mod tests;
