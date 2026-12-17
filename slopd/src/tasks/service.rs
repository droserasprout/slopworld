//! Task policy, authority and accepted indexes. Persistence owns file formats.
//! One blocking owner serializes validation, disk commit and publication. Batches
//! prevalidate completely, then stop at the first failed independent record write.
use super::*;
use crate::clock::unix_ms;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

/// How a finish gate round ends.
#[derive(Debug)]
pub(crate) enum GateSettle {
    /// Back to `working` with one more attempt; the note says what failed.
    Retry(String),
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

/// A follow-up reopened a finished result and no recipient update followed.
fn untaken_reopen(task: &Task) -> bool {
    let [.., result, reopen] = task.history.as_slice() else {
        return false;
    };
    task.status == Status::Queued
        && reopen.status == Status::Queued
        && reopen.note.as_deref() == Some(REOPEN_NOTE)
        && matches!(result.status, Status::Done | Status::Failed)
}

struct Entry {
    task: Task,
    order: u64,
    incarnation: u64,
}

enum BatchChange {
    Absent,
    Unchanged(Task),
    Cancel {
        plan: CancellationPlan,
        sender: String,
    },
    Remove,
}

pub(crate) struct Tasks {
    disk: super::records::Records,
    by_id: HashMap<String, Entry>,
    order: BTreeMap<u64, String>,
    next_order: u64,
    incarnation: u64,
    reserved: HashSet<String>,
    /// Random per load, so a revision never matches across restarts.
    epoch: String,
    changes: u64,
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
            by_id: HashMap::new(),
            order: BTreeMap::new(),
            next_order: 0,
            incarnation: 0,
            reserved: HashSet::new(),
            epoch: uuid::Uuid::new_v4().simple().to_string(),
            changes: 0,
        };
        for (order, task) in values {
            ensure!(
                !store.by_id.contains_key(&task.id),
                "duplicate task identity"
            );
            ensure!(
                !store.order.contains_key(&order),
                "duplicate task storage_order"
            );
            store.publish(task, order)?;
        }
        Ok(store)
    }
    fn publish(&mut self, task: Task, order: u64) -> Result<()> {
        self.next_order = self
            .next_order
            .max(order.checked_add(1).context("task order exhausted")?);
        let incarnation = match self.by_id.get(&task.id) {
            Some(entry) => entry.incarnation,
            None => {
                self.incarnation = self
                    .incarnation
                    .checked_add(1)
                    .context("task incarnation exhausted")?;
                self.incarnation
            }
        };
        self.reserved.insert(task.id.clone());
        self.changes += 1;
        self.order.insert(order, task.id.clone());
        self.by_id.insert(
            task.id.clone(),
            Entry {
                task,
                order,
                incarnation,
            },
        );
        Ok(())
    }
    fn persist(&mut self, task: Task, order: u64) -> Result<Task> {
        // Reserve infallible publication before the disk commit.
        ensure!(
            order < i64::MAX as u64 && self.incarnation < u64::MAX,
            "task metadata exhausted"
        );
        self.disk
            .put(&task, order, self.by_id.contains_key(&task.id))?;
        self.publish(task.clone(), order)?;
        Ok(task)
    }
    fn retire(&mut self, id: &str) -> Result<()> {
        self.disk.retire(id)?;
        if let Some(old) = self.by_id.remove(id) {
            self.order.remove(&old.order);
            self.changes += 1;
        }
        Ok(())
    }
    pub(crate) fn reserve_references(&mut self, ids: impl IntoIterator<Item = String>) {
        self.reserved
            .extend(ids.into_iter().filter(|id| !id.is_empty()));
    }

    pub(crate) fn create_owned(
        &mut self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
    ) -> Result<Task> {
        ensure!(!body.trim().is_empty(), "Provide a task body.");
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
            },
            self.next_order,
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
    pub(crate) fn update(
        &mut self,
        who: &str,
        sender: &str,
        id: &str,
        status: Status,
        note: Option<String>,
    ) -> Result<Task> {
        self.update_gated(who, sender, id, status, note, None)
    }

    /// `update`, also replacing the finish gate record when `gate` is given. Only the
    /// finish gate moves a task into `checking`; while it is there, the recipient may
    /// only fail it, and the gate settles it with `settle_gate`.
    pub(crate) fn update_gated(
        &mut self,
        who: &str,
        sender: &str,
        id: &str,
        status: Status,
        note: Option<String>,
        gate: Option<super::Gate>,
    ) -> Result<Task> {
        let entry = self.by_id.get(id).context("Task does not exist")?;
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
            let plan = CancellationPlan::prepare(entry, who, false, false)?;
            return self.cancel(plan, sender.into(), note);
        }
        let mut task = entry.task.clone();
        let order = entry.order;
        task.record_update(sender.into(), status, note);
        if gate.is_some() {
            task.gate = gate;
        }
        self.persist(task, order)
    }

    /// Records the runs a gate round started; `None` when the task left `checking`.
    pub(crate) fn set_gate_runs(&mut self, id: &str, runs: Vec<String>) -> Result<Option<Task>> {
        let Some(entry) = self
            .by_id
            .get(id)
            .filter(|e| e.task.status == Status::Checking)
        else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        task.gate.get_or_insert_default().runs = runs;
        self.persist(task, order).map(Some)
    }

    /// Ends a gate round. Applies only while the task is `checking` on exactly `runs`, so
    /// a watcher left over from a restart, a cancel or an earlier round changes nothing.
    pub(crate) fn settle_gate(
        &mut self,
        id: &str,
        runs: &[String],
        settle: GateSettle,
    ) -> Result<Option<Task>> {
        let Some(entry) = self.by_id.get(id).filter(|e| {
            e.task.status == Status::Checking
                && e.task.gate.as_ref().is_some_and(|gate| gate.runs == runs)
        }) else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        let mut gate = task.gate.clone().unwrap_or_default();
        let (status, note) = match settle {
            GateSettle::Retry(note) => {
                gate.attempts = gate.attempts.saturating_add(1);
                (Status::Working, note)
            }
            GateSettle::Settle(status, verdict) => {
                let note = if gate.finish_note.trim().is_empty() {
                    verdict
                } else {
                    format!("{}\n\n{verdict}", gate.finish_note)
                };
                (status, note)
            }
        };
        gate.runs.clear();
        task.gate = Some(gate);
        task.record_update("slopd".into(), status, Some(note));
        self.persist(task, order).map(Some)
    }

    /// A finished task returns to `queued` so the recipient finishes it again and `task wait`
    /// blocks; open tasks stay. The caller owns authorization.
    pub(crate) fn reopen_for_followup(
        &mut self,
        id: &str,
        expected_recipient: &str,
        sender: &str,
    ) -> Result<Option<Reopened>> {
        let entry = self.by_id.get(id).context("Task is unavailable.")?;
        ensure!(
            entry.task.to_id == expected_recipient,
            "Worker identity changed."
        );
        ensure!(entry.task.status != Status::Canceled, "Task is canceled.");
        if !entry.task.status.is_terminal() {
            return Ok(None);
        }
        let previous = entry.task.clone();
        let (order, incarnation) = (entry.order, entry.incarnation);
        let mut task = previous.clone();
        task.record_update(sender.into(), Status::Queued, Some(REOPEN_NOTE.into()));
        let history = task.history.len();
        self.persist(task, order)?;
        Ok(Some(Reopened {
            previous,
            order,
            incarnation,
            history,
        }))
    }

    /// Undo a reopen whose delivery failed, unless the task changed since.
    pub(crate) fn restore_reopened(&mut self, reopened: Reopened) -> Result<bool> {
        let unchanged = self.by_id.get(&reopened.previous.id).is_some_and(|e| {
            e.incarnation == reopened.incarnation
                && e.order == reopened.order
                && e.task.history.len() == reopened.history
                && e.task.status == Status::Queued
        });
        if !unchanged {
            return Ok(false);
        }
        self.persist(reopened.previous, reopened.order)?;
        Ok(true)
    }

    fn cancel(
        &mut self,
        plan: CancellationPlan,
        sender: String,
        note: Option<String>,
    ) -> Result<Task> {
        let order = plan.order;
        self.persist(plan.apply(sender, note), order)
    }

    pub(crate) fn fail_worker(
        &mut self,
        id: &str,
        expected: &str,
        note: String,
    ) -> Result<Option<Task>> {
        let Some(entry) = self
            .by_id
            .get(id)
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
            self.persist(task, order)?;
            return Ok(None);
        }
        // The worker never took the reopened task: keep its earlier result.
        if untaken_reopen(&task) {
            let result = task
                .history
                .iter()
                .rev()
                .nth(1)
                .cloned()
                .context("missing reopened result")?;
            let kept = match result.note {
                Some(previous) => {
                    format!("Follow-up not answered ({note}). Kept the earlier result: {previous}")
                }
                None => format!("Follow-up not answered ({note}). Kept the earlier result."),
            };
            task.record_update("slopd".into(), result.status, Some(kept));
            return self.persist(task, order).map(Some);
        }
        task.record_update("slopd".into(), Status::Failed, Some(note));
        self.persist(task, order).map(Some)
    }
    pub(crate) fn remove(&mut self, who: &str, id: &str, force: bool) -> Result<Task> {
        let task = self
            .by_id
            .get(id)
            .map(|e| e.task.clone())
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
        self.retire(id)?;
        Ok(task)
    }
    pub(crate) fn cancel_many(
        &mut self,
        who: &str,
        sender: &str,
        ids: &[String],
        force: bool,
    ) -> Result<BatchResult> {
        self.batch(who, ids, force, Some(sender), &[])
    }
    pub(crate) fn cancel_supervised(
        &mut self,
        who: &str,
        sender: &str,
        ids: &[String],
        force: bool,
        supervised: &[String],
    ) -> Result<BatchResult> {
        self.batch(who, ids, force, Some(sender), supervised)
    }
    pub(crate) fn remove_many(
        &mut self,
        who: &str,
        ids: &[String],
        force: bool,
    ) -> Result<BatchResult> {
        self.batch(who, ids, force, None, &[])
    }
    pub(crate) fn prune(&mut self, who: &str, all: bool) -> Result<BatchResult> {
        let ids = self
            .order
            .values()
            .filter(|id| {
                let t = &self.indexed(id).task;
                t.status.is_terminal() && (all || t.sent_by(who))
            })
            .cloned()
            .collect::<Vec<_>>();
        self.batch(who, &ids, all, None, &[])
    }
    fn batch(
        &mut self,
        who: &str,
        ids: &[String],
        force: bool,
        cancel_sender: Option<&str>,
        supervised: &[String],
    ) -> Result<BatchResult> {
        let mut selected = ids
            .iter()
            .filter(|id| !id.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>();
        selected.sort();
        selected.dedup();
        // Stable persisted listing order first; missing IDs sort lexically last.
        selected.sort_by_key(|id| self.by_id.get(id).map_or(u64::MAX, |e| e.order));
        let mut plans = Vec::with_capacity(selected.len());
        for id in &selected {
            let Some(entry) = self.by_id.get(id) else {
                plans.push(BatchChange::Absent);
                continue;
            };
            let task = &entry.task;
            let plan = if let Some(sender) = cancel_sender {
                let supervising = supervised.contains(id);
                let plan = CancellationPlan::prepare(entry, who, force, supervising)?;
                if task.status == Status::Canceled {
                    BatchChange::Unchanged(plan.task)
                } else {
                    BatchChange::Cancel {
                        plan,
                        sender: if force { HOST.into() } else { sender.into() },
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
                BatchChange::Cancel { plan, sender } => {
                    self.cancel(plan, sender, None).map(|task| {
                        result.tasks.push(task);
                    })
                }
                BatchChange::Remove => self.retire(id),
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
