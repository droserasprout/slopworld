use std::collections::BTreeMap;

use serde_json::json;

use super::super::harness::{Harness, WAITER, task};
use super::super::host::EngineHost;
use super::*;
use crate::flows::events::{CardRef, ColumnRef};
use crate::flows::store::{FlowMode, Outcome, RunStatus};

const ON_REVIEW: &str = r#"
def main(event):
    return event.seq

flow(name="OnReview", on=card.moved(to="review"), main=main)
"#;

fn moved(to: &str) -> EventKind {
    let column = |name: &str| ColumnRef {
        id: name.to_owned(),
        name: name.to_owned(),
        role: Some(name.to_owned()),
        shadowed: None,
    };
    EventKind::CardMoved {
        card: CardRef {
            id: "c1".to_owned(),
            key: "SW-1".to_owned(),
            board: super::super::harness::PROJECT.to_owned(),
        },
        from: column("ready"),
        to: column(to),
    }
}

async fn runs_of(h: &Harness, flow: &str) -> Vec<super::super::runs::RunRow> {
    h.engine
        .runs(super::super::runs::RunFilter {
            flow: Some(flow.to_owned()),
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_iter()
        .map(|view| view.row)
        .collect()
}

#[tokio::test]
async fn the_first_read_starts_at_the_end_of_each_outbox() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert!(
        runs_of(&h, "on_review").await.is_empty(),
        "history is not replayed"
    );

    h.host.board.push(moved("review"), None);
    h.read_events().await;
    let started = runs_of(&h, "on_review").await;
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].status, RunStatus::Done);
    assert_eq!(
        started[0].result,
        Some(json!(2)),
        "main read the trigger event"
    );
    assert!(matches!(
        started[0].trigger,
        RunTrigger::Event {
            seq: 2,
            outbox: Outbox::Board,
            ..
        }
    ));
}

#[tokio::test]
async fn matching_events_start_runs_once_across_restarts() {
    let mut h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    h.host.board.push(moved("review"), None);
    h.host.board.push(moved("done"), None);
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert_eq!(
        runs_of(&h, "on_review").await.len(),
        2,
        "only moves to review"
    );

    h.read_events().await;
    h.restart().await;
    h.read_events().await;
    assert_eq!(
        runs_of(&h, "on_review").await.len(),
        2,
        "nothing read twice"
    );

    // A crash after the starts but before the position was saved reads the page again: the
    // duplicates are refused.
    h.engine
        .db(|db| super::super::runs::save_position(db, Outbox::Board, 0))
        .await
        .unwrap();
    h.read_events().await;
    assert_eq!(runs_of(&h, "on_review").await.len(), 2, "no doubled starts");
}

#[tokio::test]
async fn only_active_flows_of_the_events_project_start() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::Off);
    h.read_events().await;
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert!(
        runs_of(&h, "on_review").await.is_empty(),
        "Off starts nothing"
    );

    h.host.set_mode("on_review", FlowMode::DryRun);
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    let runs = runs_of(&h, "on_review").await;
    assert_eq!(runs.len(), 1);
    assert_eq!(
        runs[0].mode,
        FlowMode::DryRun,
        "a dry-run flow starts dry runs"
    );
}

#[tokio::test]
async fn a_relevant_event_wakes_a_waiting_run_with_the_event() {
    let h = Harness::new();
    h.read_events().await;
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
    h.host.workspace.push(
        EventKind::TaskFinished {
            task: "t9".to_owned(),
            status: "done".to_owned(),
        },
        None,
    );
    h.read_events().await;
    assert!(
        h.exec().checked.lock().unwrap().is_empty(),
        "another task's event"
    );

    h.exec().ready(&run, Outcome::Value(task("t1", "done")));
    let event = h.host.workspace.push(
        EventKind::TaskFinished {
            task: "t1".to_owned(),
            status: "done".to_owned(),
        },
        None,
    );
    h.read_events().await;
    assert_eq!(
        *h.exec().checked.lock().unwrap(),
        [(run.clone(), Some(event.seq))]
    );
    assert_eq!(h.run(&run).await.status, RunStatus::Done);
}

#[tokio::test]
async fn an_interval_schedule_fires_once_per_interval_and_catches_up_once_after_a_restart() {
    let mut h = Harness::new();
    h.host.save(
        "hourly",
        r#"
def main():
    return "tick"

flow(name="Hourly", on=schedule(every="1h"), main=main)
"#,
        FlowMode::On,
    );
    let now = h.host.now_ms();
    h.engine.fire_schedules(now).await.unwrap();
    h.settle().await;
    assert!(
        runs_of(&h, "hourly").await.is_empty(),
        "a new schedule counts from now"
    );

    h.host.advance(30 * 60_000);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    assert!(runs_of(&h, "hourly").await.is_empty());

    h.host.advance(30 * 60_000);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    let runs = runs_of(&h, "hourly").await;
    assert_eq!(runs.len(), 1);
    assert!(matches!(runs[0].trigger, RunTrigger::Schedule { .. }));

    // Down for five hours: one catch-up firing, not five.
    h.restart().await;
    h.host.advance(5 * 3_600_000);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert_eq!(runs_of(&h, "hourly").await.len(), 2);

    // Off for a while, then on again: it counts from when it came back.
    h.host.set_mode("hourly", FlowMode::Off);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.host.advance(3 * 3_600_000);
    h.host.set_mode("hourly", FlowMode::On);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert_eq!(runs_of(&h, "hourly").await.len(), 2);
}

#[test]
fn calendar_and_interval_schedules_compute_their_next_firing() {
    let anchor = 1_800_000_000_000;
    let hourly = next_firing(None, Some("1h"), None, anchor).unwrap();
    assert_eq!(hourly, anchor + 3_600_000);
    let daily = next_firing(Some("09:00"), None, Some("UTC"), anchor).unwrap();
    assert!(daily > anchor && daily - anchor <= 86_400_000);
    assert_eq!(daily % 86_400_000, 9 * 3_600_000, "09:00 UTC");
    let berlin = next_firing(Some("09:00"), None, Some("Europe/Berlin"), anchor).unwrap();
    assert_eq!(
        berlin % 86_400_000,
        8 * 3_600_000,
        "09:00 in Berlin is 08:00 UTC in January"
    );
    let both = next_firing(Some("09:00"), Some("1h"), Some("UTC"), anchor).unwrap();
    assert_eq!(both, hourly.min(daily));
    assert_eq!(
        next_firing(Some("nonsense"), None, Some("UTC"), anchor),
        None
    );
    assert_eq!(next_firing(None, None, None, anchor), None);
}

#[test]
fn waits_are_woken_only_by_events_that_may_satisfy_them() {
    let event = |kind| WorkspaceEvent {
        outbox: Outbox::Workspace,
        seq: 1,
        project: "p".to_owned(),
        actor: crate::flows::events::Actor::Host,
        cause: None,
        at_ms: 0,
        kind,
    };
    let finished = event(EventKind::TaskFinished {
        task: "t1".to_owned(),
        status: "done".to_owned(),
    });
    let task = |id: &str| WaitSpec::Task {
        task: id.to_owned(),
        gated: true,
    };
    assert!(relevant(&task("t1"), &finished));
    assert!(!relevant(&task("t2"), &finished));
    let group = WaitSpec::Group {
        all: true,
        tasks: vec!["t1".to_owned()],
        runs: vec!["r1".to_owned()],
    };
    assert!(relevant(&group, &finished));
    let run_done = event(EventKind::RunFinished {
        run: "r1".to_owned(),
        flow: "f".to_owned(),
        status: "done".to_owned(),
    });
    assert!(relevant(&group, &run_done));
    assert!(relevant(
        &WaitSpec::Run {
            run: "r1".to_owned()
        },
        &run_done
    ));
    let answered = event(EventKind::DecisionAnswered {
        decision: "d1".to_owned(),
        choice: "x".to_owned(),
        by: "host".to_owned(),
    });
    assert!(relevant(
        &WaitSpec::Decision {
            decision: "d1".to_owned()
        },
        &answered
    ));
    assert!(!relevant(&WaitSpec::Sleep, &answered));
    let card_moved = event(moved("review"));
    let column = WaitSpec::CardColumn {
        cards: vec!["SW-1".to_owned()],
        column: "review".to_owned(),
        keys: Vec::new(),
    };
    assert!(relevant(&column, &card_moved));
    let wanted = WaitSpec::Event {
        trigger: TriggerSpec::Event {
            kind: "card.moved".to_owned(),
            filter: BTreeMap::from([("to".to_owned(), json!("done"))]),
        },
        after_board: 0,
        after_workspace: 0,
    };
    assert!(!relevant(&wanted, &card_moved));
    assert!(!relevant(
        &WaitSpec::Check {
            runs: vec!["c1".to_owned()]
        },
        &finished
    ));
}

#[tokio::test]
async fn a_start_that_fails_to_read_keeps_its_event_for_the_next_read() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    h.host.board.push(moved("done"), None);
    h.host.board.push(moved("review"), None);
    h.host.board.push(moved("review"), None);
    h.host
        .grant_failures
        .store(1, std::sync::atomic::Ordering::Release);
    h.read_events().await;
    assert!(runs_of(&h, "on_review").await.is_empty(), "nothing started");
    h.read_events().await;
    assert!(
        runs_of(&h, "on_review").await.is_empty(),
        "not before its retry time"
    );
    let saved = h
        .engine
        .db(|db| super::super::runs::saved_position(db, Outbox::Board))
        .await
        .unwrap();
    assert_eq!(saved, Some(1), "stopped before the event that failed");

    h.host.advance(EVENT_RETRY_MS);
    h.read_events().await;
    let runs = runs_of(&h, "on_review").await;
    let mut seqs: Vec<i64> = runs
        .iter()
        .map(|run| match run.trigger {
            RunTrigger::Event { seq, .. } => seq,
            _ => 0,
        })
        .collect();
    seqs.sort_unstable();
    assert_eq!(seqs, [2, 3], "each event started once");
}

const ON_TASK: &str = r#"
def main(event):
    return event.seq

flow(name="OnTask", on=task.finished(), main=main)
"#;

fn finished() -> EventKind {
    EventKind::TaskFinished {
        task: "t1".to_owned(),
        status: "done".to_owned(),
    }
}

#[tokio::test]
async fn an_outbox_stuck_on_a_broken_flow_does_not_hold_back_the_other() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.host.save("on_task", ON_TASK, FlowMode::On);
    h.read_events().await;
    h.host
        .grant_broken
        .lock()
        .unwrap()
        .push("on_review".to_owned());
    h.host.board.push(moved("review"), None);
    h.host.workspace.push(finished(), None);
    h.read_events().await;
    assert!(runs_of(&h, "on_review").await.is_empty());
    assert_eq!(
        runs_of(&h, "on_task").await.len(),
        1,
        "read in the same pass"
    );
}

#[tokio::test]
async fn a_flow_whose_start_keeps_failing_is_given_up_after_attempts_over_a_minute() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    h.host
        .grant_broken
        .lock()
        .unwrap()
        .push("on_review".to_owned());
    h.host.board.push(moved("review"), None);
    let position = || async {
        h.engine
            .db(|db| super::super::runs::saved_position(db, Outbox::Board))
            .await
            .unwrap()
    };
    // Reads in quick succession (appends, ticks) spend no attempts.
    for _ in 0..20 {
        h.read_events().await;
    }
    assert_eq!(
        position().await,
        Some(0),
        "a burst of reads does not give it up"
    );
    // Attempts 2..5, 15 s apart: the fifth is at 60 s, a minute after the first.
    for attempt in 2..=EVENT_ATTEMPTS {
        h.host.advance(EVENT_RETRY_MS);
        h.read_events().await;
        let expected = if attempt < EVENT_ATTEMPTS { 0 } else { 1 };
        assert_eq!(position().await, Some(expected), "after attempt {attempt}");
    }

    h.host.grant_broken.lock().unwrap().clear();
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    let runs = runs_of(&h, "on_review").await;
    assert_eq!(runs.len(), 1, "later events start again");
    assert!(matches!(runs[0].trigger, RunTrigger::Event { seq: 2, .. }));
}

#[tokio::test]
async fn a_broken_flow_does_not_keep_another_flow_from_starting_on_the_same_event() {
    let h = Harness::new();
    // Saved first, so tried first.
    h.host.save("broken", ON_REVIEW, FlowMode::On);
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    h.host
        .grant_broken
        .lock()
        .unwrap()
        .push("broken".to_owned());
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert_eq!(
        runs_of(&h, "on_review").await.len(),
        1,
        "started on the first pass"
    );
    assert!(runs_of(&h, "broken").await.is_empty());

    // Its attempts do not start the healthy flow twice; once mended, the broken one starts.
    h.host.advance(EVENT_RETRY_MS);
    h.read_events().await;
    h.host.grant_broken.lock().unwrap().clear();
    h.host.advance(EVENT_RETRY_MS);
    h.read_events().await;
    assert_eq!(runs_of(&h, "on_review").await.len(), 1);
    assert_eq!(runs_of(&h, "broken").await.len(), 1);
    let saved = h
        .engine
        .db(|db| super::super::runs::saved_position(db, Outbox::Board))
        .await
        .unwrap();
    assert_eq!(saved, Some(1), "the event passed");
}

/// Removes every run of `flow` and returns how many went.
async fn remove_runs_of(h: &Harness, flow: &str) -> usize {
    let ids = runs_of(h, flow).await.into_iter().map(|run| run.id);
    let removal = h.engine.remove_runs(ids.collect()).await.unwrap();
    assert!(removal.kept.is_empty(), "{:?}", removal.kept);
    removal.removed.len()
}

/// Triggers kept for removed runs.
async fn kept_triggers(h: &Harness) -> i64 {
    h.engine
        .db(|db| Ok(db.query_row("SELECT COUNT(*) FROM fired", [], |row| row.get(0))?))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_removed_while_another_flow_holds_its_event_does_not_start_again() {
    let mut h = Harness::new();
    h.host.save("broken", ON_REVIEW, FlowMode::On);
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    h.host
        .grant_broken
        .lock()
        .unwrap()
        .push("broken".to_owned());
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert_eq!(remove_runs_of(&h, "on_review").await, 1);

    // Read again while the broken flow holds the event, also by a restarted engine.
    h.host.advance(EVENT_RETRY_MS);
    h.read_events().await;
    assert!(runs_of(&h, "on_review").await.is_empty());
    h.restart().await;
    h.host.grant_broken.lock().unwrap().clear();
    h.host.advance(EVENT_RETRY_MS);
    h.read_events().await;
    assert!(runs_of(&h, "on_review").await.is_empty());
    assert_eq!(runs_of(&h, "broken").await.len(), 1);
    assert_eq!(kept_triggers(&h).await, 0, "the event passed");

    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert_eq!(runs_of(&h, "on_review").await.len(), 1, "the next one runs");
}

/// The mark of flow `hourly`'s `schedule(every="1h")`.
const HOURLY: &str = r#"p1/hourly#[null,"1h",null]"#;

fn scheduled(on: &str) -> String {
    format!("def main():\n    return 1\n\nflow(name=\"S\", on=[{on}], main=main)\n")
}

#[tokio::test]
async fn an_edited_schedule_counts_from_the_edit_not_the_old_ones_last_firing() {
    let h = Harness::new();
    let save = |on: &str| h.host.save("s", &scheduled(on), FlowMode::On);
    let fire = async || {
        h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
        h.settle().await;
        runs_of(&h, "s").await.len()
    };
    save(r#"schedule(every="6h")"#);
    assert_eq!(fire().await, 0);
    h.host.advance(3 * 3_600_000);
    // Two hours after the old schedule's mark is past already.
    save(r#"schedule(every="2h")"#);
    assert_eq!(fire().await, 0, "the new schedule counts from now");
    h.host.advance(2 * 3_600_000);
    assert_eq!(fire().await, 1);

    // Another schedule inserted before it takes nothing from it.
    h.host.advance(3_600_000);
    save(r#"schedule(every="30m"), schedule(every="2h")"#);
    assert_eq!(fire().await, 1);
    // One dropped and written again counts from its return.
    save(r#"schedule(every="2h")"#);
    assert_eq!(fire().await, 1);
    h.host.advance(3_600_000);
    save(r#"schedule(every="30m"), schedule(every="2h")"#);
    assert_eq!(fire().await, 2, "only the two-hour schedule is due");
}

#[tokio::test]
async fn a_schedule_whose_start_fails_to_read_fires_later_not_never() {
    let h = Harness::new();
    h.host.save(
        "hourly",
        r#"
def main():
    return "tick"

flow(name="Hourly", on=schedule(every="1h"), main=main)
"#,
        FlowMode::On,
    );
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    let due = h.host.now_ms() + 3_600_000;
    h.host.advance(3_600_000);
    h.host
        .grant_failures
        .store(1, std::sync::atomic::Ordering::Release);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert!(runs_of(&h, "hourly").await.is_empty());
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    assert!(runs_of(&h, "hourly").await.is_empty(), "backs off");

    h.host.advance(SCHEDULE_RETRY_MS);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    let runs = runs_of(&h, "hourly").await;
    assert_eq!(runs.len(), 1, "the firing is kept");
    assert_eq!(runs[0].trigger, RunTrigger::Schedule { at_ms: due });

    // A crash after the start, before the mark moved: the firing finds its run.
    let anchor = due - 3_600_000;
    h.engine
        .db(move |db| super::super::runs::save_schedule_mark(db, HOURLY, anchor))
        .await
        .unwrap();
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert_eq!(runs_of(&h, "hourly").await.len(), 1, "no second run");

    // Nor does it when that run was removed before the mark moved.
    h.engine
        .db(move |db| super::super::runs::save_schedule_mark(db, HOURLY, anchor))
        .await
        .unwrap();
    assert_eq!(remove_runs_of(&h, "hourly").await, 1);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert!(runs_of(&h, "hourly").await.is_empty(), "no second run");
    assert_eq!(kept_triggers(&h).await, 0, "the mark passed the firing");
    h.host.advance(3_600_000);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert_eq!(runs_of(&h, "hourly").await.len(), 1, "the next firing");
}

/// The real config's ID for the harness's project, whose own ID is no storage ID.
const REPO: &str = "1000000000000001";

/// Agents `a` and `b` in project [`REPO`], `c` in another, with the daemon's real task store
/// writing its events to a real workspace log.
struct RealTasks {
    manager: std::sync::Arc<crate::session::SessionRuntime>,
    app: crate::application::Application,
}

impl RealTasks {
    fn new() -> Self {
        use crate::config::{Config, ProjectCfg, SessionCfg};
        let agent = |name: &str, project: &str| {
            SessionCfg::named(name)
                .in_project(project)
                .with_state_id(format!("{:0>16x}", name.as_bytes()[0]))
        };
        let manager = crate::session::test_manager(Config {
            projects: vec![
                ProjectCfg::at("repo", "/repo").with_id(REPO),
                ProjectCfg::at("elsewhere", "/elsewhere").with_id("2000000000000002"),
            ],
            sessions: vec![
                agent("a", "repo"),
                agent("b", "repo"),
                agent("c", "elsewhere"),
            ],
            ..Default::default()
        });
        let app = crate::application::Application::from_runtime(&manager);
        Self { manager, app }
    }

    /// Sends a task from `from` to `to` and its recipient finishes it, without a gate.
    async fn finish(&self, from: &str, to: &str) -> String {
        let sessions = &self.manager;
        let sender = sessions.task_participant(from).await.unwrap();
        let recipient = sessions.task_participant(to).await.unwrap();
        let identity = recipient.identity.clone();
        let task = sessions
            .create_task_with(sender, recipient, "Do it".into(), None, Default::default())
            .await
            .unwrap();
        sessions
            .task_store()
            .update_task_async(&identity, to, &task.id, crate::tasks::Status::Done, None)
            .await
            .unwrap();
        task.id
    }

    /// The log's events, [`REPO`]'s under the harness's project ID.
    fn events(&self) -> Vec<WorkspaceEvent> {
        let mut events = self
            .app
            .services
            .flow_events
            .workspace
            .read_after(0, 100)
            .unwrap();
        for event in &mut events {
            if event.project == REPO {
                super::super::harness::PROJECT.clone_into(&mut event.project);
            }
        }
        events
    }
}

#[tokio::test]
async fn a_real_task_finished_between_the_projects_agents_starts_its_flow_and_one_elsewhere_does_not()
 {
    let h = Harness::new();
    h.host.save("on_task", ON_TASK, FlowMode::On);
    h.read_events().await;
    let tasks = RealTasks::new();
    tasks.finish("a", "c").await;
    let ours = tasks.finish("a", "b").await;
    let mut started_on = None;
    for event in tasks.events() {
        let event = h.host.workspace.append(event);
        if event.kind
            == (EventKind::TaskFinished {
                task: ours.clone(),
                status: "done".into(),
            })
        {
            started_on = Some(event.seq);
        }
    }
    h.read_events().await;
    let runs = runs_of(&h, "on_task").await;
    assert_eq!(runs.len(), 1, "only the project's own task");
    assert_eq!(runs[0].result, Some(json!(started_on.unwrap())));
}

#[tokio::test]
async fn an_event_matched_on_an_earlier_read_starts_only_if_the_snapshot_still_matches() {
    let h = Harness::new();
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    h.read_events().await;
    // The engine matched on this read; a save since moved the trigger to `done`.
    let before = h.host.flows.lock().unwrap().clone();
    *h.host.stale_active.lock().unwrap() = Some(before);
    h.host.save(
        "on_review",
        &ON_REVIEW.replace("to=\"review\"", "to=\"done\""),
        FlowMode::On,
    );
    h.host.board.push(moved("review"), None);
    h.read_events().await;
    assert!(runs_of(&h, "on_review").await.is_empty(), "nothing started");
    let saved = h
        .engine
        .db(|db| super::super::runs::saved_position(db, Outbox::Board))
        .await
        .unwrap();
    assert_eq!(saved, Some(1), "the event is consumed, not retried");
}

#[tokio::test]
async fn a_due_schedule_starts_only_if_the_snapshot_still_declares_it() {
    let h = Harness::new();
    let hourly = r#"
def main():
    return "tick"

flow(name="Hourly", on=schedule(every="1h"), main=main)
"#;
    h.host.save("hourly", hourly, FlowMode::On);
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.host.advance(3_600_000);
    // The engine read the schedule; a save since made the flow start-only, still On.
    let before = h.host.flows.lock().unwrap().clone();
    *h.host.stale_active.lock().unwrap() = Some(before);
    h.host.save(
        "hourly",
        &hourly.replace("schedule(every=\"1h\")", "start()"),
        FlowMode::On,
    );
    h.engine.fire_schedules(h.host.now_ms()).await.unwrap();
    h.settle().await;
    assert!(
        runs_of(&h, "hourly").await.is_empty(),
        "the replacement does not run on the schedule it dropped"
    );
    // The firing counts as passed: the mark moved to now, and nothing waits to retry.
    let mark = h
        .engine
        .db(|db| super::super::runs::schedule_mark(db, HOURLY))
        .await
        .unwrap();
    assert_eq!(mark, Some(h.host.now_ms()));
}

#[tokio::test]
async fn a_flow_enabled_between_pages_receives_the_next_pages_events() {
    let h = Harness::new();
    h.read_events().await;
    h.host.save("on_review", ON_REVIEW, FlowMode::On);
    *h.host.stale_active.lock().unwrap() = Some(Vec::new());
    for _ in 0..PAGE {
        h.host.board.push(moved("done"), None);
    }
    let next = h.host.board.push(moved("review"), None);
    h.read_events().await;
    let started = runs_of(&h, "on_review").await;
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].result, Some(json!(next.seq)));
}

#[tokio::test]
async fn a_late_event_wake_checks_the_outboxes_before_timing_out() {
    let h = Harness::new();
    h.host.save(
        "waiter",
        r#"
def main():
    return wait_event(card.moved(), timeout="1h").seq

flow(name="Waiter", on=start(), main=main)
"#,
        FlowMode::On,
    );
    h.exec().wait(
        "wait_event",
        WaitSpec::Event {
            trigger: TriggerSpec::Event {
                kind: "card.moved".to_owned(),
                filter: BTreeMap::new(),
            },
            after_board: 0,
            after_workspace: 0,
        },
        Some(h.host.now_ms() + 3_600_000),
    );
    let run = h.start("waiter", json!({})).await.unwrap().id;
    assert_eq!(h.run(&run).await.status, RunStatus::Waiting);
    let mut wake = h.host.board.push(moved("review"), None);
    wake.project = "elsewhere".to_owned();
    let found = h.host.board.push(moved("review"), None);
    h.exec().ready(
        &run,
        Outcome::Value(json!({
            "$type": "Event", "seq": found.seq, "source": "board",
            "kind": found.kind.name(), "project": found.project,
            "actor": found.actor.label(), "details": found.kind,
        })),
    );
    h.host.advance(3_600_001);
    h.engine.step(&run, Some(&wake)).await.unwrap();
    // None asks the executor to scan from the wait's positions.
    assert_eq!(
        *h.exec().checked.lock().unwrap(),
        [(run.clone(), Some(wake.seq)), (run.clone(), None)]
    );
    let row = h.run(&run).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!(found.seq)));
}
