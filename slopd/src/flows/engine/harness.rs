//! Test fakes for the engine loop: an in-memory host (flows, grants, outboxes, decisions,
//! clock) and a scripted executor. The engine under test is real: its database, lanes, steps
//! and starts; flow text evaluates in process (`Evaluator::InProcess`).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::{Value as Json, json};
use tokio::sync::Notify;

use super::evaluate::{Limits, Sources, declare};
use super::host::{
    DecisionStatus, EngineHost, FailedRun, FlowEntry, Gone, Grant, Granted, Held as StoreHold,
    LiveWorker, RunGrant, UncertainAsk,
};
use super::service::{Engine, Evaluator};
use crate::flows::api::call::Call;
use crate::flows::api::decl::LimitsSpec;
use crate::flows::events::{
    Actor, Cause, EventKind, EventSource, NewEvent, Outbox, WorkspaceEvent,
};
use crate::flows::exec::{Checked, Executed, Executor, RunContext};
use crate::flows::store::{FlowMode, Outcome, WaitSpec};

pub(crate) const PROJECT: &str = "p1";
pub(crate) const START_MS: u64 = 1_800_000_000_000;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

// ── Outboxes ──

#[derive(Default)]
pub(crate) struct MemoryOutbox {
    outbox: Option<Outbox>,
    events: Mutex<Vec<WorkspaceEvent>>,
}

impl MemoryOutbox {
    fn new(outbox: Outbox) -> Self {
        Self {
            outbox: Some(outbox),
            events: Mutex::default(),
        }
    }

    pub(crate) fn push(&self, kind: EventKind, cause: Option<Cause>) -> WorkspaceEvent {
        let mut events = lock(&self.events);
        let event = WorkspaceEvent {
            outbox: self.outbox.unwrap_or(Outbox::Workspace),
            seq: i64::try_from(events.len()).unwrap() + 1,
            project: PROJECT.to_owned(),
            actor: Actor::Host,
            cause,
            at_ms: START_MS,
            kind,
        };
        events.push(event.clone());
        event
    }
}

impl MemoryOutbox {
    /// Appends an event another log wrote, keeping its project, actor and kind; it takes
    /// this outbox's next position.
    pub(crate) fn append(&self, event: WorkspaceEvent) -> WorkspaceEvent {
        let mut events = lock(&self.events);
        let event = WorkspaceEvent {
            outbox: self.outbox.unwrap_or(Outbox::Workspace),
            seq: i64::try_from(events.len()).unwrap() + 1,
            ..event
        };
        events.push(event.clone());
        event
    }
}

impl EventSource for MemoryOutbox {
    fn outbox(&self) -> Outbox {
        self.outbox.unwrap_or(Outbox::Workspace)
    }

    fn read_after(&self, after: i64, limit: usize) -> anyhow::Result<Vec<WorkspaceEvent>> {
        Ok(lock(&self.events)
            .iter()
            .filter(|event| event.seq > after)
            .take(limit)
            .cloned()
            .collect())
    }
}

// ── Host ──

pub(crate) struct FakeHost {
    pub(crate) now: AtomicU64,
    pub(crate) flows: Mutex<Vec<FlowEntry>>,
    pub(crate) gone: Mutex<Option<Gone>>,
    /// The flows' live workers (shared with a [`SpawnWorld`]).
    pub(crate) live_workers: Arc<Mutex<Vec<LiveWorker>>>,
    /// Holds the next `live_workers` read after its snapshot was taken.
    pub(crate) live_hold: Mutex<Option<Held>>,
    /// Yields a few times inside each `live_workers` and `grant` read (racing lanes).
    pub(crate) jitter: AtomicBool,
    pub(crate) board: Arc<MemoryOutbox>,
    pub(crate) workspace: Arc<MemoryOutbox>,
    appended: Arc<Notify>,
    /// `run.started` / `run.finished` the engine recorded.
    pub(crate) recorded: Mutex<Vec<NewEvent>>,
    pub(crate) asked: Mutex<Vec<UncertainAsk>>,
    pub(crate) decisions: Mutex<HashMap<String, DecisionStatus>>,
    pub(crate) withdrawn: Mutex<Vec<String>>,
    pub(crate) withdrawn_runs: Mutex<Vec<String>>,
    /// The failed runs the engine reported.
    pub(crate) failed: Mutex<Vec<FailedRun>>,
    pub(crate) changed: Mutex<Vec<String>>,
    /// What `grant` answers for a saved flow.
    pub(crate) grant: Mutex<Grant>,
    /// The run database `ask` ends the asking run in (a cancel racing the ask).
    pub(crate) end_on_ask: Mutex<Option<std::path::PathBuf>>,
    /// Flows whose every `grant` read fails (a broken store row).
    pub(crate) grant_broken: Mutex<Vec<String>>,
    /// How many next `grant` or `flow` reads fail (a busy store).
    pub(crate) grant_failures: AtomicU32,
    /// How far the clock moves during each next `grant` read, in order (a slow lookup).
    pub(crate) grant_takes_ms: Mutex<VecDeque<u64>>,
    /// How many next `withdraw` or `withdraw_run` calls fail (a busy Inbox).
    pub(crate) withdraw_failures: AtomicU32,
    /// `grant` reads so far.
    pub(crate) grant_reads: AtomicU32,
    /// Holds the `grant` read with this number (from 1) before it answers.
    pub(crate) grant_hold: Mutex<Option<(u32, Held)>>,
    /// The limits of every run grant asked for.
    pub(crate) granted: Mutex<Vec<LimitsSpec>>,
    /// `hold` finds the flow deleted (a delete between a start's snapshot and its commit).
    pub(crate) deleted_before_commit: std::sync::atomic::AtomicBool,
    /// What the next `active_flows` answers instead of the saved flows: a read from before a save.
    pub(crate) stale_active: Mutex<Option<Vec<FlowEntry>>>,
    /// The store's write lock as `hold` takes it for a start's commit.
    pub(crate) store: Arc<tokio::sync::Mutex<()>>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self {
            now: AtomicU64::new(START_MS),
            flows: Mutex::default(),
            gone: Mutex::default(),
            live_workers: Arc::default(),
            live_hold: Mutex::default(),
            jitter: AtomicBool::new(false),
            board: Arc::new(MemoryOutbox::new(Outbox::Board)),
            workspace: Arc::new(MemoryOutbox::new(Outbox::Workspace)),
            appended: Arc::default(),
            recorded: Mutex::default(),
            asked: Mutex::default(),
            decisions: Mutex::default(),
            withdrawn: Mutex::default(),
            withdrawn_runs: Mutex::default(),
            failed: Mutex::default(),
            changed: Mutex::default(),
            grant: Mutex::default(),
            grant_failures: AtomicU32::new(0),
            grant_takes_ms: Mutex::default(),
            withdraw_failures: AtomicU32::new(0),
            grant_reads: AtomicU32::new(0),
            grant_hold: Mutex::default(),
            grant_broken: Mutex::default(),
            end_on_ask: Mutex::default(),
            granted: Mutex::default(),
            deleted_before_commit: std::sync::atomic::AtomicBool::new(false),
            stale_active: Mutex::default(),
            store: Arc::default(),
        }
    }
}

impl FakeHost {
    pub(crate) fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::AcqRel);
    }

    /// Saves (or replaces) a flow from its text; valid unless its top level fails.
    pub(crate) fn save(&self, name: &str, text: &str, mode: FlowMode) {
        self.save_in(PROJECT, name, text, mode);
    }

    /// [`Self::save`] in another project.
    pub(crate) fn save_in(&self, project: &str, name: &str, text: &str, mode: FlowMode) {
        let entry = format!("{name}.star");
        let sources = Sources::from([(entry.clone(), text.to_owned())]);
        let declared = declare(&sources, &entry, Limits::default());
        assert!(
            declared.failure.is_none(),
            "test flow {name} declares: {:?}",
            declared.failure
        );
        let flow = FlowEntry {
            project: project.to_owned(),
            name: name.to_owned(),
            mode,
            valid: true,
            sources,
            declaration: declared.declaration,
            approval_pending: false,
            // Read from `grant` and `gone` when the engine reads the flow.
            grant: Ok(Grant::default()),
        };
        let mut flows = lock(&self.flows);
        flows.retain(|saved| saved.project != project || saved.name != name);
        flows.push(flow);
    }

    /// Changes the saved entry of `name` as the store would after a save or settings change.
    pub(crate) fn edit(&self, name: &str, edit: impl Fn(&mut FlowEntry)) {
        for flow in lock(&self.flows)
            .iter_mut()
            .filter(|flow| flow.name == name)
        {
            edit(flow);
        }
    }

    pub(crate) fn set_mode(&self, name: &str, mode: FlowMode) {
        for flow in lock(&self.flows)
            .iter_mut()
            .filter(|flow| flow.name == name)
        {
            flow.mode = mode;
        }
    }

    /// Counts one grant read (a step's guard, or admission's snapshot): advances the clock by
    /// its `grant_takes_ms` and returns the hold set for this read, if any.
    fn count_grant_read(&self) -> Option<Held> {
        let takes = lock(&self.grant_takes_ms).pop_front().unwrap_or_default();
        self.advance(takes);
        let read = self.grant_reads.fetch_add(1, Ordering::AcqRel) + 1;
        let mut hold = lock(&self.grant_hold);
        match hold.take() {
            Some((nth, held)) if nth == read => Some(held),
            other => {
                *hold = other;
                None
            }
        }
    }

    /// Whether this read of `flow` fails: always for a broken one, else while failures last.
    fn failing(&self, flow: &str) -> bool {
        let broken = lock(&self.grant_broken).iter().any(|name| name == flow);
        let failing = broken || self.grant_failures.load(Ordering::Acquire) > 0;
        if failing && !broken {
            self.grant_failures.fetch_sub(1, Ordering::AcqRel);
        }
        failing
    }

    pub(crate) fn answer(&self, decision: &str, choice: &str) {
        lock(&self.decisions).insert(
            decision.to_owned(),
            DecisionStatus::Answered {
                choice: choice.to_owned(),
                at_ms: self.now_ms(),
            },
        );
    }

    /// `count` live workers spawned by runs this test does not track.
    pub(crate) fn set_live_workers(&self, count: usize) {
        *lock(&self.live_workers) = (0..count)
            .map(|n| LiveWorker {
                run: "elsewhere".to_owned(),
                agent: format!("id-w{n}"),
            })
            .collect();
    }

    /// Holds the next `live_workers` read, after its snapshot; `entered` fires when it holds.
    pub(crate) fn hold_live_read(&self) -> Held {
        let held = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *lock(&self.live_hold) = Some((Arc::clone(&held.0), Arc::clone(&held.1)));
        held
    }

    /// Holds the `grant` read numbered `nth` (counting every read from 1).
    pub(crate) fn hold_grant_read(&self, nth: u32) -> Held {
        let held = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *lock(&self.grant_hold) = Some((nth, (Arc::clone(&held.0), Arc::clone(&held.1))));
        held
    }

    pub(crate) fn recorded_kinds(&self) -> Vec<String> {
        lock(&self.recorded)
            .iter()
            .map(|event| event.kind.name().to_owned())
            .collect()
    }
}

impl EngineHost for FakeHost {
    fn now_ms(&self) -> u64 {
        self.now.load(Ordering::Acquire)
    }

    fn flow<'a>(
        &'a self,
        project: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>> {
        let failing = self.failing(name);
        let gone = lock(&self.gone).clone();
        let grant = lock(&self.grant).clone();
        // The snapshot's grant is admission's grant read: it counts, takes and holds as one.
        let held = self.count_grant_read();
        let found = lock(&self.flows)
            .iter()
            .find(|flow| flow.project == project && flow.name == name)
            .cloned()
            .map(|mut flow| {
                flow.grant = gone.map_or(Ok(grant), Err);
                flow
            });
        Box::pin(async move {
            if let Some((entered, release)) = held {
                entered.notify_one();
                release.notified().await;
            }
            if failing {
                anyhow::bail!("database is locked");
            }
            Ok(found)
        })
    }

    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>> {
        let active = lock(&self.stale_active).take().unwrap_or_else(|| {
            lock(&self.flows)
                .iter()
                .filter(|flow| flow.mode != FlowMode::Off)
                .cloned()
                .collect()
        });
        Box::pin(async move { Ok(active) })
    }

    fn hold<'a>(
        &'a self,
        project: &'a str,
        flow: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<StoreHold>>> {
        let exists = !self.deleted_before_commit.load(Ordering::Acquire)
            && lock(&self.flows)
                .iter()
                .any(|saved| saved.project == project && saved.name == flow);
        let store = Arc::clone(&self.store);
        Box::pin(async move {
            if !exists {
                return Ok(None);
            }
            Ok(Some(Box::new(store.lock_owned().await) as StoreHold))
        })
    }

    fn grant<'a>(&'a self, run: RunGrant<'a>) -> BoxFuture<'a, Granted> {
        lock(&self.granted).push(run.limits.clone());
        let exists = lock(&self.flows)
            .iter()
            .any(|saved| saved.project == run.project && saved.name == run.flow);
        let gone = lock(&self.gone).clone();
        let grant = lock(&self.grant).clone();
        let failing = self.failing(run.flow);
        let held = self.count_grant_read();
        let jitter = self.jitter.load(Ordering::Acquire);
        Box::pin(async move {
            if let Some((entered, release)) = held {
                entered.notify_one();
                release.notified().await;
            }
            if jitter {
                yield_some().await;
            }
            if failing {
                anyhow::bail!("database is locked");
            }
            Ok(match (gone, exists) {
                (Some(gone), _) => Err(gone),
                (None, false) => Err(Gone::Flow),
                (None, true) => Ok(grant),
            })
        })
    }

    fn live_workers<'a>(
        &'a self,
        _project: &'a str,
        _flow: &'a str,
    ) -> BoxFuture<'a, Vec<LiveWorker>> {
        let live = lock(&self.live_workers).clone();
        let held = lock(&self.live_hold).take();
        let jitter = self.jitter.load(Ordering::Acquire);
        Box::pin(async move {
            if let Some((entered, release)) = held {
                entered.notify_one();
                release.notified().await;
            }
            if jitter {
                yield_some().await;
            }
            live
        })
    }

    fn source(&self, outbox: Outbox) -> Arc<dyn EventSource> {
        match outbox {
            Outbox::Board => Arc::clone(&self.board) as Arc<dyn EventSource>,
            Outbox::Workspace => Arc::clone(&self.workspace) as Arc<dyn EventSource>,
        }
    }

    fn appended(&self) -> Arc<Notify> {
        Arc::clone(&self.appended)
    }

    fn record_event(&self, event: NewEvent) -> BoxFuture<'_, ()> {
        lock(&self.recorded).push(event);
        Box::pin(async {})
    }

    fn event_value<'a>(
        &'a self,
        _ctx: &'a RunContext,
        event: &'a WorkspaceEvent,
    ) -> BoxFuture<'a, anyhow::Result<Json>> {
        let value = json!({
            "$type": "Event",
            "seq": event.seq,
            "source": event.outbox.as_str(),
            "kind": event.kind.name(),
            "project": event.project,
            "actor": event.actor.label(),
            "details": serde_json::to_value(&event.kind).unwrap(),
        });
        Box::pin(async move { Ok(value) })
    }

    fn ask(&self, ask: UncertainAsk) -> BoxFuture<'_, anyhow::Result<String>> {
        if let Some(path) = lock(&self.end_on_ask).as_ref() {
            // A cancel landing while the engine asks.
            crate::flows::store::open(path)
                .unwrap()
                .execute(
                    "UPDATE runs SET status = 'cancelled', finished_ms = 0 WHERE id = ?1",
                    [&ask.run],
                )
                .unwrap();
        }
        let mut asked = lock(&self.asked);
        let id = format!("d{}", asked.len() + 1);
        asked.push(ask);
        lock(&self.decisions).insert(id.clone(), DecisionStatus::Open);
        Box::pin(async move { Ok(id) })
    }

    fn open_uncertain<'a>(
        &'a self,
        run: &'a str,
        idx: usize,
    ) -> BoxFuture<'a, anyhow::Result<Option<String>>> {
        let decisions = lock(&self.decisions).clone();
        let found = lock(&self.asked)
            .iter()
            .enumerate()
            .filter(|(_, ask)| ask.run == run && ask.idx == idx)
            .map(|(at, _)| format!("d{}", at + 1))
            .find(|id| decisions.get(id) == Some(&DecisionStatus::Open));
        Box::pin(async move { Ok(found) })
    }

    fn decision<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<DecisionStatus>> {
        let status = lock(&self.decisions)
            .get(id)
            .cloned()
            .unwrap_or(DecisionStatus::Closed);
        Box::pin(async move { Ok(status) })
    }

    fn withdraw<'a>(&'a self, id: &'a str) -> BoxFuture<'a, anyhow::Result<bool>> {
        let failing = self
            .withdraw_failures
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        if failing {
            return Box::pin(async { anyhow::bail!("database is locked") });
        }
        lock(&self.withdrawn).push(id.to_owned());
        let mut decisions = lock(&self.decisions);
        // Only an open decision is withdrawn; an answer stored first stays.
        let open = decisions.get(id) == Some(&DecisionStatus::Open);
        if open {
            decisions.insert(id.to_owned(), DecisionStatus::Closed);
        }
        Box::pin(async move { Ok(open) })
    }

    fn withdraw_run<'a>(&'a self, run: &'a str) -> BoxFuture<'a, anyhow::Result<()>> {
        let failing = self
            .withdraw_failures
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        if failing {
            return Box::pin(async { anyhow::bail!("database is locked") });
        }
        lock(&self.withdrawn_runs).push(run.to_owned());
        Box::pin(async { Ok(()) })
    }

    fn run_failed(&self, failed: FailedRun) -> BoxFuture<'_, ()> {
        lock(&self.failed).push(failed);
        Box::pin(async {})
    }

    fn runs_changed(&self, runs: Vec<String>) {
        lock(&self.changed).extend(runs);
    }
}

/// Yields to other tasks a random few times.
pub(crate) async fn yield_some() {
    for _ in 0..rand::random::<u8>() % 4 {
        tokio::task::yield_now().await;
    }
}

// ── Executor ──

/// A held call's signals: `entered` when it starts, `release` to let it return.
pub(crate) type Held = (Arc<Notify>, Arc<Notify>);

/// Workers that `worker.spawn` starts for real: each spawn registers a live worker of its run
/// partway through the call (after some yields), and the most ever live at once is kept.
#[derive(Default)]
pub(crate) struct SpawnWorld {
    pub(crate) live: Arc<Mutex<Vec<LiveWorker>>>,
    pub(crate) started: AtomicUsize,
    pub(crate) most_live: AtomicUsize,
}

impl SpawnWorld {
    /// One of the live workers exits, now and then.
    pub(crate) fn maybe_exit(&self) {
        let mut live = lock(&self.live);
        if !live.is_empty() && rand::random::<u8>().is_multiple_of(3) {
            let at = usize::from(rand::random::<u8>()) % live.len();
            live.remove(at);
        }
    }

    async fn spawn(&self, run: &str) -> Executed {
        yield_some().await;
        let n = self.started.fetch_add(1, Ordering::AcqRel);
        let agent = format!("id-s{n}");
        {
            let mut live = lock(&self.live);
            live.push(LiveWorker {
                run: run.to_owned(),
                agent: agent.clone(),
            });
            self.most_live.fetch_max(live.len(), Ordering::AcqRel);
        }
        yield_some().await;
        Executed::Done(Outcome::Value(json!({
            "$type": "Worker",
            "agent": {"$type": "Agent", "id": agent, "name": format!("s{n}")},
            "task": task("t", "queued"),
        })))
    }
}

/// A scripted executor: answers per call name, in order, then the default for the name.
#[derive(Default)]
pub(crate) struct FakeExecutor {
    /// Queued answers by call name.
    pub(crate) answers: Mutex<HashMap<String, VecDeque<Executed>>>,
    /// Fail the next wait read without consuming its answer.
    pub(crate) check_unavailable: AtomicBool,
    /// What `check` answers for a run's wait (default `Pending`).
    pub(crate) ready: Mutex<HashMap<String, Outcome>>,
    /// What `expire` answers, in order (default: an open task with the timeout).
    pub(crate) expired: Mutex<VecDeque<Checked>>,
    /// Calls executed: (run, mode, call).
    pub(crate) executed: Mutex<Vec<(String, FlowMode, Call)>>,
    /// The `host_commands` each executed call's context carried.
    pub(crate) commands: Mutex<Vec<Vec<String>>>,
    /// The journal index and source line each executed call's context carried.
    pub(crate) places: Mutex<Vec<(u32, Option<u32>)>>,
    /// Events `check` saw.
    pub(crate) checked: Mutex<Vec<(String, Option<i64>)>>,
    pub(crate) cancelled: Mutex<Vec<String>>,
    /// The waits the engine timed out.
    pub(crate) timed_out: Mutex<Vec<WaitSpec>>,
    /// How many next `cancel` cleanups fail.
    pub(crate) cancel_failures: AtomicU32,
    /// Calls that block until released (a long call during which the run is cancelled).
    pub(crate) hold: Mutex<HashMap<String, Held>>,
    /// When set, `worker.spawn` starts its worker there (unless an answer is queued).
    pub(crate) world: Mutex<Option<Arc<SpawnWorld>>>,
}

impl FakeExecutor {
    pub(crate) fn answer(&self, name: &str, executed: Executed) {
        lock(&self.answers)
            .entry(name.to_owned())
            .or_default()
            .push_back(executed);
    }

    pub(crate) fn value(&self, name: &str, value: Json) {
        self.answer(name, Executed::Done(Outcome::Value(value)));
    }

    pub(crate) fn wait(&self, name: &str, spec: WaitSpec, deadline_ms: Option<u64>) {
        self.answer(
            name,
            Executed::Wait {
                spec,
                deadline_ms,
                effect: Json::Null,
            },
        );
    }

    /// The next `task.wait` waits for `task`, without a deadline.
    pub(crate) fn wait_for_task(&self, task: &str) {
        let spec = WaitSpec::Task {
            task: task.to_owned(),
            gated: false,
        };
        self.wait("task.wait", spec, None);
    }

    pub(crate) fn ready(&self, run: &str, outcome: Outcome) {
        lock(&self.ready).insert(run.to_owned(), outcome);
    }

    pub(crate) fn calls(&self) -> Vec<String> {
        lock(&self.executed)
            .iter()
            .map(|(_, _, call)| call.name.clone())
            .collect()
    }

    /// Holds the next `name` call until the returned `release` is notified; `entered` fires
    /// when it starts.
    pub(crate) fn hold(&self, name: &str) -> (Arc<Notify>, Arc<Notify>) {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        lock(&self.hold).insert(
            name.to_owned(),
            (Arc::clone(&entered), Arc::clone(&release)),
        );
        (entered, release)
    }
}

/// Default answers for reads the tests do not script.
fn default_answer(call: &Call) -> Executed {
    let value = match call.name.as_str() {
        "worktree.get" => {
            let id = call.args["worktree"].as_str().unwrap_or("w").to_owned();
            worktree(&id)
        }
        "agent.get" => agent(call.args["name"].as_str().unwrap_or("agent")),
        "agent.attached" => json!([agent("slop-1")]),
        "card.get" => {
            json!({"$type": "Card", "id": "c1", "key": call.args["key"], "column": "ready"})
        }
        "task.get" => task(call.args["task"].as_str().unwrap_or("t"), "working"),
        _ => Json::Null,
    };
    Executed::Done(Outcome::Value(value))
}

pub(crate) fn worktree(id: &str) -> Json {
    json!({
        "$type": "Worktree", "id": id, "name": id, "project": PROJECT, "branch": id,
        "base": "main", "head": "abc", "cards": [{"$type": "Card", "id": "c1", "key": "SW-1"}],
    })
}

pub(crate) fn agent(name: &str) -> Json {
    json!({"$type": "Agent", "id": format!("id-{name}"), "name": name})
}

pub(crate) fn task(id: &str, status: &str) -> Json {
    json!({
        "$type": "Task", "id": id, "status": status, "sender": "host", "recipient": "slop-1",
        "fields": {}, "ok": status == "done",
    })
}

impl Executor for Arc<FakeExecutor> {
    async fn execute(&self, ctx: &RunContext, call: &Call) -> Executed {
        lock(&self.executed).push((ctx.run.clone(), ctx.mode, call.clone()));
        lock(&self.commands).push(ctx.host_commands.clone());
        lock(&self.places).push((ctx.index, ctx.place.as_ref().map(|place| place.line)));
        let held = lock(&self.hold).remove(&call.name);
        if let Some((entered, release)) = held {
            entered.notify_one();
            release.notified().await;
        }
        let queued = lock(&self.answers)
            .get_mut(&call.name)
            .and_then(VecDeque::pop_front);
        let world = lock(&self.world).clone();
        match (queued, world) {
            (Some(queued), _) => queued,
            (None, Some(world)) if call.name == "worker.spawn" => world.spawn(&ctx.run).await,
            (None, _) => default_answer(call),
        }
    }

    async fn check(
        &self,
        ctx: &RunContext,
        _call: &Call,
        spec: &WaitSpec,
        event: Option<&WorkspaceEvent>,
    ) -> Checked {
        lock(&self.checked).push((ctx.run.clone(), event.map(|event| event.seq)));
        if matches!(spec, WaitSpec::Event { .. })
            && event.is_some_and(|event| event.project != ctx.project)
        {
            return Checked::Pending;
        }
        if self.check_unavailable.swap(false, Ordering::AcqRel) {
            return Checked::Unavailable;
        }
        let ready = lock(&self.ready).remove(&ctx.run);
        match ready {
            Some(outcome) => Checked::Ready(outcome),
            None => Checked::Pending,
        }
    }

    async fn expire(
        &self,
        _ctx: &RunContext,
        _call: &Call,
        _spec: &WaitSpec,
        error: &str,
    ) -> Checked {
        lock(&self.expired).pop_front().unwrap_or_else(|| {
            let mut open = task("t1", "working");
            open["error"] = json!(error);
            Checked::Ready(Outcome::Value(open))
        })
    }

    fn repeatable(&self, call: &Call) -> bool {
        call.name.ends_with(".get")
    }

    async fn timed_out(&self, spec: &WaitSpec) {
        lock(&self.timed_out).push(spec.clone());
    }

    async fn cancel(&self, ctx: &RunContext) -> anyhow::Result<()> {
        lock(&self.cancelled).push(ctx.run.clone());
        let failing = self
            .cancel_failures
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        if failing {
            anyhow::bail!("the task store is busy");
        }
        Ok(())
    }
}

// ── The engine under test ──

pub(crate) struct Harness {
    pub(crate) dir: tempfile::TempDir,
    /// Evaluate in `slopd flows-eval` children (the test binary) instead of in process.
    isolated: bool,
    pub(crate) host: Arc<FakeHost>,
    pub(crate) executor_calls: Arc<FakeExecutor>,
    pub(crate) engine: Arc<Engine<Arc<FakeExecutor>>>,
}

impl Harness {
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = Arc::new(FakeHost::default());
        let executor = Arc::new(FakeExecutor::default());
        let engine = Self::engine_over(&dir, &host, &executor, false);
        Self {
            dir,
            isolated: false,
            host,
            executor_calls: executor,
            engine,
        }
    }

    /// The same engine evaluating in isolated children, as the daemon does.
    pub(crate) fn isolated() -> Self {
        let mut harness = Self::new();
        harness.isolated = true;
        harness.engine = harness.fresh_engine();
        harness
    }

    fn engine_over(
        dir: &tempfile::TempDir,
        host: &Arc<FakeHost>,
        executor: &Arc<FakeExecutor>,
        isolated: bool,
    ) -> Arc<Engine<Arc<FakeExecutor>>> {
        Arc::new(Engine::new(
            dir.path().join(crate::flows::store::FILE_NAME),
            Arc::clone(host) as Arc<dyn EngineHost>,
            Arc::clone(executor),
            if isolated {
                Evaluator::Isolated
            } else {
                Evaluator::InProcess
            },
        ))
    }

    fn fresh_engine(&self) -> Arc<Engine<Arc<FakeExecutor>>> {
        Self::engine_over(&self.dir, &self.host, &self.executor_calls, self.isolated)
    }

    /// The daemon dies with a call in flight: the old engine is abandoned mid-call (its
    /// held call never returns) and a new one starts over the same rows.
    pub(crate) async fn crash(&mut self) {
        self.engine = self.fresh_engine();
        self.engine.resume().await;
        self.settle().await;
    }

    /// A new engine over the same database, host and executor: a daemon restart.
    pub(crate) async fn restart(&mut self) {
        self.settle().await;
        self.engine.shutdown().await;
        self.engine = self.fresh_engine();
        self.engine.resume().await;
        self.settle().await;
    }

    pub(crate) fn exec(&self) -> &FakeExecutor {
        &self.executor_calls
    }

    /// Waits until no lane is queued or stepping.
    pub(crate) async fn settle(&self) {
        for _ in 0..30_000 {
            if !self.engine.busy() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the engine did not settle");
    }

    pub(crate) async fn run(&self, id: &str) -> super::runs::RunRow {
        self.engine.run_row(id).await.unwrap().expect("run")
    }

    pub(crate) async fn journal(&self, id: &str) -> Vec<super::runs::JournalEntry> {
        let id = id.to_owned();
        self.engine
            .db(move |db| super::runs::load_journal(db, &id))
            .await
            .unwrap()
    }

    /// Starts `flow` explicitly with `inputs` and waits for the engine to settle.
    pub(crate) async fn start(
        &self,
        flow: &str,
        inputs: Json,
    ) -> Result<super::runs::RunRow, super::starts::StartError> {
        self.start_as(flow, inputs, super::starts::Starter::Host, false)
            .await
    }

    /// Starts `flow` as `starter`, dry when `dry_run`, and waits for the engine to settle.
    pub(crate) async fn start_as(
        &self,
        flow: &str,
        inputs: Json,
        starter: super::starts::Starter,
        dry_run: bool,
    ) -> Result<super::runs::RunRow, super::starts::StartError> {
        let started = self
            .engine
            .start(super::starts::StartRequest {
                project: PROJECT.to_owned(),
                flow: flow.to_owned(),
                inputs,
                trigger: crate::flows::store::RunTrigger::Start { by: Actor::Host },
                dry_run,
                parent: None,
                event: None,
                schedule: None,
                caller_agent: None,
                starter,
            })
            .await;
        self.settle().await;
        started
    }

    /// Starts `flow` explicitly without waiting for its lane (a call of it may be held).
    pub(crate) async fn begin(&self, flow: &str, inputs: Json) -> String {
        self.engine
            .start(super::starts::StartRequest {
                project: PROJECT.to_owned(),
                flow: flow.to_owned(),
                inputs,
                trigger: crate::flows::store::RunTrigger::Start { by: Actor::Host },
                dry_run: false,
                parent: None,
                event: None,
                caller_agent: None,
                starter: super::starts::Starter::Host,
                schedule: None,
            })
            .await
            .unwrap()
            .id
    }

    /// Waits until run `id` has ended (while another run's lane may stay busy).
    pub(crate) async fn until_ended(&self, id: &str) -> super::runs::RunRow {
        for _ in 0..30_000 {
            let row = self.run(id).await;
            if !row.status.is_live() {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("run {id} did not end");
    }

    /// Every reservation: (run, journal position, attempt, state, agent).
    pub(crate) async fn reservations(&self) -> Vec<(String, i64, i64, String, Option<String>)> {
        self.engine
            .db(|db| {
                let mut statement = db.prepare(
                    "SELECT run_id, idx, attempt, state, agent FROM reservations
                     ORDER BY created_ms, run_id, idx, attempt",
                )?;
                let rows = statement
                    .query_map([], |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(rows)
            })
            .await
            .unwrap()
    }

    /// The workers charged against `flow`'s day.
    pub(crate) async fn workers_charged(&self, flow: &str) -> u64 {
        let flow = flow.to_owned();
        self.engine
            .db(move |db| {
                super::runs::count_starts(db, PROJECT, &flow, super::runs::Counter::Worker, 0)
            })
            .await
            .unwrap()
    }

    /// The runs whose cleanup is pending.
    pub(crate) async fn pending_cleanups(&self) -> Vec<String> {
        self.engine
            .db(|db| crate::flows::store::pending_cleanups(db))
            .await
            .unwrap()
    }

    /// Wakes every live run (the periodic re-check) and settles.
    pub(crate) async fn recheck(&self) {
        self.engine.wake_all().await.unwrap();
        self.settle().await;
    }

    /// Reads the outboxes as the loop does and settles.
    pub(crate) async fn read_events(&self) {
        self.engine.read_events().await;
        self.settle().await;
    }
}

/// A flow that waits on a task, then returns its status.
pub(crate) const WAITER: &str = r#"
def main(wt: Worktree):
    t = task.get("t1")
    print("waiting on", t.id)
    done = task.wait_finished(t, timeout="1h")
    print("finished", done.status)
    return done.status

flow(name="Waiter", on=start(), inputs={"wt": param.worktree()}, key="wt", main=main)
"#;
