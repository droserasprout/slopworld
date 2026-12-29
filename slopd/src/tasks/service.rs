//! Task policy, authority and accepted indexes. Persistence owns file formats.
//! One blocking writer serializes validation and disk commit, then publishes into the
//! accepted [`Index`]. Readers take only the index, so they never wait on a disk sync.
//! Batches prevalidate completely, then stop at the first failed independent record write.
use super::*;
use crate::clock::unix_ms;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard},
};

/// How a finish gate round ends.
#[derive(Clone, Debug)]
pub(crate) enum GateSettle {
    /// Back to `working` with one more attempt; the note says what failed, `hand_back` is
    /// the worker's next input, kept until [`Tasks::handed_back`].
    Retry { note: String, hand_back: String },
    /// Done on passing (or no needed) checks; the gate record says it passed.
    Passed(String),
    /// A final status; the verdict follows the worker's kept result.
    Settle(Status, String),
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct BatchResult {
    pub committed: Vec<String>,
    pub unchanged: Vec<String>,
    pub absent: Vec<String>,
    pub failed: Vec<BatchFailure>,
    pub unattempted: Vec<String>,
    pub tasks: Vec<Task>,
}
#[derive(Debug, Serialize)]
pub(crate) struct BatchFailure {
    pub id: String,
    pub error: String,
}

/// Worker-exit handling recognizes this note.
const REOPEN_NOTE: &str = "Reopened by a follow-up.";

pub(crate) struct Reopened {
    previous: Task,
    order: u64,
    incarnation: u64,
    history: usize,
}

impl Reopened {
    /// The check runs of the round the reopen ended.
    pub(crate) fn ended_runs(&self) -> &[String] {
        self.previous.gate.as_ref().map_or(&[], |gate| &gate.runs)
    }
}

/// The finish a follow-up reopened, while no recipient update followed: a final result, or
/// one whose checks still ran (`checking`).
fn untaken_reopen(task: &Task) -> Option<&TaskUpdate> {
    let [.., result, reopen] = task.history.as_slice() else {
        return None;
    };
    (task.status == Status::Queued
        && reopen.status == Status::Queued
        && reopen.note.as_deref() == Some(REOPEN_NOTE)
        && matches!(
            result.status,
            Status::Done | Status::Failed | Status::Checking
        ))
    .then_some(result)
}

#[derive(Clone)]
struct Entry {
    task: Task,
    order: u64,
    incarnation: u64,
}

enum BatchChange {
    Absent,
    Unchanged(Task),
    Cancel { plan: CancellationPlan, by: Writer },
    Remove,
}

/// Accepted tasks: only committed records, published after their disk sync. The writer
/// holds the write lock just to publish, never across I/O, so readers wait at most for
/// an in-memory update.
pub(crate) struct Index {
    by_id: HashMap<String, Entry>,
    order: BTreeMap<u64, String>,
    /// Random per load, so a revision never matches across restarts.
    epoch: String,
    changes: u64,
}

/// The accepted index shared between the writer and lock-free-of-I/O readers.
pub(crate) type Accepted = Arc<RwLock<Index>>;

/// The writer: disk records and allocation state. Only the blocking task owner holds it,
/// behind the store's write mutex.
pub(crate) struct Tasks {
    disk: super::records::Records,
    accepted: Accepted,
    next_order: u64,
    incarnation: u64,
    reserved: HashSet<String>,
    /// Told about every commit after its disk sync (see [`TaskObserver`]).
    observers: Vec<Arc<dyn TaskObserver>>,
}

impl Index {
    #[expect(
        clippy::expect_used,
        reason = "the ordinal and ID indexes publish together; a missing entry is an internal invariant failure"
    )]
    fn indexed(&self, id: &str) -> &Entry {
        self.by_id
            .get(id)
            .expect("task order index refers to a missing identity")
    }

    /// Changes whenever a listed task is published or retired.
    pub(crate) fn revision(&self) -> String {
        format!("{}-{}", self.epoch, self.changes)
    }
    pub(crate) fn all(&self) -> Vec<Task> {
        self.order
            .values()
            .map(|id| self.indexed(id).task.clone())
            .collect()
    }
    /// Every task as a list row (`Task::summary`), without copying bodies or histories.
    pub(crate) fn summaries(&self) -> Vec<Task> {
        self.order
            .values()
            .map(|id| self.indexed(id).task.summary())
            .collect()
    }
    pub(crate) fn visible(&self, who: &str) -> Vec<Task> {
        self.order
            .values()
            .filter_map(|id| {
                let task = &self.indexed(id).task;
                task.visible_to(who).then(|| task.clone())
            })
            .collect()
    }
    pub(crate) fn get(&self, who: &str, id: &str) -> Option<Task> {
        self.by_id
            .get(id)
            .map(|e| &e.task)
            .filter(|task| task.visible_to(who))
            .cloned()
    }
    /// Operator lookup; transport must establish root authority before calling.
    pub(crate) fn get_any(&self, id: &str) -> Option<Task> {
        self.by_id.get(id).map(|entry| entry.task.clone())
    }
    pub(crate) fn participant_identities(&self) -> HashSet<String> {
        self.by_id
            .values()
            .flat_map(|e| [&e.task.from_id, &e.task.to_id])
            .filter(|s| !s.is_empty())
            .cloned()
            .collect()
    }
}

/// Read the accepted index. A poisoned lock means a publication panicked, which already
/// stops the daemon (see `TaskIo::run`); readers until then see the last state.
pub(crate) fn read_index(accepted: &Accepted) -> RwLockReadGuard<'_, Index> {
    accepted.read().unwrap_or_else(PoisonError::into_inner)
}

impl Tasks {
    #[cfg(test)]
    pub(crate) fn load(config: &Path) -> Result<Self> {
        Self::load_records(&config.parent().unwrap_or(Path::new(".")).join("data"))
    }
    pub(crate) fn load_records(data: &Path) -> Result<Self> {
        let (disk, values) = super::records::Records::load(data)?;
        Self::loaded(disk, values)
    }
    fn loaded(disk: super::records::Records, values: Vec<(u64, Task)>) -> Result<Self> {
        let mut store = Self {
            disk,
            accepted: Arc::new(RwLock::new(Index {
                by_id: HashMap::new(),
                order: BTreeMap::new(),
                epoch: uuid::Uuid::new_v4().simple().to_string(),
                changes: 0,
            })),
            next_order: 0,
            incarnation: 0,
            reserved: HashSet::new(),
            observers: Vec::new(),
        };
        for (order, task) in values {
            {
                let index = store.view();
                ensure!(
                    !index.by_id.contains_key(&task.id),
                    "duplicate task identity"
                );
                ensure!(
                    !index.order.contains_key(&order),
                    "duplicate task storage_order"
                );
            }
            store.publish(task, order)?;
        }
        Ok(store)
    }

    /// Also reports every later commit to `observer`, after its disk sync and publication.
    pub(crate) fn observe(&mut self, observer: Arc<dyn TaskObserver>) {
        self.observers.push(observer);
    }

    /// The index readers share; the store hands it to them once at construction.
    pub(crate) fn accepted(&self) -> Accepted {
        Arc::clone(&self.accepted)
    }

    /// The writer's view of accepted state. Drop it before `persist` or `retire`, which
    /// take the write lock to publish.
    fn view(&self) -> RwLockReadGuard<'_, Index> {
        read_index(&self.accepted)
    }

    fn publish(&mut self, task: Task, order: u64) -> Result<()> {
        self.next_order = self
            .next_order
            .max(order.checked_add(1).context("task order exhausted")?);
        let known = self.view().by_id.get(&task.id).map(|e| e.incarnation);
        let incarnation = match known {
            Some(incarnation) => incarnation,
            None => {
                self.incarnation = self
                    .incarnation
                    .checked_add(1)
                    .context("task incarnation exhausted")?;
                self.incarnation
            }
        };
        self.reserved.insert(task.id.clone());
        let mut index = self
            .accepted
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        index.changes += 1;
        index.order.insert(order, task.id.clone());
        index.by_id.insert(
            task.id.clone(),
            Entry {
                task,
                order,
                incarnation,
            },
        );
        Ok(())
    }
    /// Commit to disk first, with no index lock held, so readers keep reading the
    /// previous accepted state through the sync; publish only after it succeeds.
    /// `by` is who made the change, for the observer.
    fn persist(&mut self, task: Task, order: u64, by: &Writer) -> Result<Task> {
        // Reserve infallible publication before the disk commit.
        ensure!(
            order < i64::MAX as u64 && self.incarnation < u64::MAX,
            "task metadata exhausted"
        );
        let before = self
            .view()
            .by_id
            .get(&task.id)
            .map(|e| (e.task.status, e.task.history.len()));
        self.disk.put(&task, order, before.is_some())?;
        self.publish(task.clone(), order)?;
        for observer in &self.observers {
            observer.persisted(before, &task, by);
        }
        Ok(task)
    }
    /// Removes the record; `by` is who removed it, for the observer.
    fn retire(&mut self, id: &str, by: &Writer) -> Result<()> {
        self.disk.retire(id)?;
        let old = {
            let mut index = self
                .accepted
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            let old = index.by_id.remove(id);
            if let Some(old) = &old {
                index.order.remove(&old.order);
                index.changes += 1;
            }
            old
        };
        if let Some(old) = old {
            for observer in &self.observers {
                observer.retired(&old.task, by);
            }
        }
        Ok(())
    }
    /// Persist acceptance and the exact prompt together. The history also
    /// distinguishes a newly queued spawn from a queued follow-up on restart.
    pub(crate) fn accept_worker(
        &mut self,
        id: &str,
        who: &str,
        prompt: String,
        closing_start: usize,
    ) -> Result<Task> {
        let entry = self.entry(id).context("Worker task disappeared")?;
        let mut task = entry.task;
        ensure!(
            task.recipient_is(who) && task.status == Status::Queued && task.history.is_empty(),
            "Worker task changed before launch"
        );
        let turn = task.turn.as_mut().context("Worker has no turn hook")?;
        turn.card_text = None;
        turn.prompt = prompt;
        turn.closing_start = closing_start;
        task.record_update(Writer::DAEMON.into(), Status::Accepted, None);
        self.persist(task, entry.order, &Writer::Daemon)
    }

    /// Hook requests and follow-ups hold exclusive session admission. Keep the
    /// first bound submit and acceptance atomic so exit can restore only untaken work.
    pub(crate) fn bind_turn(&mut self, id: &str, turn: super::WorkerTurn) -> Result<()> {
        let entry = self.entry(id).context("Task disappeared")?;
        let mut task = entry.task;
        ensure!(
            task.turn.is_some() && task.worker.is_some(),
            "Not a raw worker"
        );
        let writer = if !turn.id.is_empty() && untaken_reopen(&task).is_some() {
            task.record_update(task.to.clone(), Status::Accepted, None);
            Writer::Participant {
                identity: task.to_id.clone(),
                name: task.to.clone(),
            }
        } else {
            Writer::Daemon
        };
        task.turn = Some(turn);
        self.persist(task, entry.order, &writer).map(drop)
    }

    pub(crate) fn reserve_references(&mut self, ids: impl IntoIterator<Item = String>) {
        self.reserved
            .extend(ids.into_iter().filter(|id| !id.is_empty()));
    }

    #[cfg(test)]
    pub(crate) fn create_owned(
        &mut self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
    ) -> Result<Task> {
        self.create_with(from, to, body, worker, TaskOptions::default())
    }

    /// `create_owned` with a declared result and a held gate.
    pub(crate) fn create_with(
        &mut self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
        options: TaskOptions,
    ) -> Result<Task> {
        ensure!(!body.trim().is_empty(), "Provide a task body.");
        super::result::validate_declaration(&options.result)?;
        ensure!(
            !from.identity.is_empty() && !to.identity.is_empty(),
            "Task participants require explicit identities."
        );
        let id = crate::storage_id::allocate(|id| {
            if self.reserved.contains(id) {
                return Ok(true);
            }
            self.disk.occupied(id)
        })?;
        let now = unix_ms();
        let by = Writer::from(&from);
        self.persist(
            Task {
                id,
                from: from.name,
                to: to.name,
                from_id: from.identity,
                to_id: to.identity,
                body,
                status: Status::Queued,
                note: None,
                history: Vec::new(),
                created_ms: now,
                updated_ms: now,
                worker,
                gate: None,
                result: options.result,
                fields: None,
                hold_gate: options.hold_gate,
                project_id: options.projects.task_project(),
                turn: options.raw.then(|| super::WorkerTurn {
                    card_text: options.card_text,
                    ..Default::default()
                }),
                set_aside: None,
            },
            self.next_order,
            &by,
        )
    }
    #[cfg(test)]
    pub(crate) fn create(&mut self, from: String, to: String, body: String) -> Result<Task> {
        self.create_owned(Participant::named(from), Participant::named(to), body, None)
    }
    #[cfg(test)]
    pub(crate) fn create_worker(
        &mut self,
        from: String,
        to: String,
        body: String,
        parent: String,
        durable: bool,
    ) -> Result<Task> {
        let worker = WorkerTask {
            session: to.clone(),
            parent,
            durable,
        };
        self.create_owned(
            Participant::named(from),
            Participant::named(to),
            body,
            Some(worker),
        )
    }
    /// One accepted entry, copied out so no index lock is held into the write.
    fn entry(&self, id: &str) -> Option<Entry> {
        self.view().by_id.get(id).cloned()
    }

    /// Writer-side reads of accepted state, for operations that read and write together.
    pub(crate) fn all(&self) -> Vec<Task> {
        self.view().all()
    }
    pub(crate) fn get_any(&self, id: &str) -> Option<Task> {
        self.view().get_any(id)
    }
    #[cfg(test)]
    pub(crate) fn revision(&self) -> String {
        self.view().revision()
    }
    /// The one-shot reaper also needs the finish observer to have seen every visible end.
    pub(crate) fn visible(&self, who: &str) -> Vec<Task> {
        self.view().visible(who)
    }
    #[cfg(test)]
    pub(crate) fn get(&self, who: &str, id: &str) -> Option<Task> {
        self.view().get(who, id)
    }
    /// Read on the writer, so a write in flight cannot hide an identity from allocation.
    pub(crate) fn participant_identities(&self) -> HashSet<String> {
        self.view().participant_identities()
    }
    /// `who` is the identity the recipient check uses; `by` who writes, usually the
    /// same participant, or the daemon acting for the recipient.
    pub(crate) fn update(
        &mut self,
        who: &str,
        by: impl Into<Writer>,
        id: &str,
        status: Status,
        note: Option<String>,
    ) -> Result<Task> {
        self.update_gated(who, by, id, status, note, None, None)
    }

    /// The recipient's finish (`done`, or `checking` when the gate takes it) with its
    /// structured values, checked against the task's declared result. Every finish of a
    /// task that declares a result must carry them; a task without one takes none.
    pub(crate) fn finish_fields(
        &self,
        who: &str,
        id: &str,
        given: &std::collections::BTreeMap<String, String>,
    ) -> Result<Option<super::result::Fields>> {
        let entry = self.entry(id).context("Task does not exist")?;
        // The recipient first, as `update_gated` does: a refusal of the fields would show
        // anyone the task's declaration.
        ensure!(
            entry.task.recipient_is(who),
            "Only the recipient can update this task."
        );
        let fields = super::result::parse_fields(&entry.task.result, given)?;
        Ok((!entry.task.result.is_empty()).then_some(fields))
    }

    /// `update`, also replacing the finish gate record when `gate` is given. Only the
    /// finish gate moves a task into `checking`; while it is there, the recipient may
    /// only fail it, and the gate settles it with `settle_gate`.
    #[expect(
        clippy::too_many_arguments,
        reason = "one transition: who, author, task, status, note, gate record, result values"
    )]
    pub(crate) fn update_gated(
        &mut self,
        who: &str,
        by: impl Into<Writer>,
        id: &str,
        status: Status,
        note: Option<String>,
        gate: Option<super::Gate>,
        fields: Option<super::result::Fields>,
    ) -> Result<Task> {
        let by = by.into();
        let entry = self.entry(id).context("Task does not exist")?;
        // The recipient owns the work, so only it may revise a final result; root acts as it.
        ensure!(
            entry.task.recipient_is(who),
            "Only the recipient can update this task."
        );
        ensure!(
            entry.task.status != Status::Canceled,
            "Task is canceled. You cannot update it."
        );
        // Terminal results are final: a stray progress would let a later worker exit fail the
        // result. Only `reopen_for_followup` reopens; another terminal status may replace it.
        ensure!(
            !entry.task.status.is_terminal() || status.is_terminal(),
            "Task is finished. Report a revised result with finish or fail instead."
        );
        ensure!(
            entry.task.status != Status::Checking
                || matches!(status, Status::Failed | Status::Canceled),
            "Checks are running on your finish. A failure arrives as your next input; wait for it."
        );
        if status == Status::Canceled {
            let plan = CancellationPlan::prepare(&entry, who, false, false)?;
            return self.cancel(plan, &by, note);
        }
        let mut task = entry.task.clone();
        let order = entry.order;
        // A gate record belongs to one finish. A fresh finish replaces it: a gated one with its
        // own record, an ungated one with none, so a record left from before a follow-up never
        // reads as this finish's verdict. A revised finish of a settled task keeps the verdict;
        // a finish while checks run, and the daemon's settling of a round (the gate's own
        // verdicts), belong to the record already there.
        let fresh = !entry.task.status.is_terminal()
            && entry.task.status != Status::Checking
            && !matches!(by, Writer::Daemon);
        task.record_update(by.label().into(), status, note);
        if gate.is_some() || (fresh && status.is_terminal()) {
            task.gate = gate;
        }
        if fields.is_some() {
            task.fields = fields;
        }
        self.persist(task, order, &by)
    }

    /// Records the runs a gate round started; `None` when the task left `checking`.
    pub(crate) fn set_gate_runs(&mut self, id: &str, runs: Vec<String>) -> Result<Option<Task>> {
        let Some(entry) = self.entry(id).filter(|e| e.task.status == Status::Checking) else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        task.gate.get_or_insert_default().runs = runs;
        self.persist(task, order, &Writer::Daemon).map(Some)
    }

    /// Ends a gate round. Applies only while the task is `checking` on exactly `runs`, so
    /// a watcher left over from a restart, a cancel or an earlier round changes nothing.
    pub(crate) fn settle_gate(
        &mut self,
        id: &str,
        runs: &[String],
        settle: GateSettle,
    ) -> Result<Option<Task>> {
        let Some(entry) = self.entry(id).filter(|e| {
            e.task.status == Status::Checking
                && e.task.gate.as_ref().is_some_and(|gate| gate.runs == runs)
        }) else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        let mut gate = task.gate.clone().unwrap_or_default();
        gate.passed = matches!(settle, GateSettle::Passed(_));
        gate.reason.clear();
        let (status, note) = match settle {
            GateSettle::Retry { note, hand_back } => {
                gate.attempts = gate.attempts.saturating_add(1);
                gate.hand_back = hand_back;
                (Status::Working, note)
            }
            GateSettle::Passed(verdict) => (Status::Done, kept_result(&gate, verdict)),
            // The verdict's reason is recorded on its own: the note also carries the
            // worker's kept result, and a later restore rewrites the note.
            GateSettle::Settle(status, verdict) => {
                gate.reason = Gate::headline(&verdict);
                (status, kept_result(&gate, verdict))
            }
        };
        gate.runs.clear();
        task.gate = Some(gate);
        task.record_update(Writer::DAEMON.into(), status, Some(note));
        self.persist(task, order, &Writer::Daemon).map(Some)
    }

    /// The worker received the failure of its finish `round`: a restart must not send it
    /// again. A later finish has its own record, which this leaves alone.
    pub(crate) fn handed_back(&mut self, id: &str, round: &str) -> Result<()> {
        let Some(entry) = self.entry(id) else {
            return Ok(());
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        match &mut task.gate {
            Some(gate) if gate.round == round && !gate.hand_back.is_empty() => {
                gate.hand_back.clear();
            }
            _ => return Ok(()),
        }
        self.persist(task, order, &Writer::Daemon).map(drop)
    }

    /// A finished task returns to `queued` so the recipient finishes it again and `task wait`
    /// blocks; so does one whose finish is being checked, which ends that round: its verdict
    /// would settle the task without the follow-up's work. Other open tasks stay. The caller
    /// owns authorization.
    pub(crate) fn reopen_for_followup(
        &mut self,
        id: &str,
        expected_recipient: &str,
        by: impl Into<Writer>,
    ) -> Result<Option<Reopened>> {
        let by = by.into();
        let entry = self.entry(id).context("Task is unavailable.")?;
        ensure!(
            entry.task.to_id == expected_recipient,
            "Worker identity changed."
        );
        ensure!(entry.task.status != Status::Canceled, "Task is canceled.");
        if !entry.task.status.is_terminal() && entry.task.status != Status::Checking {
            return Ok(None);
        }
        let previous = entry.task.clone();
        let (order, incarnation) = (entry.order, entry.incarnation);
        let mut task = previous.clone();
        task.record_update(by.label().into(), Status::Queued, Some(REOPEN_NOTE.into()));
        // The previous finish's values and verdict belong to that finish: a wait on the
        // reopened task must not read them as the next result, and the next finish has the
        // gate's retries to itself. They are set aside, and come back if the recipient
        // exits without taking the follow-up.
        let mut set_aside = super::SetAside {
            fields: task.fields.take(),
            ..Default::default()
        };
        if let Some(gate) = &mut task.gate {
            set_aside.passed = std::mem::take(&mut gate.passed);
            set_aside.reason = std::mem::take(&mut gate.reason);
            set_aside.attempts = std::mem::take(&mut gate.attempts);
            gate.hand_back.clear();
            // Without its runs the round's watcher stops, and cancels them.
            gate.runs.clear();
            gate.worker_exited = false;
        }
        task.set_aside = Some(set_aside);
        let history = task.history.len();
        self.persist(task, order, &by)?;
        Ok(Some(Reopened {
            previous,
            order,
            incarnation,
            history,
        }))
    }

    /// Holds a task to its project's finish gate from its next finish on (a flow's
    /// `task.followup(wait=True)` on a task sent without it). Only the sender holds it. A
    /// finished task may be held too: the sender holds it before the follow-up reopens and
    /// delivers, so a recipient finishing right after the delivery is already gated.
    pub(crate) fn hold_gate(&mut self, id: &str, by: impl Into<Writer>) -> Result<Task> {
        let by = by.into();
        let entry = self.entry(id).context("Task is unavailable.")?;
        ensure!(
            entry.task.sent_by(by.identity()),
            "Only the sender can hold a task to the finish gate."
        );
        ensure!(entry.task.status != Status::Canceled, "Task is canceled.");
        if entry.task.hold_gate {
            return Ok(entry.task);
        }
        let mut task = entry.task.clone();
        let order = entry.order;
        task.hold_gate = true;
        self.persist(task, order, &by)
    }

    /// Undo a reopen whose delivery failed; `None` when the task changed since. A task
    /// restored to `checking` is on a new round without runs, which the caller starts: the
    /// reopen ended the old one, so its watcher must not settle the task, least of all by the
    /// runs the reopen canceled. The attempts stay.
    pub(crate) fn restore_reopened(&mut self, mut reopened: Reopened) -> Result<Option<Task>> {
        let Some(entry) = self.entry(&reopened.previous.id).filter(|e| {
            e.incarnation == reopened.incarnation
                && e.order == reopened.order
                && e.task.history.len() == reopened.history
                && e.task.status == Status::Queued
        }) else {
            return Ok(None);
        };
        if reopened.previous.status == Status::Checking {
            let gate = reopened.previous.gate.get_or_insert_default();
            gate.round = crate::storage_id::allocate(|_| Ok(false))?;
            gate.runs.clear();
        }
        // Readers may have cached the reopened record. Restoring its previous
        // history is still a new change to the task.
        reopened.previous.updated_ms =
            crate::clock::unix_ms().max(entry.task.updated_ms.saturating_add(1));
        self.persist(reopened.previous, reopened.order, &Writer::Daemon)
            .map(Some)
    }

    fn cancel(
        &mut self,
        plan: CancellationPlan,
        by: &Writer,
        note: Option<String>,
    ) -> Result<Task> {
        let order = plan.order;
        let task = plan.apply(by.label().into(), note);
        self.persist(task, order, by)
    }

    pub(crate) fn fail_worker(
        &mut self,
        id: &str,
        expected: &str,
        note: String,
    ) -> Result<Option<Task>> {
        let Some(entry) = self
            .entry(id)
            .filter(|e| e.task.worker.is_some() && e.task.to_id == expected)
        else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        if task.status.is_terminal() {
            return Ok(Some(task));
        }
        // The finish gate owns a checking task: its runs end, then it settles the task,
        // as failed when the checks failed, since the worker cannot fix them any more.
        if task.status == Status::Checking {
            task.gate.get_or_insert_default().worker_exited = true;
            self.persist(task, order, &Writer::Daemon)?;
            return Ok(None);
        }
        // The worker never took the reopened task: keep its earlier result.
        if let Some(result) = untaken_reopen(&task).cloned() {
            let mut set_aside = task.set_aside.take().unwrap_or_default();
            let (status, kept) = if result.status == Status::Checking {
                // The follow-up ended the round, so nothing vouches for that result.
                let verdict = format!(
                    "Follow-up not answered ({note}). It stopped the earlier result's checks."
                );
                set_aside.reason.clone_from(&verdict);
                let gate = task.gate.clone().unwrap_or_default();
                (Status::Failed, kept_result(&gate, verdict))
            } else {
                let kept = match result.note {
                    Some(previous) => format!(
                        "Follow-up not answered ({note}). Kept the earlier result: {previous}"
                    ),
                    None => format!("Follow-up not answered ({note}). Kept the earlier result."),
                };
                (result.status, kept)
            };
            task.record_update(Writer::DAEMON.into(), status, Some(kept));
            task.fields = set_aside.fields;
            if let Some(gate) = &mut task.gate {
                gate.passed = set_aside.passed;
                gate.reason = set_aside.reason;
                gate.attempts = set_aside.attempts;
            }
            return self.persist(task, order, &Writer::Daemon).map(Some);
        }
        task.record_update(Writer::DAEMON.into(), Status::Failed, Some(note));
        self.persist(task, order, &Writer::Daemon).map(Some)
    }
    /// `by`'s identity is the authority: only the sender, or a forced removal.
    pub(crate) fn remove(&mut self, by: impl Into<Writer>, id: &str, force: bool) -> Result<Task> {
        let by = by.into();
        let who = by.identity();
        let task = self
            .entry(id)
            .map(|e| e.task)
            .filter(|t| force || t.visible_to(who))
            .context("Task does not exist")?;
        ensure!(
            force || task.sent_by(who),
            "Only the sender can remove task {id}; its result is the sender's to read."
        );
        ensure!(
            force || task.status.is_terminal(),
            "Task is unfinished. Finish, fail, or cancel it before you remove it."
        );
        self.retire(id, &by)?;
        Ok(task)
    }
    pub(crate) fn cancel_many(
        &mut self,
        who: &str,
        by: impl Into<Writer>,
        ids: &[String],
        force: bool,
    ) -> Result<BatchResult> {
        let by = by.into();
        self.batch(who, &by, ids, force, Some(&[]))
    }
    pub(crate) fn cancel_supervised(
        &mut self,
        who: &str,
        by: impl Into<Writer>,
        ids: &[String],
        force: bool,
        supervised: &[String],
    ) -> Result<BatchResult> {
        let by = by.into();
        self.batch(who, &by, ids, force, Some(supervised))
    }
    /// `by`'s identity is the authority, as for `remove`.
    pub(crate) fn remove_many(
        &mut self,
        by: impl Into<Writer>,
        ids: &[String],
        force: bool,
    ) -> Result<BatchResult> {
        let by = by.into();
        self.batch(by.identity(), &by, ids, force, None)
    }
    pub(crate) fn prune(&mut self, by: impl Into<Writer>, all: bool) -> Result<BatchResult> {
        let by = by.into();
        let who = by.identity();
        let index = self.view();
        let ids = index
            .order
            .values()
            .filter(|id| {
                let t = &index.indexed(id).task;
                t.status.is_terminal() && (all || t.sent_by(who))
            })
            .cloned()
            .collect::<Vec<_>>();
        drop(index);
        self.batch(who, &by, &ids, all, None)
    }
    /// Cancels the tasks when `cancel` holds the supervised IDs, else removes them. `who`
    /// is the authority's identity, `by` who the changes are attributed to.
    fn batch(
        &mut self,
        who: &str,
        by: &Writer,
        ids: &[String],
        force: bool,
        cancel: Option<&[String]>,
    ) -> Result<BatchResult> {
        let mut selected = ids
            .iter()
            .filter(|id| !id.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>();
        selected.sort();
        selected.dedup();
        // Plans copy what they commit, so the index read ends before the first write.
        let index = self.view();
        // Stable persisted listing order first; missing IDs sort lexically last.
        selected.sort_by_key(|id| index.by_id.get(id).map_or(u64::MAX, |e| e.order));
        let mut plans = Vec::with_capacity(selected.len());
        for id in &selected {
            let Some(entry) = index.by_id.get(id) else {
                plans.push(BatchChange::Absent);
                continue;
            };
            let task = &entry.task;
            let plan = if let Some(supervised) = cancel {
                let supervising = supervised.contains(id);
                let plan = CancellationPlan::prepare(entry, who, force, supervising)?;
                if task.status == Status::Canceled {
                    BatchChange::Unchanged(plan.task)
                } else {
                    BatchChange::Cancel {
                        plan,
                        by: if force { Writer::host() } else { by.clone() },
                    }
                }
            } else {
                ensure!(
                    force || task.visible_to(who),
                    "Task {id} is not available to this caller."
                );
                ensure!(
                    force || task.sent_by(who),
                    "Only the sender can remove task {id}; its result is the sender's to read."
                );
                ensure!(
                    force || task.status.is_terminal(),
                    "Task {id} is unfinished. Finish, fail, or cancel it before you remove it."
                );
                BatchChange::Remove
            };
            plans.push(plan);
        }
        drop(index);
        let mut result = BatchResult::default();
        for (at, (id, plan)) in selected.iter().zip(plans).enumerate() {
            let change = match plan {
                BatchChange::Absent => {
                    result.absent.push(id.clone());
                    continue;
                }
                BatchChange::Unchanged(task) => {
                    result.unchanged.push(id.clone());
                    result.tasks.push(task);
                    continue;
                }
                BatchChange::Cancel { plan, by } => self.cancel(plan, &by, None).map(|task| {
                    result.tasks.push(task);
                }),
                BatchChange::Remove => self.retire(id, by),
            };
            if let Err(error) = change {
                result.failed.push(BatchFailure {
                    id: id.clone(),
                    error: format!("{error:#}"),
                });
                result
                    .unattempted
                    .extend(selected.iter().skip(at + 1).cloned());
                break;
            }
            result.committed.push(id.clone());
        }
        Ok(result)
    }
}

/// A settled round's note: the worker's kept result, then the verdict.
fn kept_result(gate: &Gate, verdict: String) -> String {
    if gate.finish_note.trim().is_empty() {
        verdict
    } else {
        format!("{}\n\n{verdict}", gate.finish_note)
    }
}

/// Checked, owned transition shared by generic updates and batch cancellation.
/// The serialized store cannot change between preparation and commit. Record the
/// history timestamp at commit, preserving the latest result independently of it.
struct CancellationPlan {
    task: Task,
    order: u64,
}

impl CancellationPlan {
    fn prepare(entry: &Entry, who: &str, force: bool, supervising: bool) -> Result<Self> {
        let task = &entry.task;
        let id = &task.id;
        ensure!(
            force || supervising || task.recipient_is(who),
            "Only the recipient can cancel task {id}."
        );
        ensure!(
            ((supervising || force) && !task.status.is_terminal())
                || matches!(
                    task.status,
                    Status::Queued | Status::Accepted | Status::Canceled
                ),
            "Cancel task {id} only when it is queued or accepted."
        );
        Ok(Self {
            task: task.clone(),
            order: entry.order,
        })
    }

    fn apply(mut self, sender: String, note: Option<String>) -> Task {
        let latest_note = self.task.note.clone();
        self.task.record_update(sender, Status::Canceled, note);
        self.task.note = latest_note;
        self.task
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
