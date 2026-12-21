//! One-shot reaping from the real task store: a one-shot worker's task reaching a final
//! state is reported once, durable workers and plain tasks never are, a revised finish is
//! not a second end, a follow-up's new finish is; and a worker that was reopened or holds
//! another open task is not done.
use super::*;
use crate::tasks::{Tasks, Writer};
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    tasks: Tasks,
    receiver: mpsc::UnboundedReceiver<Ended>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let ends = Arc::new(OneShotEnds::new());
    let receiver = ends.take_receiver().unwrap();
    let mut tasks = Tasks::load_records(&dir.path().join("data")).unwrap();
    tasks.observe(ends);
    Fixture {
        _dir: dir,
        tasks,
        receiver,
    }
}

impl Fixture {
    fn worker_task(&mut self, worker: &str, durable: bool) -> Task {
        self.tasks
            .create_worker(
                "lead".into(),
                worker.into(),
                "review".into(),
                "lead".into(),
                durable,
            )
            .unwrap()
    }

    fn set(&mut self, worker: &str, id: &str, status: Status) -> Task {
        self.tasks
            .update(worker, Writer::Daemon, id, status, None)
            .unwrap()
    }

    fn ends(&mut self) -> Vec<Ended> {
        std::iter::from_fn(|| self.receiver.try_recv().ok()).collect()
    }
}

fn end(task: &Task) -> Ended {
    Ended {
        task: task.id.clone(),
        identity: task.to_id.clone(),
    }
}

#[test]
fn a_one_shot_workers_finished_task_is_reported_once() {
    let mut f = fixture();
    let task = f.worker_task("reviewer", false);
    f.set("reviewer", &task.id, Status::Working);
    assert!(f.ends().is_empty(), "working is not an end");
    f.set("reviewer", &task.id, Status::Done);
    assert_eq!(f.ends(), vec![end(&task)]);
    // A revised finish of a finished task is not a second end.
    f.set("reviewer", &task.id, Status::Done);
    assert!(f.ends().is_empty());
}

#[test]
fn failed_and_canceled_end_a_one_shot_worker_too() {
    let mut f = fixture();
    let failed = f.worker_task("a", false);
    f.set("a", &failed.id, Status::Failed);
    let canceled = f.worker_task("b", false);
    f.set("b", &canceled.id, Status::Canceled);
    assert_eq!(f.ends(), vec![end(&failed), end(&canceled)]);
}

#[test]
fn durable_workers_and_plain_tasks_are_never_reported() {
    let mut f = fixture();
    let durable = f.worker_task("keeper", true);
    f.set("keeper", &durable.id, Status::Done);
    let plain = f
        .tasks
        .create("lead".into(), "peer".into(), "hi".into())
        .unwrap();
    f.set("peer", &plain.id, Status::Done);
    assert!(f.ends().is_empty());
}

#[test]
fn a_follow_ups_new_finish_is_a_new_end() {
    let mut f = fixture();
    let task = f.worker_task("reviewer", false);
    f.set("reviewer", &task.id, Status::Done);
    f.tasks
        .reopen_for_followup(&task.id, "reviewer", Writer::Daemon)
        .unwrap()
        .unwrap();
    assert_eq!(f.ends(), vec![end(&task)], "the reopen itself is no end");
    f.set("reviewer", &task.id, Status::Done);
    assert_eq!(f.ends(), vec![end(&task)]);
}

#[test]
fn a_reopened_task_or_another_open_task_keeps_the_worker() {
    let mut f = fixture();
    let task = f.worker_task("reviewer", false);
    f.set("reviewer", &task.id, Status::Done);
    let ended = end(&task);
    assert!(still_done(&ended, &f.tasks.visible("reviewer")));

    f.tasks
        .reopen_for_followup(&task.id, "reviewer", Writer::Daemon)
        .unwrap()
        .unwrap();
    assert!(
        !still_done(&ended, &f.tasks.visible("reviewer")),
        "reopened by a follow-up"
    );
    f.set("reviewer", &task.id, Status::Done);
    assert!(still_done(&ended, &f.tasks.visible("reviewer")));

    f.tasks
        .create("lead".into(), "reviewer".into(), "one more".into())
        .unwrap();
    assert!(
        !still_done(&ended, &f.tasks.visible("reviewer")),
        "another open task"
    );
}

#[test]
fn tasks_the_worker_sent_do_not_keep_it() {
    let mut f = fixture();
    let task = f.worker_task("reviewer", false);
    f.set("reviewer", &task.id, Status::Done);
    f.tasks
        .create("reviewer".into(), "helper".into(), "look".into())
        .unwrap();
    assert!(still_done(&end(&task), &f.tasks.visible("reviewer")));
}
