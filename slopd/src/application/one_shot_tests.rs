//! One-shot reaping from the real task store: a one-shot worker's task reaching a final
//! state is reported once, durable workers and unrelated plain tasks never are, a revised finish is
//! not a second end, a follow-up's new finish is; and a worker that was reopened or holds
//! another open task is not done.
use super::*;
use crate::tasks::{Tasks, Writer};
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    tasks: Tasks,
    receiver: mpsc::UnboundedReceiver<Arc<Ended>>,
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

    fn ends(&mut self) -> Vec<Arc<Ended>> {
        std::iter::from_fn(|| self.receiver.try_recv().ok()).collect()
    }
}

fn end(task: &Task) -> Arc<Ended> {
    Arc::new(Ended {
        task: task.id.clone(),
        identity: task.to_id.clone(),
    })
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

const WORKER: &str = "7777777777777777";

/// A daemon whose live one-shot worker `reviewer` finished its task.
async fn finished_worker() -> (Arc<crate::session::SessionRuntime>, Application, Task) {
    let manager = crate::session::test_manager(crate::config::Config::default());
    let app = Application::from_runtime(&manager);
    let task = manager
        .task_store()
        .run(|tasks| {
            let task = tasks.create_worker(
                "host".into(),
                WORKER.into(),
                "review".into(),
                "host".into(),
                false,
            )?;
            tasks.update(WORKER, Writer::Daemon, &task.id, Status::Done, None)
        })
        .await
        .unwrap();
    let mut session = crate::config::SessionCfg::named("reviewer").with_state_id(WORKER);
    session.worker = true;
    session.task_id.clone_from(&task.id);
    drop(manager.agent_input_fixture(session).await);
    (manager, app, task)
}

#[tokio::test]
async fn a_restart_queues_the_live_one_shot_worker_an_earlier_daemon_left() {
    let (_manager, app, task) = finished_worker().await;
    let mut receiver = app.services.one_shot_ends.take_receiver().unwrap();
    // What the finish itself reported died with the earlier daemon.
    while receiver.try_recv().is_ok() {}
    sweep(&app).await.unwrap();
    assert_eq!(receiver.try_recv().unwrap(), end(&task));
    receiver.try_recv().expect_err("queued once");

    let reopen = task.id.clone();
    app.sessions
        .task_store()
        .run(move |tasks| tasks.reopen_for_followup(&reopen, WORKER, Writer::Daemon))
        .await
        .unwrap()
        .unwrap();
    sweep(&app).await.unwrap();
    assert!(receiver.try_recv().is_err(), "a reopened worker is kept");
}

#[tokio::test]
async fn an_ended_worker_is_stopped() {
    let (manager, app, _) = finished_worker().await;
    let ended = app
        .services
        .one_shot_ends
        .take_receiver()
        .unwrap()
        .try_recv()
        .unwrap();
    reap(&app, &ended).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_none());
    // Gone already: nothing to do.
    reap(&app, &ended).await.unwrap();
}

#[tokio::test]
async fn the_first_timer_cannot_stop_a_worker_during_a_followups_grace() {
    let (manager, app, task) = finished_worker().await;
    let mut receiver = app.services.one_shot_ends.take_receiver().unwrap();
    let first = receiver.try_recv().unwrap();
    manager
        .task_store()
        .run(move |tasks| {
            tasks.reopen_for_followup(&task.id, WORKER, Writer::Daemon)?;
            tasks.update(WORKER, Writer::Daemon, &task.id, Status::Done, None)
        })
        .await
        .unwrap();
    let second = receiver.try_recv().unwrap();
    assert_eq!(first, second, "both timers name the same task and worker");
    reap(&app, &first).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_some());
    reap(&app, &second).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_none());
}

#[tokio::test]
async fn a_followup_holding_the_session_boundary_keeps_the_worker_it_reopens() {
    let (manager, app, task) = finished_worker().await;
    let boundary = manager.session_boundary_fixture().write().await;
    let reaping = tokio::spawn({
        let app = app.clone();
        let ended = app
            .services
            .one_shot_ends
            .take_receiver()
            .unwrap()
            .try_recv()
            .unwrap();
        async move { reap(&app, &ended).await }
    });
    // The reaper now waits for the boundary; the follow-up reopens the task meanwhile.
    tokio::time::sleep(Duration::from_millis(100)).await;
    manager
        .task_store()
        .run(move |tasks| tasks.reopen_for_followup(&task.id, WORKER, Writer::Daemon))
        .await
        .unwrap()
        .unwrap();
    drop(boundary);
    reaping.await.unwrap().unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_failed_attempt_is_made_again() {
    let attempts = std::cell::Cell::new(0);
    until_ok("testing", || {
        attempts.set(attempts.get() + 1);
        let done = attempts.get() == 3;
        async move {
            anyhow::ensure!(done, "not yet");
            Ok(())
        }
    })
    .await;
    assert_eq!(attempts.get(), 3);
}

#[tokio::test]
async fn a_plain_tasks_end_rechecks_a_deferred_one_shot_worker_even_after_restart() {
    let (manager, app, task) = finished_worker().await;
    let mut receiver = app.services.one_shot_ends.take_receiver().unwrap();
    while receiver.try_recv().is_ok() {}
    let extra = manager
        .task_store()
        .create_task("host".into(), WORKER.into(), "more".into())
        .await
        .unwrap();
    sweep(&app).await.unwrap();
    let first = receiver.try_recv().unwrap();
    assert_eq!(first, end(&task));
    reap(&app, &first).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_some());
    assert_eq!(receiver.try_recv(), Err(mpsc::error::TryRecvError::Empty));

    let finished = manager
        .task_store()
        .run(move |tasks| tasks.update(WORKER, Writer::Daemon, &extra.id, Status::Done, None))
        .await
        .unwrap();
    let retry = receiver.try_recv().unwrap();
    assert_eq!(retry, end(&finished));
    reap(&app, &retry).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_none());
}

#[tokio::test]
async fn startup_recovers_a_worker_whose_spawn_task_was_removed_during_grace() {
    let (manager, app, task) = finished_worker().await;
    manager
        .task_store()
        .remove_task_async("host", &task.id, false)
        .await
        .unwrap();
    let mut receiver = app.services.one_shot_ends.take_receiver().unwrap();
    while receiver.try_recv().is_ok() {}
    sweep(&app).await.unwrap();
    let queued = receiver
        .try_recv()
        .expect("a removed spawn task counts as ended");
    assert_eq!(queued, end(&task));
    reap(&app, &queued).await.unwrap();
    assert!(manager.live_config_fixture("reviewer").await.is_none());
}
