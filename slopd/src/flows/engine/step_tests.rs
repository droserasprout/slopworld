use serde_json::json;

use super::super::harness::{Harness, PROJECT, WAITER, task};
use super::super::host::{DecisionStatus, EngineHost, FailedRun, Gone};
use crate::flows::events::Actor;
use crate::flows::exec::Checked;
use crate::flows::store::{FlowMode, JournalState, Outcome, RunStatus, WaitSpec};

fn task_wait() -> WaitSpec {
    WaitSpec::Task {
        task: "t1".to_owned(),
        gated: false,
    }
}

async fn parked_waiter(h: &Harness) -> String {
    h.host.save("waiter", WAITER, FlowMode::On);
    h.exec()
        .wait("task.wait", task_wait(), Some(h.host.now_ms() + 3_600_000));
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    assert_eq!(h.run(&run.id).await.status, RunStatus::Waiting);
    run.id
}

#[tokio::test]
async fn a_run_steps_to_its_wait_and_finishes_when_the_wait_is_ready() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    assert_eq!(h.exec().calls(), ["worktree.get", "task.get", "task.wait"]);
    let journal = h.journal(&run).await;
    assert_eq!(journal.len(), 2);
    assert_eq!(
        journal[1].state,
        JournalState::Started,
        "a parked call stays in flight"
    );

    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.recheck().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done);
    assert_eq!(row.result, Some(json!("done")));
    assert_eq!(h.host.recorded_kinds(), ["run.started", "run.finished"]);
    let log: Vec<String> = h
        .engine
        .run_detail(&run)
        .await
        .unwrap()
        .unwrap()
        .log
        .into_iter()
        .map(|line| line.line)
        .collect();
    assert_eq!(
        log,
        ["waiting on t1", "finished done"],
        "each print is kept once"
    );
}

#[tokio::test]
async fn a_restart_mid_wait_resumes_the_wait_without_repeating_its_effect() {
    let mut h = Harness::new();
    let run = parked_waiter(&h).await;
    let before = h.exec().calls().len();

    h.restart().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting, "still parked");
    assert_eq!(h.exec().calls().len(), before, "nothing executed again");

    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
    assert_eq!(
        h.exec().calls().len(),
        before,
        "the wait's outcome came from a check"
    );
}

#[tokio::test]
async fn a_wait_past_its_deadline_times_out_and_fails_the_run_at_the_call() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    h.host.advance(3_600_001);
    h.engine.wake_due(h.host.now_ms()).await.unwrap();
    h.settle().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("timeout after 1h"),
        "{:?}",
        row.error
    );
    let journal = h.journal(&run).await;
    assert_eq!(
        journal[1].outcome,
        Some(Outcome::Error("timeout after 1h".to_owned()))
    );
    assert_eq!(*h.exec().timed_out.lock().unwrap(), [task_wait()]);
}

/// [`WAITER`] with `on_timeout="return"`, answering how its wait ended.
async fn parked_returner(h: &Harness) -> String {
    let flow = WAITER
        .replace("timeout=\"1h\"", "timeout=\"1h\", on_timeout=\"return\"")
        .replace(
            "return done.status",
            "return [done.status, done.ok, done.error]",
        );
    h.host.save("waiter", &flow, FlowMode::On);
    h.exec()
        .wait("task.wait", task_wait(), Some(h.host.now_ms() + 3_600_000));
    h.start("waiter", json!({"wt": "w1"})).await.unwrap().id
}

#[tokio::test]
async fn a_timeout_is_a_value_when_the_call_asks_for_it_and_survives_a_restart() {
    let mut h = Harness::new();
    let run = parked_returner(&h).await;
    h.host.advance(3_600_001);
    // The first read of what to return fails: the wait stays, past its deadline.
    h.exec()
        .expired
        .lock()
        .unwrap()
        .push_back(Checked::Unavailable);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);

    h.restart().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(
        row.result,
        Some(json!(["working", false, "timeout after 1h"]))
    );
}

#[tokio::test]
async fn a_task_that_ends_as_its_wait_expires_keeps_its_result() {
    let h = Harness::new();
    let run = parked_returner(&h).await;
    h.host.advance(3_600_001);
    // Open at the check, done by the time the timeout reads it.
    h.exec()
        .expired
        .lock()
        .unwrap()
        .push_back(Checked::Ready(Outcome::Value(task("t1", "done"))));
    h.recheck().await;
    assert_eq!(h.run(&run).await.result, Some(json!(["done", true, ""])));
}

#[tokio::test]
async fn a_sleep_past_its_deadline_completes_with_none() {
    let h = Harness::new();
    h.host.save(
        "sleeper",
        r#"
def main():
    sleep("10m")
    return "awake"

flow(name="Sleeper", on=start(), main=main)
"#,
        FlowMode::On,
    );
    h.exec()
        .wait("sleep", WaitSpec::Sleep, Some(h.host.now_ms() + 600_000));
    let run = h.start("sleeper", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    h.recheck().await;
    assert_eq!(
        h.run(&run).await.status,
        RunStatus::Waiting,
        "not before its deadline"
    );

    h.host.advance(600_000);
    h.engine.wake_due(h.host.now_ms()).await.unwrap();
    h.settle().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done);
    assert_eq!(row.result, Some(json!("awake")));
}

#[tokio::test]
async fn a_decision_wait_parks_the_run_as_needing_you() {
    let h = Harness::new();
    h.host.save(
        "asker",
        r#"
def main():
    a = ask.host(text="ship?", choices={"yes": "Yes", "no": "No"})
    return a.choice

flow(name="Asker", on=start(), main=main)
"#,
        FlowMode::On,
    );
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "dx".to_owned(),
        },
        None,
    );
    let run = h.start("asker", json!({})).await.unwrap().id;
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert_eq!(view.row.status, RunStatus::NeedsYou);
    assert_eq!(view.decision(), Some("dx"));
    assert_eq!(view.waiting_on(), "your decision");

    h.exec().ready(
        &run,
        Outcome::Value(
            json!({"$type": "Answer", "decision": "dx", "choice": "yes", "comment": ""}),
        ),
    );
    h.recheck().await;
    assert_eq!(h.run(&run).await.result, Some(json!("yes")));
}

#[tokio::test]
async fn a_repeated_call_executes_at_its_line_and_its_own_index() {
    let h = Harness::new();
    h.host.save(
        "looper",
        r#"
def main():
    for _ in range(2):
        notify.host(text="again")
    notify.host(text="done")

flow(name="Looper", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let run = h.start("looper", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
    let places = h.exec().places.lock().unwrap().clone();
    assert_eq!(places, [(0, Some(4)), (1, Some(4)), (2, Some(5))]);
}

/// A non-repeatable call recorded `started` with no wait: the daemon stopped mid-call.
async fn crashed_mid_call(h: &Harness, name: &str) -> String {
    h.host.save(
        "deployer",
        r#"
def main(wt: Worktree):
    r = host.run("vm-live", [wt.name])
    return r.ok

flow(name="Deployer", on=start(), inputs={"wt": param.worktree()}, main=main)
"#,
        FlowMode::On,
    );
    let (entered, _release) = h.exec().hold(name);
    let run = h.begin("deployer", json!({"wt": "w1"})).await;
    entered.notified().await;
    run
}

#[tokio::test]
async fn a_call_cut_off_by_a_crash_makes_the_run_uncertain_and_retry_reexecutes_it() {
    let mut h = Harness::new();
    let run = crashed_mid_call(&h, "host.run").await;
    // The daemon dies with the call in flight: a new engine over the same rows.
    h.crash().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Uncertain);
    let asked = h.host.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].title, "host.run may or may not have happened");
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert_eq!(view.waiting_on(), "your decision on an uncertain call");
    assert_eq!(view.decision(), Some("d1"));

    // Still open: re-checks change nothing.
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);
    assert_eq!(h.host.asked.lock().unwrap().len(), 1, "asked once");

    h.exec().value(
        "host.run",
        json!({"$type": "CommandResult", "ok": true, "stdout": "", "stderr": "", "code": 0}),
    );
    h.host.answer("d1", "retry");
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!(true)));
    let runs: Vec<String> = h.exec().calls();
    assert_eq!(
        runs.iter().filter(|name| *name == "host.run").count(),
        2,
        "executed again on retry"
    );
}

#[tokio::test]
async fn skipping_an_uncertain_call_raises_skipped_at_it() {
    let mut h = Harness::new();
    let run = crashed_mid_call(&h, "host.run").await;
    h.crash().await;
    h.host.answer("d1", "skip");
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(row.error.unwrap().contains("skipped by the user"));
    assert_eq!(h.journal(&run).await[0].state, JournalState::Skipped);
}

#[tokio::test]
async fn cancelling_an_uncertain_call_by_its_decision_cancels_the_run() {
    let mut h = Harness::new();
    let run = crashed_mid_call(&h, "host.run").await;
    h.crash().await;
    h.host.answer("d1", "cancel");
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Cancelled);
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        std::slice::from_ref(&run)
    );
}

#[tokio::test]
async fn a_repeatable_call_cut_off_by_a_crash_runs_again_without_asking() {
    let mut h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    h.exec().wait_for_task("t1");
    // Hold the second read (task.get): the first one resolves the input.
    let (entered, _release) = h.exec().hold("task.get");
    let run = h.begin("waiter", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.crash().await;

    assert!(
        h.host.asked.lock().unwrap().is_empty(),
        "a read is retried, not asked"
    );
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    let journal = h.journal(&run).await;
    assert_eq!(journal[0].state, JournalState::Finished);
    assert_eq!(journal[0].call.name, "task.get");
}

#[tokio::test]
async fn a_run_past_its_wall_time_fails_and_its_decisions_are_withdrawn() {
    let h = Harness::new();
    h.host.save(
        "slow",
        r#"
def main(wt: Worktree):
    t = task.get("t1")
    return task.wait_finished(t, timeout="30d").status

flow(name="Slow", on=start(), inputs={"wt": param.worktree()}, limits=limits(wall_time="2h"), main=main)
"#,
        FlowMode::On,
    );
    h.exec().wait_for_task("t1");
    let run = h.start("slow", json!({"wt": "w1"})).await.unwrap().id;
    // The time limit holds although the grant cannot be read any more.
    h.host.grant_broken.lock().unwrap().push("slow".into());
    h.host.advance(3_600_000);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);

    h.host.advance(3_600_000);
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the run exceeded its wall time"));
    assert_eq!(
        *h.host.withdrawn_runs.lock().unwrap(),
        std::slice::from_ref(&run)
    );
    assert_eq!(h.host.recorded_kinds(), ["run.started", "run.finished"]);
}

#[tokio::test]
async fn a_run_whose_flow_is_gone_fails_at_its_next_step() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    *h.host.gone.lock().unwrap() = Some(Gone::Flow);
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the flow was deleted"));
}

#[tokio::test]
async fn turning_a_flow_off_keeps_its_live_runs_but_deleting_it_fails_them() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    h.host.set_mode("waiter", FlowMode::Off);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.recheck().await;
    assert_eq!(
        h.run(&run).await.status,
        RunStatus::Done,
        "an Off flow's run continues"
    );

    let second = {
        h.host.set_mode("waiter", FlowMode::On);
        h.exec().wait_for_task("t1");
        h.start("waiter", json!({"wt": "w2"})).await.unwrap().id
    };
    h.host.flows.lock().unwrap().clear();
    h.recheck().await;
    let row = h.run(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the flow was deleted"));
}

#[tokio::test]
async fn worker_limits_fail_the_spawn_at_its_call() {
    let h = Harness::new();
    h.host.save(
        "spawner",
        r#"
def main(wt: Worktree):
    w = worker.spawn(template="t", worktree=wt, task="go")
    return w.agent.name

flow(name="Spawner", on=start(), inputs={"wt": param.worktree()}, limits=limits(workers_per_day=1, live_workers=3), main=main)
"#,
        FlowMode::On,
    );
    let worker = json!({"$type": "Worker", "agent": {"$type": "Agent", "id": "a", "name": "w-1"}, "task": task("t", "queued")});
    h.exec().value("worker.spawn", worker.clone());
    let first = h.start("spawner", json!({"wt": "w1"})).await.unwrap().id;
    assert_eq!(h.run(&first).await.status, RunStatus::Done);

    h.exec().value("worker.spawn", worker);
    let second = h.start("spawner", json!({"wt": "w2"})).await.unwrap().id;
    let row = h.run(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("workers_per_day=1"),
        "{:?}",
        row.error
    );
    assert_eq!(
        h.exec()
            .calls()
            .iter()
            .filter(|name| *name == "worker.spawn")
            .count(),
        1,
        "the refused spawn never reached the executor"
    );

    // Live workers, counted by the host.
    h.host.advance(25 * 3_600_000);
    h.host.set_live_workers(3);
    let third = h.start("spawner", json!({"wt": "w3"})).await.unwrap().id;
    assert!(
        h.run(&third)
            .await
            .error
            .unwrap()
            .contains("live_workers=3")
    );
}

#[tokio::test]
async fn a_script_error_fails_the_run_with_its_line() {
    let h = Harness::new();
    h.host.save(
        "broken",
        r#"
def main():
    fail("nope")

flow(name="Broken", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let run = h.start("broken", json!({})).await.unwrap().id;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    let error = row.error.unwrap();
    assert!(error.starts_with("line 3:"), "{error}");
    assert!(error.contains("nope"), "{error}");
}

/// The runs reported to the user as failed, with their errors.
fn reported(h: &Harness) -> Vec<(String, String)> {
    let failed = h.host.failed.lock().unwrap();
    failed
        .iter()
        .map(|failed| (failed.run.clone(), failed.error.clone()))
        .collect()
}

#[tokio::test]
async fn a_failed_run_is_reported_once_with_its_subject_and_not_again_after_a_restart() {
    let mut h = Harness::new();
    let run = parked_waiter(&h).await;
    h.host.advance(3_600_001);
    h.engine.wake_due(h.host.now_ms()).await.unwrap();
    h.settle().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    let failed = h.host.failed.lock().unwrap().clone();
    assert_eq!(
        failed,
        [FailedRun {
            project: PROJECT.to_owned(),
            run: run.clone(),
            flow: "waiter".to_owned(),
            subject: Some(json!({"$ref": "worktree", "id": "w1", "label": "w1"})),
            error: row.error.unwrap(),
            dry_run: false,
        }]
    );

    h.restart().await;
    h.recheck().await;
    assert_eq!(reported(&h).len(), 1, "a restart reports nothing again");
}

#[tokio::test]
async fn runs_that_are_done_or_cancelled_are_not_reported_as_failed() {
    let h = Harness::new();
    let done = parked_waiter(&h).await;
    h.exec().ready(&done, Outcome::Value(task("t1", "done")));
    h.recheck().await;
    assert_eq!(h.run(&done).await.status, RunStatus::Done);

    let cancelled = parked_waiter(&h).await;
    h.engine
        .act(
            &cancelled,
            super::super::actions::RunAction::Cancel,
            &Actor::Host,
        )
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.run(&cancelled).await.status, RunStatus::Cancelled);
    assert_eq!(reported(&h), []);
}

#[tokio::test]
async fn a_failed_child_is_reported_only_when_its_parent_has_ended() {
    let h = Harness::new();
    let failing = r#"
def main():
    fail("nope")

flow(name="Child", on=start(), main=main)
"#;
    h.host.save("child", failing, FlowMode::On);
    let parent = parked_waiter(&h).await;
    let parent = h.run(&parent).await;
    let ctx = super::super::step::context(&parent, Default::default(), h.host.now_ms());
    let child = async || {
        let started = h.engine.start_child(&ctx, "child", &json!({})).await;
        let Outcome::Value(run) = started else {
            panic!("child refused: {started:?}");
        };
        h.settle().await;
        let id = run["id"].as_str().unwrap().to_owned();
        let row = h.run(&id).await;
        assert_eq!(row.status, RunStatus::Failed);
        assert_eq!(row.parent.as_ref(), Some(&parent.id));
        id
    };
    child().await;
    assert_eq!(reported(&h), [], "the live parent reads the result");

    // The parent ends while its child is in a call, so nobody reads the child's result.
    let waiting = r#"
def main():
    task.get("t1")
    fail("nope")

flow(name="Child", on=start(), main=main)
"#;
    h.host.save("child", waiting, FlowMode::On);
    let (entered, release) = h.exec().hold("task.get");
    let orphan = {
        let end_parent = async {
            entered.notified().await;
            h.engine
                .act(
                    &parent.id,
                    super::super::actions::RunAction::Cancel,
                    &Actor::Host,
                )
                .await
                .unwrap();
            release.notify_one();
        };
        tokio::join!(child(), end_parent).0
    };
    let reported = reported(&h);
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].0, orphan);
    assert!(reported[0].1.contains("nope"), "{}", reported[0].1);
}

#[tokio::test]
async fn a_run_whose_row_no_longer_decodes_is_reported_when_it_fails() {
    let mut h = Harness::new();
    let run = parked_waiter(&h).await;
    let id = run.clone();
    h.engine
        .db(move |db| {
            db.execute("UPDATE runs SET inputs = '{not json' WHERE id = ?1", [id])?;
            Ok(())
        })
        .await
        .unwrap();
    h.restart().await;
    let failed = reported(&h);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, run);
    assert!(failed[0].1.contains("unreadable"), "{}", failed[0].1);
    h.restart().await;
    assert_eq!(reported(&h).len(), 1);
}

#[tokio::test]
async fn a_cancel_while_a_call_executes_stops_the_run_and_cleans_up_again() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    let (entered, release) = h.exec().hold("task.get");
    let run = h.begin("waiter", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.engine
        .act(&run, super::super::actions::RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    release.notify_one();
    h.settle().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Cancelled);
    assert_eq!(row.error.as_deref(), Some("cancelled by host"));
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        [run.clone(), run.clone()],
        "cleanup ran at the cancel and again after the call that was in flight"
    );
    assert_eq!(h.journal(&run).await[0].state, JournalState::Started);
}

#[tokio::test]
async fn a_flow_in_dry_run_starts_dry_runs_whose_calls_execute_dry() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::DryRun);
    h.exec().wait_for_task("t1");
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    assert_eq!(run.mode, FlowMode::DryRun);
    assert!(
        h.exec()
            .executed
            .lock()
            .unwrap()
            .iter()
            .all(|(_, mode, _)| *mode == FlowMode::DryRun)
    );
}

#[tokio::test]
async fn a_failed_dry_run_is_reported_as_one() {
    let h = Harness::new();
    let failing = r#"
def main():
    fail("nope")

flow(name="Broken", on=start(), main=main)
"#;
    h.host.save("broken", failing, FlowMode::DryRun);
    let run = h.start("broken", json!({})).await.unwrap();
    h.settle().await;
    assert_eq!(h.run(&run.id).await.status, RunStatus::Failed);
    let failed = h.host.failed.lock().unwrap().clone();
    assert_eq!(failed.len(), 1);
    assert!(failed[0].dry_run);
}

#[tokio::test]
async fn a_grant_that_cannot_be_read_retries_the_step_instead_of_failing_the_run() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.host
        .grant_failures
        .store(1, std::sync::atomic::Ordering::Release);
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Waiting, "{:?}", row.error);
    assert!(h.host.withdrawn_runs.lock().unwrap().is_empty());

    // The store answers again: the retry steps it on.
    h.host.advance(super::super::service::RETRY_MS);
    h.engine.wake_due(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
}

#[tokio::test]
async fn a_run_cancelled_while_its_uncertain_call_is_asked_withdraws_the_new_decision() {
    let mut h = Harness::new();
    let run = crashed_mid_call(&h, "host.run").await;
    *h.host.end_on_ask.lock().unwrap() = Some(h.dir.path().join(crate::flows::store::FILE_NAME));
    h.crash().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Cancelled);
    assert_eq!(h.host.asked.lock().unwrap().len(), 1);
    assert_eq!(
        *h.host.withdrawn.lock().unwrap(),
        ["d1"],
        "no open decision left"
    );
}

#[tokio::test]
async fn an_uncertain_call_asked_before_a_crash_is_not_asked_again() {
    let mut h = Harness::new();
    let run = crashed_mid_call(&h, "host.run").await;
    h.crash().await;
    assert_eq!(h.host.asked.lock().unwrap().len(), 1);
    // Cut off after asking, before parking: the decision is open, the wait is not there.
    let id = run.clone();
    h.engine
        .db(move |db| super::super::runs::clear_wait(db, &id))
        .await
        .unwrap();
    h.recheck().await;
    assert_eq!(h.host.asked.lock().unwrap().len(), 1, "asked once");
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert_eq!(view.decision(), Some("d1"), "parked on the first decision");
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);
}

const ASKER: &str = r#"
def main():
    return ask.host(text="Go?", choices={"yes": "Yes"}, deadline="1h").choice

flow(name="Asker", on=start(), main=main)
"#;

#[tokio::test]
async fn a_decision_past_its_deadline_is_withdrawn_with_the_timeout() {
    let h = Harness::new();
    h.host.save("asker", ASKER, FlowMode::On);
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d7".to_owned(),
        },
        Some(h.host.now_ms() + 3_600_000),
    );
    let run = h.start("asker", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::NeedsYou);
    h.host.advance(3_600_000);
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(row.error.unwrap().contains("timeout after 1h"));
    assert_eq!(*h.host.withdrawn.lock().unwrap(), ["d7"]);
    assert_eq!(
        *h.host.withdrawn_runs.lock().unwrap(),
        std::slice::from_ref(&run),
        "and whatever else the run left open"
    );
}

#[tokio::test]
async fn a_run_that_ends_done_withdraws_its_open_decisions() {
    let h = Harness::new();
    h.host.save(
        "quick",
        r#"
def main():
    return 1

flow(name="Quick", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let run = h.start("quick", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
    assert_eq!(
        *h.host.withdrawn_runs.lock().unwrap(),
        std::slice::from_ref(&run)
    );
}

#[tokio::test]
async fn a_run_failed_while_a_call_opened_a_decision_withdraws_it_after_the_call() {
    let h = Harness::new();
    h.host.save("asker", ASKER, FlowMode::On);
    let (entered, release) = h.exec().hold("ask.host");
    let run = h.begin("asker", json!({})).await;
    entered.notified().await;
    // Failed outside the lane while ask.host runs (it opens its decision meanwhile).
    let id = run.clone();
    h.engine
        .db(move |db| {
            super::super::runs::finish_run(
                db,
                &id,
                &super::super::runs::Finish::Failed("the run exceeded its wall time".into()),
                super::super::runs::Settle::Outside,
                0,
            )
        })
        .await
        .unwrap();
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d7".to_owned(),
        },
        None,
    );
    release.notify_one();
    h.settle().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Failed);
    assert_eq!(
        *h.host.withdrawn_runs.lock().unwrap(),
        std::slice::from_ref(&run),
        "withdrawn after the call that opened it"
    );
    assert!(
        h.exec().cancelled.lock().unwrap().is_empty(),
        "not cancelled"
    );
}

#[tokio::test]
async fn reassign_reads_its_agent_without_failing_the_run() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    h.exec().wait_for_task("t1");
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    // Past its wall time: only the lane may fail it.
    h.host.advance(8 * 86_400_000);
    let row = h.run(&run).await;
    let agent = h.engine.resolve_agent(&row, "slop-2").await.unwrap();
    assert_eq!(agent["name"], "slop-2");
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    assert!(h.host.withdrawn_runs.lock().unwrap().is_empty());
}

// ── Guards between effects ──

/// Reads two tasks, then returns the second's id.
const READER: &str = r#"
def main():
    a = task.get("t1")
    b = task.get("t2")
    return b.id

flow(name="Reader", on=start(), main=main)
"#;

/// Reads one task and returns its id.
const ONE_READ: &str = r#"
def main():
    a = task.get("t1")
    return a.id

flow(name="OneRead", on=start(), main=main)
"#;

/// Starts `flow` with its first `task.get` held; `change` runs while the call executes.
async fn across_a_long_call(h: &Harness, flow: &str, change: impl FnOnce(&Harness)) -> String {
    let (entered, release) = h.exec().hold("task.get");
    let run = h.begin(flow, json!({})).await;
    entered.notified().await;
    change(h);
    release.notify_one();
    h.settle().await;
    run
}

#[tokio::test]
async fn a_long_call_past_the_wall_time_fails_the_run_before_its_next_call() {
    let h = Harness::new();
    h.host.save("reader", READER, FlowMode::On);
    let run = across_a_long_call(&h, "reader", |h| h.host.advance(8 * 86_400_000)).await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the run exceeded its wall time"));
    assert_eq!(h.exec().calls(), ["task.get"], "the next call never ran");
}

#[tokio::test]
async fn a_long_call_past_the_wall_time_fails_the_run_instead_of_succeeding() {
    let h = Harness::new();
    h.host.save("one", ONE_READ, FlowMode::On);
    let run = across_a_long_call(&h, "one", |h| h.host.advance(8 * 86_400_000)).await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the run exceeded its wall time"));
    assert_eq!(row.result, None);
}

#[tokio::test]
async fn a_flow_gone_during_a_long_call_fails_the_run_before_its_next_call() {
    let h = Harness::new();
    h.host.save("reader", READER, FlowMode::On);
    let run = across_a_long_call(&h, "reader", |h| {
        *h.host.gone.lock().unwrap() = Some(Gone::Flow);
    })
    .await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the flow was deleted"));
    assert_eq!(h.exec().calls(), ["task.get"], "the next call never ran");
}

#[tokio::test]
async fn permissions_changed_during_a_long_call_reach_the_next_call() {
    let h = Harness::new();
    h.host.save("reader", READER, FlowMode::On);
    let run = across_a_long_call(&h, "reader", |h| {
        h.host.grant.lock().unwrap().host_commands = vec!["deploy".to_owned()];
    })
    .await;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
    let executed = h.exec().executed.lock().unwrap().clone();
    assert_eq!(executed.len(), 2);
    let commands = h.exec().commands.lock().unwrap().clone();
    assert_eq!(commands, [Vec::<String>::new(), vec!["deploy".to_owned()]]);
}

// ── Worker reservations ──

const SPAWNER_ONE_LIVE: &str = r#"
def main(wt: Worktree):
    w = worker.spawn(template="t", worktree=wt, task="go")
    return w.agent.name

flow(name="Spawner", on=start(), inputs={"wt": param.worktree()}, limits=limits(live_workers=1), main=main)
"#;

fn spawned_worker() -> serde_json::Value {
    json!({"$type": "Worker", "agent": {"$type": "Agent", "id": "a", "name": "w-1"}, "task": task("t", "queued")})
}

fn spawns(h: &Harness) -> usize {
    h.exec()
        .calls()
        .iter()
        .filter(|name| *name == "worker.spawn")
        .count()
}

#[tokio::test]
async fn a_spawn_in_flight_holds_the_flow_s_worker_cap_against_another_run() {
    let h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    let (entered, release) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;

    // The host counts no live worker yet: only the reservation holds the cap.
    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    let row = h.until_ended(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    let error = row.error.unwrap();
    assert!(error.contains("is spawning 1"), "{error}");
    assert!(error.contains("live_workers=1"), "{error}");
    assert_eq!(
        spawns(&h),
        1,
        "the refused spawn never reached the executor"
    );

    h.exec().value("worker.spawn", spawned_worker());
    release.notify_one();
    h.settle().await;
    assert_eq!(h.run(&first).await.status, RunStatus::Done);
}

#[tokio::test]
async fn a_retried_uncertain_spawn_is_held_against_the_worker_cap() {
    let mut h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    let (entered, _release) = h.exec().hold("worker.spawn");
    let run = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.crash().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);

    h.host.set_live_workers(1);
    h.exec().value("worker.spawn", spawned_worker());
    h.host.answer("d1", "retry");
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("live_workers=1"),
        "{:?}",
        row.error
    );
    assert_eq!(spawns(&h), 1, "the retry was refused, not executed");
}

// ── Decisions past their deadline ──

#[tokio::test]
async fn an_answer_stored_before_the_deadline_wins_over_the_timeout_after_a_restart() {
    let mut h = Harness::new();
    h.host.save("asker", ASKER, FlowMode::On);
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d1".to_owned(),
        },
        Some(h.host.now_ms() + 3_600_000),
    );
    h.host
        .decisions
        .lock()
        .unwrap()
        .insert("d1".to_owned(), DecisionStatus::Open);
    let run = h.start("asker", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::NeedsYou);

    // Answered in time, but the daemon is down until after the deadline.
    h.host.answer("d1", "yes");
    h.exec().ready(
        &run,
        Outcome::Value(
            json!({"$type": "Answer", "decision": "d1", "choice": "yes", "comment": ""}),
        ),
    );
    h.host.advance(2 * 3_600_000);
    h.restart().await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!("yes")));
}

#[tokio::test]
async fn an_open_decision_past_the_deadline_is_withdrawn_and_times_out() {
    let h = Harness::new();
    h.host.save("asker", ASKER, FlowMode::On);
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d1".to_owned(),
        },
        Some(h.host.now_ms() + 3_600_000),
    );
    h.host
        .decisions
        .lock()
        .unwrap()
        .insert("d1".to_owned(), DecisionStatus::Open);
    let run = h.start("asker", json!({})).await.unwrap().id;
    h.host.advance(3_600_000);
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(row.error.unwrap().contains("timeout after 1h"));
    assert_eq!(
        h.host.decisions.lock().unwrap().get("d1"),
        Some(&DecisionStatus::Closed)
    );
}

// ── Parking ──

#[tokio::test]
async fn a_wait_parks_with_its_status_or_not_at_all() {
    let mut h = Harness::new();
    h.host.save("asker", ASKER, FlowMode::On);
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d7".to_owned(),
        },
        None,
    );
    // The status write fails after the wait was written (a crash between them).
    let db = crate::flows::store::open(&h.dir.path().join(crate::flows::store::FILE_NAME)).unwrap();
    db.execute_batch(
        "CREATE TRIGGER crash BEFORE UPDATE OF status ON runs WHEN NEW.status = 'needs_you'
         BEGIN SELECT RAISE(ABORT, 'crashed'); END;",
    )
    .unwrap();
    let run = h.start("asker", json!({})).await.unwrap().id;
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert!(view.wait.is_none(), "no wait without its status");
    assert_eq!(view.row.status, RunStatus::Running);

    db.execute_batch("DROP TRIGGER crash").unwrap();
    h.restart().await;
    // The ask is in flight without a wait: whether it happened is the user's call.
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);
}

// ── Re-review ──

#[tokio::test]
async fn a_spawn_executing_at_its_run_s_cancel_keeps_its_reservation_and_counts_when_it_returns() {
    let h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    let (entered, release) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.engine
        .act(
            &first,
            super::super::actions::RunAction::Cancel,
            &Actor::Host,
        )
        .await
        .unwrap();

    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    let row = h.until_ended(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("is spawning 1"),
        "{:?}",
        row.error
    );

    h.exec().value("worker.spawn", spawned_worker());
    release.notify_one();
    h.settle().await;
    assert_eq!(
        h.reservations().await,
        [(
            first.clone(),
            0,
            0,
            "bound".to_owned(),
            Some("a".to_owned())
        )],
        "settled after the cancel"
    );
    assert_eq!(
        h.workers_charged("spawner").await,
        1,
        "the cancelled run's spawn counts against the day"
    );
    assert!(h.pending_cleanups().await.is_empty());
}

#[tokio::test]
async fn a_retry_whose_replay_fails_does_not_dispatch_the_spawn() {
    let mut h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    let (entered, _release) = h.exec().hold("worker.spawn");
    let run = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.crash().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);

    // The replay now fails (as a child over its limits does): no declaration, no verdict.
    let id = run.clone();
    h.engine
        .db(move |db| {
            db.execute(
                "UPDATE sources SET text = 'fail(\"over its limits\")'
                 WHERE hash = (SELECT entry FROM runs WHERE id = ?1)",
                [&id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    h.host.set_live_workers(1);
    h.exec().value("worker.spawn", spawned_worker());
    h.host.answer("d1", "retry");
    h.recheck().await;
    assert_eq!(
        h.run(&run).await.status,
        RunStatus::Uncertain,
        "retried later"
    );
    assert_eq!(spawns(&h), 1, "never dispatched without the pinned limits");
}

/// Parks ASKER on decision `d1` with a 1h deadline that only the wait carries.
async fn parked_asker(h: &Harness) -> String {
    h.host.save("asker", ASKER, FlowMode::On);
    h.exec().wait(
        "ask.host",
        WaitSpec::Decision {
            decision: "d1".to_owned(),
        },
        Some(h.host.now_ms() + 3_600_000),
    );
    h.host
        .decisions
        .lock()
        .unwrap()
        .insert("d1".to_owned(), DecisionStatus::Open);
    let run = h.start("asker", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::NeedsYou);
    run
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_past_the_deadline_is_read_again_not_timed_out() {
    let h = Harness::new();
    let run = parked_asker(&h).await;
    h.host.answer("d1", "yes");
    h.host.advance(2 * 3_600_000);
    // The executor's read of the answer comes back Pending (a busy store).
    h.recheck().await;
    assert_eq!(
        h.run(&run).await.status,
        RunStatus::NeedsYou,
        "still parked"
    );

    h.exec().ready(
        &run,
        Outcome::Value(
            json!({"$type": "Answer", "decision": "d1", "choice": "yes", "comment": ""}),
        ),
    );
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!("yes")));
}

#[tokio::test]
async fn an_answer_stored_after_the_deadline_loses_to_the_timeout() {
    let h = Harness::new();
    let run = parked_asker(&h).await;
    // The engine's tick is late: the answer lands after the deadline, before the timeout.
    h.host.advance(3_600_000 + 1);
    h.host.answer("d1", "yes");
    h.exec().ready(
        &run,
        Outcome::Value(
            json!({"$type": "Answer", "decision": "d1", "choice": "yes", "comment": ""}),
        ),
    );
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(row.error.unwrap().contains("timeout after 1h"));
}

#[tokio::test]
async fn a_slow_grant_read_that_crosses_the_wall_time_fails_the_run_instead_of_succeeding() {
    let h = Harness::new();
    h.host.save("one", ONE_READ, FlowMode::On);
    // Reads: admission, the step's guard, the guard before `task.get`, the guard before
    // success; the last one is slow enough to cross the wall time.
    *h.host.grant_takes_ms.lock().unwrap() = [0, 0, 0, 8 * 86_400_000].into();
    let run = h.start("one", json!({})).await.unwrap().id;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("the run exceeded its wall time"));
    assert_eq!(row.result, None);
    assert_eq!(h.exec().calls(), ["task.get"]);
}

#[tokio::test]
async fn a_spawn_whose_worker_is_already_visible_counts_once() {
    let h = Harness::new();
    h.host.save(
        "spawner",
        &SPAWNER_ONE_LIVE.replace("live_workers=1", "live_workers=2"),
        FlowMode::On,
    );
    let (entered, release) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    // The first spawn's worker is up; its outcome is not recorded yet.
    *h.host.live_workers.lock().unwrap() = vec![super::super::host::LiveWorker {
        run: first.clone(),
        agent: "id-w-1".to_owned(),
    }];

    h.exec().value("worker.spawn", spawned_worker());
    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    let row = h.until_ended(&second).await;
    assert_eq!(
        row.status,
        RunStatus::Done,
        "one worker of two: {:?}",
        row.error
    );

    h.exec().value("worker.spawn", spawned_worker());
    release.notify_one();
    h.settle().await;
    assert_eq!(h.run(&first).await.status, RunStatus::Done);
}

// ── Capacity decisions (serialized per flow) and cancels (under the run's lock) ──

fn live(run: &str, agent: &str) -> super::super::host::LiveWorker {
    super::super::host::LiveWorker {
        run: run.to_owned(),
        agent: agent.to_owned(),
    }
}

fn worker_named(agent: &str) -> serde_json::Value {
    json!({"$type": "Worker", "agent": {"$type": "Agent", "id": agent, "name": "w"}, "task": task("t", "queued")})
}

// Finding 1: B's live snapshot misses A's worker, and A records its spawn before B decides.
#[tokio::test]
async fn a_spawn_recorded_while_another_run_reads_live_workers_still_holds_the_cap() {
    let h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    let (entered, release) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;

    let (reading, read) = h.host.hold_live_read();
    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    reading.notified().await;
    // B holds a snapshot with no live worker; A's worker comes up and A records it.
    h.host
        .live_workers
        .lock()
        .unwrap()
        .push(live(&first, "id-a"));
    h.exec().value("worker.spawn", worker_named("id-a"));
    release.notify_one();
    assert_eq!(h.until_ended(&first).await.status, RunStatus::Done);

    read.notify_one();
    let row = h.until_ended(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("1 live workers"),
        "{:?}",
        row.error
    );
    assert_eq!(spawns(&h), 1, "no second worker");
}

// Finding 2: a cancel landing while the final guard reads the grant waits for the call to
// start; nothing starts after the cancel returned.
#[tokio::test]
async fn a_cancel_during_the_final_grant_read_waits_until_the_call_started() {
    let h = Harness::new();
    h.host.save("one", ONE_READ, FlowMode::On);
    // Reads: admission, the step's guard, the guard before `task.get`.
    let (reading, read) = h.host.hold_grant_read(3);
    let (entered, release) = h.exec().hold("task.get");
    let run = h.begin("one", json!({})).await;
    reading.notified().await;

    let cancel = tokio::spawn({
        let engine = std::sync::Arc::clone(&h.engine);
        let run = run.clone();
        async move {
            engine
                .act(&run, super::super::actions::RunAction::Cancel, &Actor::Host)
                .await
                .map(|row| row.status)
                .map_err(|error| error.to_string())
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    assert!(!cancel.is_finished(), "the cancel waits on the run's lock");

    read.notify_one();
    entered.notified().await;
    let cancelled = cancel.await.unwrap();
    assert_eq!(cancelled, Ok(RunStatus::Cancelled));
    let started_before_cancel = h.exec().calls();
    assert_eq!(started_before_cancel, ["task.get"]);

    release.notify_one();
    h.settle().await;
    assert_eq!(
        h.exec().calls(),
        started_before_cancel,
        "nothing after the cancel"
    );
    assert_eq!(h.run(&run).await.status, RunStatus::Cancelled);
}

// Finding 2, the other order: a cancel that ends the run first stops the call from starting.
#[tokio::test]
async fn a_cancel_before_the_final_guard_keeps_the_call_from_starting() {
    let h = Harness::new();
    h.host.save("one", ONE_READ, FlowMode::On);
    // The step's own guard (read 2) is held, before the final guard takes the run's lock.
    let (reading, read) = h.host.hold_grant_read(2);
    let run = h.begin("one", json!({})).await;
    reading.notified().await;
    h.engine
        .act(&run, super::super::actions::RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    read.notify_one();
    h.settle().await;
    assert!(h.exec().calls().is_empty());
    assert_eq!(h.run(&run).await.status, RunStatus::Cancelled);
}

const SPAWNER_TWO_LIVE: &str = r#"
def main(wt: Worktree):
    w = worker.spawn(template="t", worktree=wt, task="go")
    return w.agent.name

flow(name="Spawner", on=start(), inputs={"wt": param.worktree()}, limits=limits(live_workers=2), main=main)
"#;

// Finding 3: a crash leaves A's worker live with no outcome; A's retry runs beside it, and a
// concurrent run counts both the original and the retry.
#[tokio::test]
async fn a_retry_beside_its_live_original_worker_fills_the_cap_for_another_run() {
    let mut h = Harness::new();
    h.host.save("spawner", SPAWNER_TWO_LIVE, FlowMode::On);
    let (entered, _cut_off) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.host
        .live_workers
        .lock()
        .unwrap()
        .push(live(&first, "id-a"));
    h.crash().await;
    assert_eq!(h.run(&first).await.status, RunStatus::Uncertain);

    let (retrying, release) = h.exec().hold("worker.spawn");
    h.host.answer("d1", "retry");
    h.engine.wake_all().await.unwrap();
    retrying.notified().await;

    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    let row = h.until_ended(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error
            .as_deref()
            .unwrap()
            .contains("1 live workers and is spawning 1"),
        "{:?}",
        row.error
    );
    assert_eq!(spawns(&h), 2, "the original and the retry, no third");

    h.exec().value("worker.spawn", worker_named("id-a2"));
    release.notify_one();
    h.settle().await;
    assert_eq!(h.run(&first).await.status, RunStatus::Done);
    assert_eq!(
        h.reservations().await,
        [
            (
                first.clone(),
                0,
                0,
                "bound".to_owned(),
                Some("id-a".to_owned())
            ),
            (
                first.clone(),
                0,
                1,
                "bound".to_owned(),
                Some("id-a2".to_owned())
            ),
        ]
    );
    assert_eq!(h.workers_charged("spawner").await, 2);
}

// Finding 4: a retry refused because its original worker is live binds and charges that
// worker; once it exits, the day is still spent.
#[tokio::test]
async fn a_retry_refused_by_its_own_live_worker_charges_that_worker() {
    let mut h = Harness::new();
    h.host.save(
        "spawner",
        &SPAWNER_ONE_LIVE.replace("live_workers=1", "live_workers=1, workers_per_day=1"),
        FlowMode::On,
    );
    let (entered, _cut_off) = h.exec().hold("worker.spawn");
    let first = h.begin("spawner", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.host
        .live_workers
        .lock()
        .unwrap()
        .push(live(&first, "id-a"));
    h.crash().await;

    h.host.answer("d1", "retry");
    h.recheck().await;
    let row = h.run(&first).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("live_workers=1"),
        "{:?}",
        row.error
    );
    assert_eq!(
        h.reservations().await,
        [(
            first.clone(),
            0,
            0,
            "bound".to_owned(),
            Some("id-a".to_owned())
        )]
    );
    assert_eq!(h.workers_charged("spawner").await, 1);

    h.host.live_workers.lock().unwrap().clear();
    let second = h.begin("spawner", json!({"wt": "w2"})).await;
    let row = h.until_ended(&second).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(
        row.error.as_deref().unwrap().contains("workers_per_day=1"),
        "{:?}",
        row.error
    );
    assert_eq!(spawns(&h), 1);
}

const SPAWNER_CAPPED: &str = r#"
def main(wt: Worktree):
    w = worker.spawn(template="t", worktree=wt, task="go")
    return w.agent.name

flow(name="Spawner", on=start(), inputs={"wt": param.worktree()}, limits=limits(live_workers=3, workers_per_day=7, live_runs=40), main=main)
"#;

// Property: many runs racing their spawns (workers coming up partway through the call,
// workers exiting at random, every host read yielding) never exceed the flow's caps.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_spawns_never_exceed_the_flow_s_worker_caps() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::harness::SpawnWorld;

    for round in 0..30 {
        let h = Harness::new();
        h.host.save("spawner", SPAWNER_CAPPED, FlowMode::On);
        h.host.jitter.store(true, Ordering::Release);
        let world = Arc::new(SpawnWorld {
            live: Arc::clone(&h.host.live_workers),
            ..SpawnWorld::default()
        });
        *h.exec().world.lock().unwrap() = Some(Arc::clone(&world));

        // Workers exit at random while the runs race.
        let stop = Arc::new(AtomicBool::new(false));
        let reaper = tokio::spawn({
            let (world, stop) = (Arc::clone(&world), Arc::clone(&stop));
            async move {
                while !stop.load(Ordering::Acquire) {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    world.maybe_exit();
                }
            }
        });
        let runs: Vec<String> = futures::future::join_all(
            (0..16).map(|n| h.begin("spawner", json!({"wt": format!("w{n}")}))),
        )
        .await;
        for run in &runs {
            h.until_ended(run).await;
        }
        stop.store(true, Ordering::Release);
        reaper.await.unwrap();
        h.settle().await;

        let started = world.started.load(Ordering::Acquire);
        let most = world.most_live.load(Ordering::Acquire);
        assert!(most <= 3, "round {round}: {most} workers live at once");
        assert!(started <= 7, "round {round}: {started} workers in a day");
        assert_eq!(
            h.workers_charged("spawner").await,
            u64::try_from(started).unwrap(),
            "round {round}: each worker charged once"
        );
        let reservations = h.reservations().await;
        assert!(
            reservations.iter().all(|row| row.3 != "open"),
            "round {round}: {reservations:?}"
        );
        assert!(
            started >= 3,
            "round {round}: the caps were reached ({started})"
        );
    }
}

#[tokio::test]
async fn a_wait_met_before_a_late_step_is_its_outcome_not_a_timeout() {
    let mut h = Harness::new();
    let run = parked_waiter(&h).await;
    // The task finished in time; the daemon was down until past the deadline.
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.host.advance(3_600_001);
    h.restart().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
}

#[tokio::test]
async fn a_stopping_engine_starts_no_further_call_and_the_run_goes_on_after_the_restart() {
    let mut h = Harness::new();
    h.host.save(
        "two",
        r#"
def main():
    notify.host("one")
    notify.host("two")

flow(name="Two", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let (entered, release) = h.exec().hold("notify.host");
    let engine = std::sync::Arc::clone(&h.engine);
    let run = h.begin("two", json!({})).await;
    entered.notified().await;
    let stopping = tokio::spawn(async move { engine.shutdown().await });
    while !h.engine.stopping() {
        tokio::task::yield_now().await;
    }
    release.notify_one();
    stopping.await.unwrap();
    assert_eq!(
        h.exec().calls(),
        ["notify.host"],
        "the second call never started"
    );
    let journal = h.journal(&run).await;
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].state, JournalState::Finished);

    h.crash().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(h.exec().calls(), ["notify.host", "notify.host"]);
}

/// An open question of `run`, as the Inbox keeps it.
async fn open_question(h: &Harness, run: &str) {
    let run = run.to_owned();
    h.engine
        .db(move |db| {
            db.execute(
                "INSERT INTO decisions (id, project, asker, run, idx, thread, title, body, state,
                     created_ms)
                 VALUES ('q1', 'p1', '{}', ?1, 0, 't', '', '', 'open', 0)",
                [run],
            )?;
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_failed_runs_question_is_withdrawn_later_when_it_could_not_be_at_once() {
    let mut h = Harness::new();
    let run = parked_waiter(&h).await;
    open_question(&h, &run).await;
    // Neither the finish nor the cleanup right after it reaches the Inbox.
    h.host
        .withdraw_failures
        .store(2, std::sync::atomic::Ordering::Release);
    h.host.advance(3_600_001);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Failed);
    assert!(h.host.withdrawn_runs.lock().unwrap().is_empty());

    h.restart().await;
    assert_eq!(*h.host.withdrawn_runs.lock().unwrap(), [run]);
    let pending = h
        .engine
        .db(|db| crate::flows::store::pending_cleanups(db))
        .await
        .unwrap();
    assert!(pending.is_empty(), "{pending:?}");
}

#[tokio::test]
async fn shutdown_during_the_final_guard_restores_the_unexecuted_call() {
    let mut h = Harness::new();
    h.host.save("spawner", SPAWNER_ONE_LIVE, FlowMode::On);
    h.exec().value("worker.spawn", spawned_worker());
    // Admission and the step read the grant first. By the third read the
    // engine has journaled the spawn and reserved its worker slot.
    let (reading, release) = h.host.hold_grant_read(3);
    let run = h.begin("spawner", json!({"wt": "w1"})).await;
    reading.notified().await;
    let engine = std::sync::Arc::clone(&h.engine);
    let stopping = tokio::spawn(async move { engine.shutdown().await });
    while !h.engine.stopping() {
        tokio::task::yield_now().await;
    }
    release.notify_one();
    stopping.await.unwrap();
    assert_eq!(spawns(&h), 0);
    assert!(h.journal(&run).await.is_empty());
    assert!(h.reservations().await.is_empty());
    h.crash().await;
    assert_eq!(spawns(&h), 1);
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
}

#[tokio::test]
async fn an_unavailable_wait_read_at_the_deadline_preserves_the_wait() {
    let h = Harness::new();
    let run = parked_waiter(&h).await;
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.host.advance(3_600_001);
    h.exec()
        .check_unavailable
        .store(true, std::sync::atomic::Ordering::Release);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
}
