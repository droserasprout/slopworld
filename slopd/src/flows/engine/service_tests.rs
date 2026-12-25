use std::time::Duration;

use serde_json::{Value as Json, json};

use super::super::harness::{Harness, WAITER, agent, task};
use super::super::host::EngineHost;
use super::*;
use crate::flows::store::{FlowMode, Outcome, RunStatus, WaitSpec};

fn passive_kinds(wakes: &VecDeque<Wake>) -> Vec<&'static str> {
    wakes
        .iter()
        .map(|wake| match wake {
            Wake::Tick => "tick",
            Wake::Event(_) => "event",
            Wake::Act(..) => "act",
        })
        .collect()
}

fn event() -> Wake {
    Wake::Event(Arc::new(WorkspaceEvent {
        outbox: crate::flows::events::Outbox::Workspace,
        seq: 1,
        project: "p".to_owned(),
        actor: crate::flows::events::Actor::Host,
        cause: None,
        at_ms: 0,
        kind: crate::flows::events::EventKind::TaskFinished {
            task: "t1".to_owned(),
            status: "done".to_owned(),
        },
    }))
}

#[test]
fn queued_wakes_collapse_to_one_recheck_but_actions_always_queue() {
    let mut wakes = VecDeque::new();
    queue(&mut wakes, Wake::Tick);
    queue(&mut wakes, Wake::Tick);
    assert_eq!(
        passive_kinds(&wakes),
        ["tick"],
        "back-to-back ticks are one"
    );

    let mut wakes = VecDeque::new();
    let (reply, _answer) = oneshot::channel();
    queue(&mut wakes, Wake::Act(Act::Skip, reply));
    for _ in 0..MAX_QUEUED_WAKES {
        queue(&mut wakes, event());
    }
    assert_eq!(wakes.len(), MAX_QUEUED_WAKES + 1);
    queue(&mut wakes, event());
    assert_eq!(
        passive_kinds(&wakes),
        ["act", "tick"],
        "a full queue becomes one re-check after the actions"
    );
}

#[tokio::test]
async fn the_loop_resumes_runs_reads_events_and_stops_at_shutdown() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    h.exec().wait(
        "task.wait",
        WaitSpec::Task {
            task: "t1".to_owned(),
            gated: false,
        },
        None,
    );
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);

    let looping = tokio::spawn(Arc::clone(&h.engine).run());
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.host.workspace.push(
        crate::flows::events::EventKind::TaskFinished {
            task: "t1".to_owned(),
            status: "done".to_owned(),
        },
        None,
    );
    h.host.appended().notify_waiters();
    for _ in 0..6_000 {
        if h.run(&run).await.status == RunStatus::Done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.run(&run).await.status, RunStatus::Done);

    h.engine.shutdown().await;
    h.host.appended().notify_waiters();
    tokio::time::timeout(Duration::from_secs(20), looping)
        .await
        .expect("the loop ends after shutdown")
        .unwrap();
}

#[tokio::test]
async fn isolated_evaluation_steps_a_run_like_the_daemon_does() {
    let h = Harness::isolated();
    h.host.save("waiter", WAITER, FlowMode::On);
    h.exec().wait(
        "task.wait",
        WaitSpec::Task {
            task: "t1".to_owned(),
            gated: false,
        },
        None,
    );
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    h.recheck().await;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!("done")));
    let view = h.engine.run_detail(&run).await.unwrap().unwrap();
    let log: Vec<&str> = view.log.iter().map(|line| line.line.as_str()).collect();
    assert_eq!(log, ["waiting on t1", "finished done"]);
}

#[tokio::test]
async fn revisions_change_with_every_runs_change() {
    let h = Harness::new();
    let first = h.engine.revision();
    h.engine.changed(vec!["r1".to_owned()]);
    let second = h.engine.revision();
    assert_ne!(first, second);
    assert_eq!(*h.host.changed.lock().unwrap(), ["r1"]);
}

// ── Deliver, end to end against the fake executor ──

/// Steps the run until it parks, then answers its wait with `outcome` and re-checks.
async fn answer_wait(h: &Harness, run: &str, status: RunStatus, outcome: Json) {
    let row = h.run(run).await;
    assert_eq!(row.status, status, "{:?}", row.error);
    h.exec().ready(run, Outcome::Value(outcome));
    h.recheck().await;
}

fn decision_wait(decision: &str) -> WaitSpec {
    WaitSpec::Decision {
        decision: decision.to_owned(),
    }
}

fn task_wait(id: &str) -> WaitSpec {
    WaitSpec::Task {
        task: id.to_owned(),
        gated: true,
    }
}

fn answer(choice: &str) -> Json {
    json!({"$type": "Answer", "decision": "d1", "choice": choice, "comment": ""})
}

fn review_round(h: &Harness, moved: bool) {
    let exec = h.exec();
    exec.value(
        "worktree.rebase",
        json!({"ok": true, "moved": moved, "error": ""}),
    );
    if moved {
        exec.value("checks.run", json!({"passed": true, "summary": ""}));
    }
    exec.value("prompt", json!("Review SW-1"));
    exec.value(
        "worker.spawn",
        json!({"agent": agent("reviewer"), "task": task("t-review", "working")}),
    );
    exec.wait("worker.result", task_wait("t-review"), None);
}

#[tokio::test]
async fn deliver_fixes_a_conflict_then_lands_after_approval() {
    let h = Harness::new();
    h.host
        .save("deliver", &super::super::fixtures::DELIVER, FlowMode::On);
    let exec = h.exec();

    // Round 1: the rebase conflicts, the agent is sent a fix and the run waits on it.
    exec.value(
        "worktree.rebase",
        json!({"ok": false, "moved": false, "error": "conflict in web/src/a.ts"}),
    );
    exec.wait("task.send", task_wait("t-fix"), None);
    let run = h.start("deliver", json!({"worktree": "w1"})).await.unwrap();
    assert_eq!(run.key.as_deref(), Some("w1"), "keyed by the worktree");
    assert!(
        h.start("deliver", json!({"worktree": "w1"})).await.is_err(),
        "one live Deliver per worktree"
    );
    let run = run.id;
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Waiting, "{:?}", row.error);
    let fix = h
        .exec()
        .executed
        .lock()
        .unwrap()
        .iter()
        .map(|(_, _, call)| call.clone())
        .find(|call| call.name == "task.send")
        .unwrap();
    assert_eq!(fix.args["to"]["name"], "slop-1", "the attached agent");
    assert!(
        fix.args["text"]
            .as_str()
            .unwrap()
            .contains("conflict in web/src/a.ts")
    );

    // Round 2: the fix landed; a clean rebase, the AI review approves, the host lands.
    review_round(&h, true);
    answer_wait(&h, &run, RunStatus::Waiting, task("t-fix", "done")).await;
    exec.value("card.update", json!([]));
    exec.wait("ask.host", decision_wait("d1"), None);
    answer_wait(
        &h,
        &run,
        RunStatus::Waiting,
        json!({"verdict": "approve", "notes": "looks fine"}),
    )
    .await;
    exec.value(
        "host.run",
        json!({"$type": "CommandResult", "ok": true, "stdout": "", "stderr": "", "code": 0}),
    );
    exec.value("worktree.land", json!({"ok": true, "head": "def"}));
    answer_wait(&h, &run, RunStatus::NeedsYou, answer("land")).await;

    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result.as_ref().unwrap()["head"], "def");
    let journal: Vec<String> = h
        .journal(&run)
        .await
        .into_iter()
        .map(|entry| entry.call.name)
        .collect();
    assert_eq!(
        journal,
        [
            "worktree.rebase",
            "task.send",
            "worktree.rebase",
            "checks.run",
            "prompt",
            "worker.spawn",
            "worker.result",
            "card.update",
            "ask.host",
            "host.run",
            "worktree.land",
        ]
    );
    assert_eq!(h.host.recorded_kinds(), ["run.started", "run.finished"]);
    // Every call executed once: no step repeated an effect.
    let executed: Vec<String> = h
        .exec()
        .calls()
        .into_iter()
        .filter(|name| !matches!(name.as_str(), "worktree.get" | "agent.attached"))
        .collect();
    assert_eq!(executed, journal);
}
