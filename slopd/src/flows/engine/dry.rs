//! `POST /api/flows/:project/:name/dry-run`: one dry run of a saved flow against a recorded
//! event (or none), answered with the calls it would make. Nothing is stored: no run row, no
//! journal, no counters, no events. The journal lives in memory; reads execute for real and
//! writes answer the executor's placeholders (`RunContext.mode = DryRun`). It stops at the
//! first wait a placeholder cannot satisfy, at the end of `main`, or at a failure.

use std::sync::Arc;

use serde_json::Value as Json;

use super::meta::RunMeta;
use super::runs::{JournalEntry, RunRow};
use super::service::Engine;
use super::starts::{Admissible, StartError, Starter};
use super::step::context;
use super::{MAX_JOURNAL, evaluate::Step};
use crate::flows::events::{Actor, Outbox};
use crate::flows::exec::{Executed, Executor};
use crate::flows::store::{FlowMode, JournalState, RunStatus, RunTrigger};

/// A dry run to make.
#[derive(Clone, Debug)]
pub(crate) struct DryRunRequest {
    pub(crate) project: String,
    pub(crate) flow: String,
    /// The recorded trigger event, by outbox and sequence.
    pub(crate) event: Option<(Outbox, i64)>,
    pub(crate) inputs: Json,
    pub(crate) caller_agent: Option<String>,
    /// Who asks: authorized against the snapshot the dry run evaluates.
    pub(crate) starter: Starter,
}

/// What a dry run did.
#[derive(Clone, Debug)]
pub(crate) struct DryRunReport {
    /// The calls in order; the last is `started` without an outcome when the run stopped at a
    /// wait.
    pub(crate) calls: Vec<JournalEntry>,
    /// `done`, `failed` or `waiting`.
    pub(crate) outcome: &'static str,
    pub(crate) error: String,
    pub(crate) log: Vec<String>,
}

impl<X: Executor + 'static> Engine<X> {
    pub(crate) async fn dry_run(
        self: &Arc<Self>,
        request: DryRunRequest,
    ) -> Result<DryRunReport, StartError> {
        let Admissible {
            flow,
            declaration,
            grant,
        } = self
            .admissible(&request.project, &request.flow, &request.starter)
            .await?;
        may_dry_run(&flow, &request.starter)?;
        let now = self.host.now_ms();
        let row = dry_row(&flow, now);
        let mut ctx = context(&row, grant, now);
        let inputs = Json::Object(
            self.resolve_inputs(
                &ctx,
                &declaration,
                &request.inputs,
                request.caller_agent.as_deref(),
            )
            .await?,
        );
        let event = match request.event {
            Some((outbox, seq)) => Some(
                self.recorded_event(&ctx, &flow.project, outbox, seq)
                    .await?,
            ),
            None => None,
        };
        let meta = RunMeta {
            event,
            wall_ms: None,
            limits: Some(declaration.limits.clone()),
        };
        let entry = flow.entry();
        let mut journal: Vec<JournalEntry> = Vec::new();
        loop {
            let evaluation = self
                .evaluate(
                    &flow.sources,
                    &entry,
                    &inputs,
                    meta.event.as_ref(),
                    &journal,
                )
                .await
                .map_err(|unavailable| StartError::Unavailable(unavailable.to_string()))?;
            let report = |calls, outcome, error| DryRunReport {
                calls,
                outcome,
                error,
                log: evaluation.log.clone(),
            };
            let call = match evaluation.step {
                Step::Done(_) => return Ok(report(journal, "done", String::new())),
                Step::Failed { message, line } => {
                    let message = match line {
                        Some(line) => format!("line {line}: {message}"),
                        None => message,
                    };
                    return Ok(report(journal, "failed", message));
                }
                Step::Next(call) => call,
            };
            let idx = journal.len();
            if idx >= MAX_JOURNAL {
                return Ok(report(
                    journal,
                    "failed",
                    "the journal cap was reached".to_owned(),
                ));
            }
            ctx.index = u32::try_from(idx).unwrap_or(u32::MAX);
            ctx.now_ms = self.host.now_ms();
            let mut entry = JournalEntry {
                idx,
                call: call.clone(),
                state: JournalState::Started,
                outcome: None,
                line: evaluation.line,
                started_ms: ctx.now_ms,
                finished_ms: None,
            };
            match self.executor.execute(&ctx, &call).await {
                Executed::Done(outcome) => {
                    entry.state = JournalState::Finished;
                    entry.outcome = Some(outcome);
                    entry.finished_ms = Some(self.host.now_ms());
                    journal.push(entry);
                }
                Executed::Wait { .. } => {
                    journal.push(entry);
                    return Ok(report(journal, "waiting", String::new()));
                }
            }
        }
    }

    /// A recorded event of `project` as the flow sees it.
    async fn recorded_event(
        &self,
        ctx: &crate::flows::exec::RunContext,
        project: &str,
        outbox: Outbox,
        seq: i64,
    ) -> Result<Json, StartError> {
        let source = self.host.source(outbox);
        let found =
            tokio::task::spawn_blocking(move || source.read_after(seq.saturating_sub(1), 1))
                .await
                .map_err(anyhow::Error::from)??;
        let event = found
            .into_iter()
            .find(|event| event.seq == seq && event.project == project)
            .ok_or_else(|| {
                StartError::Invalid(format!(
                    "no recorded event {}:{seq} in this project",
                    outbox.as_str()
                ))
            })?;
        Ok(self.host.event_value(ctx, &event).await?)
    }
}

/// A dry run reads with its owner's permissions and answers what it read. Until the user
/// approves the flow it may be code an agent put there, so only the user and the owner itself
/// may try it.
fn may_dry_run(flow: &super::host::FlowEntry, starter: &Starter) -> Result<(), StartError> {
    match starter {
        Starter::Agent { identity, .. }
            if flow.approval_pending
                && !matches!(&flow.owner, Actor::Agent { id, .. } if id == identity) =>
        {
            Err(StartError::Forbidden(format!(
                "Flow {} awaits the user's approval; until then only the user or its owner may dry-run it.",
                flow.name
            )))
        }
        _ => Ok(()),
    }
}

/// The run a dry run pretends to be: never stored.
fn dry_row(flow: &super::host::FlowEntry, now: u64) -> RunRow {
    RunRow {
        id: format!("dry-{}", super::runs::new_run_id()),
        project: flow.project.clone(),
        flow: flow.name.clone(),
        entry: String::new(),
        loads: std::collections::BTreeMap::new(),
        inputs: Json::Null,
        trigger: RunTrigger::Start { by: Actor::Host },
        key: None,
        subject: None,
        owner: flow.owner.clone(),
        mode: FlowMode::DryRun,
        status: RunStatus::Running,
        agent_override: None,
        parent: None,
        depth: 1,
        result: None,
        error: None,
        evaluations: 0,
        started_ms: now,
        updated_ms: now,
        finished_ms: None,
    }
}

#[cfg(test)]
#[path = "dry_tests.rs"]
mod tests;
