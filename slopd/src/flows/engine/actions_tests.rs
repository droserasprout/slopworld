use serde_json::json;

use super::super::harness::{Harness, WAITER, agent};
use super::*;
use crate::flows::store::{FlowMode, Outcome};

fn waiting(h: &Harness) {
    h.exec().wait(
        "task.wait",
        WaitSpec::Task {
            task: "t1".to_owned(),
            gated: false,
        },
        None,
    );
}

#[tokio::test]
async fn cancelling_a_waiting_run_ends_it_and_has_the_executor_withdraw_and_cancel() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;

    let by = Actor::Agent {
        id: "a1".to_owned(),
        name: "slop-1".to_owned(),
    };
    // An effect that waited asks again before it acts.
    h.engine.still_granted(&run).await.unwrap();
    let row = h.engine.act(&run, RunAction::Cancel, &by).await.unwrap();
    assert_eq!(row.status, RunStatus::Cancelled);
    assert_eq!(row.error.as_deref(), Some("cancelled by slop-1"));
    let ended = h.engine.still_granted(&run).await.unwrap_err();
    assert!(ended.to_string().contains("has ended"), "{ended}");
    // Its lane cleans up, once.
    h.settle().await;
    assert!(h.pending_cleanups().await.is_empty());
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        std::slice::from_ref(&run)
    );
    assert_eq!(h.host.recorded_kinds(), ["run.started", "run.finished"]);
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert!(view.wait.is_none(), "the wait went with the run");

    // A wait answered later changes nothing.
    h.exec().ready(&run, Outcome::Value(json!(null)));
    h.recheck().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Cancelled);

    let again = h
        .engine
        .act(&run, RunAction::Cancel, &by)
        .await
        .unwrap_err();
    assert!(matches!(again, ActError::Conflict(_)));
    let missing = h
        .engine
        .act("nope", RunAction::Cancel, &by)
        .await
        .unwrap_err();
    assert!(matches!(missing, ActError::NotFound));
}

#[tokio::test]
async fn a_run_cancelled_while_its_grant_is_read_is_no_longer_granted() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    h.settle().await;
    let reads = h
        .host
        .grant_reads
        .load(std::sync::atomic::Ordering::Acquire);
    let (reading, release) = h.host.hold_grant_read(reads + 1);
    let cancel = async {
        reading.notified().await;
        h.engine
            .act(&run, RunAction::Cancel, &Actor::Host)
            .await
            .unwrap();
        release.notify_one();
    };
    let (granted, ()) = tokio::join!(h.engine.still_granted(&run), cancel);
    let ended = granted.unwrap_err().to_string();
    assert!(ended.contains("has ended"), "{ended}");
}

#[tokio::test]
async fn retry_and_skip_apply_only_to_an_uncertain_call() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    for action in [RunAction::Retry, RunAction::Skip] {
        let refused = h.engine.act(&run, action, &Actor::Host).await.unwrap_err();
        assert!(
            refused.to_string().contains("no uncertain call"),
            "{refused}"
        );
    }
}

#[tokio::test]
async fn the_route_retries_an_uncertain_call_and_withdraws_its_decision() {
    let mut h = Harness::new();
    h.host.save(
        "deployer",
        r#"
def main():
    return host.run("vm-live", ["main"]).ok

flow(name="Deployer", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let (entered, _release) = h.exec().hold("host.run");
    let run = h.begin("deployer", json!({})).await;
    entered.notified().await;
    h.crash().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);

    h.exec()
        .value("host.run", json!({"$type": "CommandResult", "ok": true}));
    // Held, so the answer is seen before the re-executed call returns.
    let (_, retried) = h.exec().hold("host.run");
    let row = h
        .engine
        .act(&run, RunAction::Retry, &Actor::Host)
        .await
        .unwrap();
    assert_eq!(
        row.status,
        RunStatus::Running,
        "answered before the call re-executes"
    );
    retried.notify_one();
    h.settle().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
    assert_eq!(*h.host.withdrawn.lock().unwrap(), ["d1"]);
}

#[tokio::test]
async fn reassign_sets_the_agent_the_next_calls_see() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    let row = h.run(&run).await;
    let resolved = h.engine.resolve_agent(&row, "slop-2").await.unwrap();
    assert_eq!(resolved, agent("slop-2"));
    let row = h
        .engine
        .act(&run, RunAction::Reassign(resolved.clone()), &Actor::Host)
        .await
        .unwrap();
    assert_eq!(row.agent_override, Some(resolved.clone()));

    h.exec().ready(
        &run,
        Outcome::Value(super::super::harness::task("t1", "done")),
    );
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done);
    assert_eq!(
        row.agent_override,
        Some(resolved),
        "kept for the run's life"
    );
}

// ── Pending cleanup ──

#[tokio::test]
async fn a_failed_cleanup_stays_pending_and_the_recheck_retries_it_until_done() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    h.exec()
        .cancel_failures
        .store(2, std::sync::atomic::Ordering::Release);

    let row = h
        .engine
        .act(&run, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    assert_eq!(row.status, RunStatus::Cancelled);
    h.settle().await;
    assert_eq!(h.pending_cleanups().await, std::slice::from_ref(&run));

    h.recheck().await;
    assert_eq!(
        h.pending_cleanups().await,
        std::slice::from_ref(&run),
        "failed again"
    );
    h.recheck().await;
    assert!(h.pending_cleanups().await.is_empty());
    assert_eq!(h.exec().cancelled.lock().unwrap().len(), 3);

    // Done: later re-checks leave the run alone.
    h.recheck().await;
    assert_eq!(h.exec().cancelled.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn a_crash_between_the_cancel_and_its_cleanup_is_cleaned_up_at_restart() {
    let mut h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    // The cancel committed; the daemon died before the executor's cleanup.
    let id = run.clone();
    h.engine
        .db(move |db| {
            runs::finish_run(
                db,
                &id,
                &Finish::Cancelled("cancelled by host".to_owned()),
                runs::Settle::Outside,
                1,
            )
        })
        .await
        .unwrap();
    assert_eq!(h.pending_cleanups().await, std::slice::from_ref(&run));
    assert!(h.exec().cancelled.lock().unwrap().is_empty());

    h.restart().await;
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        std::slice::from_ref(&run)
    );
    assert!(h.pending_cleanups().await.is_empty());
}

#[tokio::test]
async fn a_cancel_during_a_call_keeps_its_cleanup_pending_until_the_call_returns() {
    let mut h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    let (entered, _release) = h.exec().hold("task.get");
    let run = h.begin("waiter", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.engine
        .act(&run, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    // The call may still open something: the mark outlives the immediate cleanup.
    assert_eq!(h.pending_cleanups().await, std::slice::from_ref(&run));
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        std::slice::from_ref(&run)
    );

    // The daemon dies before the call returns: recovery cleans up again.
    h.crash().await;
    assert_eq!(
        *h.exec().cancelled.lock().unwrap(),
        [run.clone(), run.clone()]
    );
    assert!(h.pending_cleanups().await.is_empty());
}

// ── Answers racing actions ──

#[tokio::test]
async fn an_inbox_answer_stored_first_refuses_the_route_s_retry_and_is_applied() {
    let mut h = Harness::new();
    h.host.save(
        "deployer",
        r#"
def main():
    return host.run("vm-live", ["main"]).ok

flow(name="Deployer", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let (entered, _release) = h.exec().hold("host.run");
    let run = h.begin("deployer", json!({})).await;
    entered.notified().await;
    h.crash().await;
    assert_eq!(h.run(&run).await.status, RunStatus::Uncertain);

    h.host.answer("d1", "skip");
    let refused = h
        .engine
        .act(&run, RunAction::Retry, &Actor::Host)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("already answered: skip"),
        "{refused}"
    );
    h.settle().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert!(row.error.unwrap().contains("skipped by the user"));
    assert_eq!(
        h.exec()
            .calls()
            .iter()
            .filter(|name| *name == "host.run")
            .count(),
        1,
        "never retried"
    );
}

#[tokio::test]
async fn a_failed_withdrawal_refuses_the_route_and_keeps_the_wait() {
    let mut h = Harness::new();
    h.host.save(
        "deployer",
        r#"
def main():
    return host.run("vm-live", ["main"]).ok

flow(name="Deployer", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let (entered, _release) = h.exec().hold("host.run");
    let run = h.begin("deployer", json!({})).await;
    entered.notified().await;
    h.crash().await;

    h.host
        .withdraw_failures
        .store(1, std::sync::atomic::Ordering::Release);
    for action in [RunAction::Retry, RunAction::Skip] {
        h.host
            .withdraw_failures
            .store(1, std::sync::atomic::Ordering::Release);
        let refused = h.engine.act(&run, action, &Actor::Host).await.unwrap_err();
        assert!(matches!(refused, ActError::Unavailable(_)), "{refused}");
    }
    let view = h.engine.run_view(&run).await.unwrap().unwrap();
    assert_eq!(view.row.status, RunStatus::Uncertain);
    assert_eq!(view.decision(), Some("d1"), "the wait stays");
    assert_eq!(h.journal(&run).await[0].state, JournalState::Started);
    assert_eq!(h.exec().calls(), ["host.run"], "nothing repeated");
}

// ── Removing ended runs ──

#[tokio::test]
async fn removing_runs_moves_the_revision_and_pushes_only_those_that_went() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let ended = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    // Each queued wait parks one run.
    waiting(&h);
    let live = h.start("waiter", json!({"wt": "w2"})).await.unwrap().id;
    h.engine
        .act(&ended, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    h.settle().await;
    h.host.changed.lock().unwrap().clear();
    let before = h.engine.revision();

    let removal = h
        .engine
        .remove_runs(vec![live.clone(), ended.clone()])
        .await
        .unwrap();
    assert_eq!(removal.removed, std::slice::from_ref(&ended));
    assert_eq!(removal.kept, [(live.clone(), runs::Kept::Live)]);
    let after = h.engine.revision();
    assert_ne!(after, before);
    assert_eq!(
        *h.host.changed.lock().unwrap(),
        std::slice::from_ref(&ended)
    );
    assert!(h.engine.run_view(&ended).await.unwrap().is_none());

    // Nothing left to remove: no revision, no push.
    let again = h.engine.remove_runs(vec![live, ended]).await.unwrap();
    assert!(again.removed.is_empty());
    assert_eq!(h.engine.revision(), after);
    assert_eq!(h.host.changed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_cancelled_run_is_kept_until_its_call_returned_and_its_cleanup_ran() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    let (entered, release) = h.exec().hold("task.get");
    let run = h.begin("waiter", json!({"wt": "w1"})).await;
    entered.notified().await;
    h.engine
        .act(&run, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    let removal = h.engine.remove_runs(vec![run.clone()]).await.unwrap();
    assert_eq!(removal.kept, [(run.clone(), runs::Kept::CleaningUp)]);

    release.notify_one();
    h.settle().await;
    let removal = h.engine.remove_runs(vec![run.clone()]).await.unwrap();
    assert_eq!(removal.removed, [run]);
}

#[tokio::test]
async fn removing_a_parent_pushes_the_child_that_lost_it() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let parent = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    waiting(&h);
    let child = h.start("waiter", json!({"wt": "w2"})).await.unwrap().id;
    let link = (child.clone(), parent.clone());
    h.engine
        .db(move |db| {
            db.execute("UPDATE runs SET parent = ?2 WHERE id = ?1", link)?;
            Ok(())
        })
        .await
        .unwrap();
    h.engine
        .act(&parent, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    h.settle().await;
    h.host.changed.lock().unwrap().clear();

    let removal = h.engine.remove_runs(vec![parent.clone()]).await.unwrap();
    assert_eq!(removal.removed, std::slice::from_ref(&parent));
    assert_eq!(*h.host.changed.lock().unwrap(), [parent, child.clone()]);
    assert_eq!(h.run(&child).await.parent, None);
}

#[tokio::test]
async fn a_caller_dropped_during_an_action_still_leaves_it_announced() {
    use futures::FutureExt;
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    let actions = [
        ("w1", RunAction::Reassign(agent("slop-2"))),
        ("w2", RunAction::Cancel),
    ];
    for (worktree, action) in actions {
        waiting(&h);
        let run = h.start("waiter", json!({"wt": worktree})).await.unwrap().id;
        h.settle().await;
        h.host.changed.lock().unwrap().clear();
        let before = h.engine.revision();
        let cancels = action == RunAction::Cancel;

        assert!(
            h.engine
                .act(&run, action, &Actor::Host)
                .now_or_never()
                .is_none()
        );
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while !h.host.changed.lock().unwrap().contains(&run) {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("the action is pushed");
        assert_ne!(h.engine.revision(), before);
        let finished = h.host.recorded_kinds().contains(&"run.finished".into());
        assert_eq!(finished, cancels);
        let row = h.run(&run).await;
        assert_eq!(row.status == RunStatus::Cancelled, cancels);
        assert_eq!(row.agent_override.is_some(), !cancels);
        h.settle().await;
    }
}
