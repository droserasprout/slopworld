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

#[derive(Clone)]
pub(crate) struct TaskStamp {
    id: String,
    incarnation: u64,
}

/// History note of a follow-up reopen. Worker-exit handling recognizes it.
const REOPEN_NOTE: &str = "Reopened by a follow-up.";

/// A finished task reopened by a follow-up, kept to undo the reopen when delivery fails.
pub(crate) struct Reopened {
    previous: Task,
    order: u64,
    incarnation: u64,
    history: usize,
}

/// The latest update is a follow-up reopen of a `done`/`failed` result, and no
/// recipient update (not even `accept`) followed it.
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
                summary: None,
                created_ms: now,
                updated_ms: now,
                worker,
            },
            self.next_order,
        )
    }
    #[cfg(test)]
    pub(crate) fn create(&mut self, from: String, to: String, body: String) -> Result<Task> {
        self.create_owned(
            Participant {
                name: from.clone(),
                identity: from,
            },
            Participant {
                name: to.clone(),
                identity: to,
            },
            body,
            None,
        )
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
            Participant {
                name: from.clone(),
                identity: from,
            },
            Participant {
                name: to.clone(),
                identity: to,
            },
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

    pub(crate) fn all(&self) -> Vec<Task> {
        self.order
            .values()
            .map(|id| self.indexed(id).task.clone())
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
        let entry = self.by_id.get(id).context("Task does not exist")?;
        ensure!(
            entry.task.recipient_is(who),
            "Only the recipient can update this task."
        );
        ensure!(
            entry.task.status != Status::Canceled,
            "Task is canceled. You cannot update it."
        );
        // Terminal results are final for the recipient and for worker-exit handling: a
        // stray progress after finish must not reopen the task, or a later worker exit
        // would fail the finished result. Only a sender's follow-up reopens it
        // (`reopen_for_followup`); the recipient may still replace a result with another
        // terminal status.
        ensure!(
            !entry.task.status.is_terminal() || status.is_terminal(),
            "Task is finished. Report a revised result with finish or fail instead."
        );
        if status == Status::Canceled {
            let plan = CancellationPlan::prepare(entry, who, false, false)?;
            return self.cancel(plan, sender.into(), note);
        }
        let mut task = entry.task.clone();
        let order = entry.order;
        task.record_update(sender.into(), status, note);
        self.persist(task, order)
    }

    /// Explicit reopen by a follow-up from the task's sender side. A finished
    /// (`done`/`failed`) task returns to `queued` so the recipient can accept, progress
    /// and finish it again, and `task wait` blocks for the revised result. Open tasks
    /// stay as they are. The caller owns authorization and the recipient check.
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

    /// Undo a follow-up reopen whose delivery failed, unless anything changed the
    /// task since (a recipient update, removal, or replacement).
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

    pub(crate) fn stamp(&self, task: &Task) -> Option<TaskStamp> {
        self.by_id
            .get(&task.id)
            .filter(|e| {
                e.task.created_ms == task.created_ms
                    && e.task.body == task.body
                    && e.task.from_id == task.from_id
                    && e.task.to_id == task.to_id
            })
            .map(|e| TaskStamp {
                id: task.id.clone(),
                incarnation: e.incarnation,
            })
    }
    pub(crate) fn set_summary_checked(
        &mut self,
        stamp: &TaskStamp,
        summary: &str,
    ) -> Result<Option<Task>> {
        let Some(entry) = self
            .by_id
            .get(&stamp.id)
            .filter(|e| e.incarnation == stamp.incarnation && e.task.summary.is_none())
        else {
            return Ok(None);
        };
        let mut task = entry.task.clone();
        let order = entry.order;
        if summary.trim().is_empty() {
            return Ok(Some(task));
        }
        task.summary = Some(summary.trim().into());
        self.persist(task, order).map(Some)
    }
    #[cfg(test)]
    pub(crate) fn set_summary(&mut self, id: &str, summary: &str) -> Result<Option<Task>> {
        let Some(entry) = self.by_id.get(id) else {
            return Ok(None);
        };
        let stamp = TaskStamp {
            id: id.into(),
            incarnation: entry.incarnation,
        };
        self.set_summary_checked(&stamp, summary)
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
        // A follow-up reopened a finished task and the worker never took it again:
        // undo the reopen instead of failing the result the worker already gave.
        if untaken_reopen(&task) {
            // Keep the reopen in history and record why the earlier result stands, so
            // the sender's wait and history do not read as a fresh answer.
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
                t.status.is_terminal() && (all || t.visible_to(who))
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
            ((supervising || (force && task.worker.is_some())) && !task.status.is_terminal())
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
