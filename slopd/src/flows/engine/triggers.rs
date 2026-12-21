//! Event and schedule dispatch. Each outbox is read after the engine's saved position: every
//! event starts the runs of the project's active flows whose event trigger matches it, and
//! wakes the parked runs whose wait it may satisfy. The position advances after a page's starts
//! commit; an event read twice after a crash finds its run already started (`runs::admit_run`
//! refuses the duplicate), so a restart neither loses nor doubles a start. A start that fails
//! to read (store or I/O) holds the outbox at that event for the next read, at most
//! [`EVENT_ATTEMPTS`] times; each outbox is read on its own.
//!
//! The first time the engine reads an outbox it starts at its end: flows react to what happens
//! after the engine first ran, never to retained history.
//!
//! Schedules (`schedule(at=..., every=...)`) use `config::timer_trigger`. When each one last
//! fired is saved (`runs::save_schedule_mark`) once its start commits or is refused for good:
//! after downtime a missed firing happens once; a start that fails to read keeps the mark and
//! tries again a minute later; a flow that becomes active while the engine runs starts its
//! schedule from then. A firing's run is found again by its time, so it never runs twice.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError};

use anyhow::Result;

use super::host::FlowEntry;
use super::runs;
use super::service::{Engine, Wake};
use super::starts::{StartError, StartRequest};
use crate::config::timer_trigger::{Trigger, duration};
use crate::flows::api::decl::TriggerSpec;
use crate::flows::events::{EventKind, EventSource, Outbox, WorkspaceEvent};
use crate::flows::exec::Executor;
use crate::flows::filter;
use crate::flows::store::{RunTrigger, WaitSpec};

/// Events read per page.
const PAGE: usize = 256;

/// Failed starts of one event before it is given up (logged and skipped), so one broken
/// flow cannot hold back an outbox for good.
const EVENT_ATTEMPTS: u32 = 5;
/// How long a schedule whose start failed to read waits before it tries again.
const SCHEDULE_RETRY_MS: u64 = 60_000;

/// Trigger dispatch's memory between passes (in memory: a restart starts it over).
#[derive(Default)]
pub(crate) struct TriggerState {
    /// Whether a schedule pass has run, and which schedules were active in it.
    passed: bool,
    active: HashSet<String>,
    /// Failed start attempts per event.
    event_attempts: HashMap<(Outbox, i64), u32>,
    /// Schedules whose start failed to read: not before this time.
    schedule_retry: HashMap<String, u64>,
}

impl<X: Executor + 'static> Engine<X> {
    /// Reads both outboxes to their end, each on its own: one that fails is logged and read
    /// again next time.
    pub(crate) async fn read_events(self: &Arc<Self>) {
        for outbox in Outbox::ALL {
            if let Err(error) = self.read_outbox(self.host.source(outbox)).await {
                tracing::warn!(
                    outbox = outbox.as_str(),
                    "reading flow events stopped: {error:#}"
                );
            }
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, TriggerState> {
        self.triggers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn read_outbox(self: &Arc<Self>, source: Arc<dyn EventSource>) -> Result<()> {
        let outbox = source.outbox();
        let mut position = match self.db(move |db| runs::saved_position(db, outbox)).await? {
            Some(position) => position,
            None => self.skip_to_end(outbox).await?,
        };
        let mut flows: Option<Vec<FlowEntry>> = None;
        loop {
            let reader = Arc::clone(&source);
            let page =
                tokio::task::spawn_blocking(move || reader.read_after(position, PAGE)).await??;
            let Some(last) = page.last().map(|event| event.seq) else {
                return Ok(());
            };
            let active = match &flows {
                Some(flows) => flows,
                None => flows.insert(self.host.active_flows().await?),
            };
            let waits = self.db(|db| runs::list_waits(db)).await?;
            let mut handled = position;
            for event in page {
                let event = Arc::new(event);
                let mut retry = None;
                for flow in active.iter().filter(|flow| starts_on(flow, &event)) {
                    if let Err(error) = self.start_on_event(flow, &event).await {
                        retry = Some(error);
                        break;
                    }
                }
                if let Some(error) = retry {
                    let attempts = {
                        let mut state = self.state();
                        let attempts = state.event_attempts.entry((outbox, event.seq)).or_default();
                        *attempts += 1;
                        *attempts
                    };
                    if attempts < EVENT_ATTEMPTS {
                        // The position stops before this event: the next read starts it again
                        // (starts it already made are refused as duplicates).
                        self.db(move |db| runs::save_position(db, outbox, handled))
                            .await?;
                        return Err(error);
                    }
                    tracing::error!(
                        outbox = outbox.as_str(),
                        seq = event.seq,
                        "giving up on starting flows on an event after {attempts} attempts: {error:#}"
                    );
                }
                self.state().event_attempts.remove(&(outbox, event.seq));
                for (run, wait) in &waits {
                    if relevant(&wait.spec, &event) {
                        self.wake(run, Wake::Event(Arc::clone(&event)));
                    }
                }
                handled = event.seq;
            }
            self.db(move |db| runs::save_position(db, outbox, last))
                .await?;
            position = last;
        }
    }

    /// The outbox's last sequence, saved as the starting position.
    async fn skip_to_end(&self, outbox: Outbox) -> Result<i64> {
        let source = self.host.source(outbox);
        let last = tokio::task::spawn_blocking(move || {
            let mut position = 0;
            loop {
                let page = source.read_after(position, PAGE)?;
                match page.last() {
                    Some(last) => position = last.seq,
                    None => return anyhow::Ok(position),
                }
            }
        })
        .await??;
        self.db(move |db| runs::save_position(db, outbox, last))
            .await?;
        Ok(last)
    }

    /// Starts `flow` on `event`. A refusal is final and only logged; `Err` is a failure to
    /// try again (a store or read error).
    async fn start_on_event(
        self: &Arc<Self>,
        flow: &FlowEntry,
        event: &Arc<WorkspaceEvent>,
    ) -> Result<()> {
        let request = StartRequest {
            project: flow.project.clone(),
            flow: flow.name.clone(),
            inputs: serde_json::Value::Null,
            trigger: RunTrigger::Event {
                outbox: event.outbox,
                seq: event.seq,
                kind: event.kind.name().to_owned(),
            },
            dry_run: false,
            parent: None,
            event: Some(WorkspaceEvent::clone(event)),
            caller_agent: None,
        };
        match self.start(request).await {
            Err(StartError::Internal(error)) => {
                Err(error.context(format!("starting flow {} on an event", flow.name)))
            }
            Err(StartError::Unavailable(reason)) => Err(anyhow::anyhow!(
                "starting flow {} on an event: {reason}",
                flow.name
            )),
            started => {
                log_refusal(flow, "event", started.err());
                Ok(())
            }
        }
    }

    // ── Schedules ──

    /// Starts the runs of every schedule due at `now`.
    pub(crate) async fn fire_schedules(self: &Arc<Self>, now: u64) -> Result<()> {
        let flows = self.host.active_flows().await?;
        let mut active = HashSet::new();
        let (passed, before) = {
            let state = self.state();
            (state.passed, state.active.clone())
        };
        for flow in &flows {
            let Some(declaration) = &flow.declaration else {
                continue;
            };
            for (index, trigger) in declaration.triggers.iter().enumerate() {
                let TriggerSpec::Schedule {
                    at,
                    every,
                    timezone,
                } = trigger
                else {
                    continue;
                };
                let key = format!("{}/{}#{index}", flow.project, flow.name);
                active.insert(key.clone());
                let mark_key = key.clone();
                let mark = self
                    .db(move |db| runs::schedule_mark(db, &mark_key))
                    .await?;
                // A schedule seen for the first time, or active again after a pause while
                // the engine ran, counts from now; one known from before a restart catches
                // up once.
                let anchor = match mark {
                    Some(_) if passed && !before.contains(&key) => None,
                    Some(mark) => Some(mark),
                    None => None,
                };
                let Some(anchor) = anchor else {
                    self.db(move |db| runs::save_schedule_mark(db, &key, now))
                        .await?;
                    continue;
                };
                let Some(due) =
                    next_firing(at.as_deref(), every.as_deref(), timezone.as_deref(), anchor)
                else {
                    continue;
                };
                if due > now
                    || self
                        .state()
                        .schedule_retry
                        .get(&key)
                        .is_some_and(|at| *at > now)
                {
                    continue;
                }
                let request = StartRequest {
                    project: flow.project.clone(),
                    flow: flow.name.clone(),
                    inputs: serde_json::Value::Null,
                    trigger: RunTrigger::Schedule { at_ms: due },
                    dry_run: false,
                    parent: None,
                    event: None,
                    caller_agent: None,
                };
                match self.start(request).await {
                    // Not read: the mark stays, so the firing is tried again a minute on.
                    Err(error @ (StartError::Internal(_) | StartError::Unavailable(_))) => {
                        tracing::warn!(
                            project = %flow.project,
                            flow = %flow.name,
                            "starting a flow on its schedule failed, trying again in a minute: {error}"
                        );
                        self.state()
                            .schedule_retry
                            .insert(key, now.saturating_add(SCHEDULE_RETRY_MS));
                    }
                    // Started, or refused for good (a duplicate firing is the earlier run).
                    started => {
                        log_refusal(flow, "schedule", started.err());
                        self.state().schedule_retry.remove(&key);
                        self.db(move |db| runs::save_schedule_mark(db, &key, now))
                            .await?;
                    }
                }
            }
        }
        let mut state = self.state();
        state.passed = true;
        state.active = active;
        Ok(())
    }
}

fn log_refusal(flow: &FlowEntry, trigger: &str, error: Option<StartError>) {
    match error {
        None => {}
        Some(StartError::Internal(error)) => tracing::warn!(
            project = %flow.project,
            flow = %flow.name,
            "starting a flow on its {trigger} failed: {error:#}"
        ),
        Some(refused) => tracing::info!(
            project = %flow.project,
            flow = %flow.name,
            "flow not started on its {trigger}: {refused}"
        ),
    }
}

/// Whether an active flow starts on `event`: same project and a matching event trigger.
fn starts_on(flow: &FlowEntry, event: &WorkspaceEvent) -> bool {
    flow.project == event.project
        && flow.declaration.as_ref().is_some_and(|declaration| {
            declaration
                .triggers
                .iter()
                .any(|trigger| filter::matches(trigger, event))
        })
}

/// The next firing of a schedule after `anchor` (ms). `at` is a calendar (`Mon..Fri 09:00`,
/// in `timezone` or the host's zone), `every` an interval; with both, the sooner.
pub(crate) fn next_firing(
    at: Option<&str>,
    every: Option<&str>,
    timezone: Option<&str>,
    anchor: u64,
) -> Option<u64> {
    let calendar = at.and_then(|at| {
        let zone = timezone
            .filter(|zone| !zone.is_empty())
            .map(str::to_owned)
            .or_else(|| jiff::tz::TimeZone::system().iana_name().map(str::to_owned))
            .unwrap_or_else(|| "UTC".to_owned());
        let trigger = Trigger::parse("calendar", at, &zone).ok()?;
        trigger
            .next_calendar(anchor / 1000)
            .map(|seconds| seconds.saturating_mul(1000))
    });
    let interval = every
        .and_then(|every| duration(every).ok())
        .filter(|seconds| *seconds > 0)
        .map(|seconds| anchor.saturating_add(seconds.saturating_mul(1000)));
    match (calendar, interval) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Whether `event` may satisfy a wait (or answer an uncertain call's decision): a cheap
/// filter; the executor's check reads the actual state.
pub(crate) fn relevant(spec: &WaitSpec, event: &WorkspaceEvent) -> bool {
    match spec {
        WaitSpec::Task { task, .. } => task_of(&event.kind) == Some(task),
        WaitSpec::Group { tasks, runs, .. } => {
            task_of(&event.kind).is_some_and(|task| tasks.contains(task))
                || run_of(&event.kind).is_some_and(|run| runs.contains(run))
        }
        WaitSpec::Check { runs } => matches!(
            &event.kind,
            EventKind::CheckFinished { run, .. } if runs.contains(run)
        ),
        WaitSpec::Decision { decision } => match &event.kind {
            EventKind::DecisionAnswered { decision: id, .. }
            | EventKind::DecisionWithdrawn { decision: id } => id == decision,
            _ => false,
        },
        WaitSpec::CardColumn { cards, .. } => card_of(&event.kind).is_some_and(|card| {
            cards
                .iter()
                .any(|wanted| *wanted == card.id || *wanted == card.key)
        }),
        WaitSpec::Event { trigger, .. } => filter::matches(trigger, event),
        WaitSpec::Run { run } => run_of(&event.kind) == Some(run),
        WaitSpec::Sleep => false,
    }
}

fn task_of(kind: &EventKind) -> Option<&String> {
    match kind {
        EventKind::TaskSent { task, .. }
        | EventKind::TaskStatus { task, .. }
        | EventKind::TaskFinished { task, .. }
        | EventKind::TaskRemoved { task } => Some(task),
        _ => None,
    }
}

fn run_of(kind: &EventKind) -> Option<&String> {
    match kind {
        EventKind::RunFinished { run, .. } => Some(run),
        _ => None,
    }
}

fn card_of(kind: &EventKind) -> Option<&crate::flows::events::CardRef> {
    match kind {
        EventKind::CardCreated { card, .. }
        | EventKind::CardMoved { card, .. }
        | EventKind::CardAssigned { card, .. }
        | EventKind::CardLabeled { card, .. }
        | EventKind::CardCommented { card, .. }
        | EventKind::CardChecked { card, .. }
        | EventKind::CardLinked { card, .. }
        | EventKind::CardUpdated { card, .. }
        | EventKind::CardArchived { card, .. }
        | EventKind::CardRemoved { card } => Some(card),
        _ => None,
    }
}

#[cfg(test)]
#[path = "triggers_tests.rs"]
mod tests;
