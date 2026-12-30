//! Group waits (order, immediate settling, members that end badly), event waits (positions,
//! the run's project, the event the engine passes) and sleep.
use serde_json::{Value as Json, json};

use crate::flows::events::{Actor, EventKind, NewEvent};
use crate::flows::exec::{Checked, Executed, Executor};
use crate::flows::executor::tests::{
    AGENT, ELSEWHERE, Fixture, OTHER, PROJECT, agent_ref, call, ready,
};
use crate::flows::store::{Outcome, WaitSpec};
use crate::tasks::{Participant, Status, Writer};

fn run(id: &str) -> Json {
    json!({"$ref": "run", "id": id})
}

fn ended(fixture: &Fixture, run: &str, outcome: Outcome) {
    fixture
        .executor
        .runs
        .ended
        .lock()
        .unwrap()
        .insert(run.into(), outcome);
}

#[track_caller]
fn wait(executed: Executed) -> (WaitSpec, Option<u64>) {
    match executed {
        Executed::Wait {
            spec, deadline_ms, ..
        } => (spec, deadline_ms),
        other @ Executed::Done(_) => panic!("expected a wait, got {other:?}"),
    }
}

#[tokio::test]
async fn group_waits_answer_in_the_scripts_order_once_their_members_end() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let of = json!({"of": [run("b"), run("a")], "timeout": "1h"});
    let (any, deadline) = wait(fixture.execute(&ctx, "wait_any", of.clone()).await);
    assert_eq!(
        any,
        WaitSpec::Group {
            all: false,
            tasks: Vec::new(),
            runs: vec!["b".into(), "a".into()],
        }
    );
    assert_eq!(deadline, Some(ctx.now_ms + 3_600_000));
    let (all, _) = wait(fixture.execute(&ctx, "wait_all", of.clone()).await);
    assert_eq!(
        fixture.check(&ctx, "wait_any", of.clone(), &any).await,
        Checked::Pending
    );

    ended(&fixture, "a", Outcome::Value(json!("A")));
    assert_eq!(
        ready(fixture.check(&ctx, "wait_any", of.clone(), &any).await),
        json!({"index": 1, "value": "A"})
    );
    assert_eq!(
        fixture.check(&ctx, "wait_all", of.clone(), &all).await,
        Checked::Pending
    );
    ended(&fixture, "b", Outcome::Value(json!("B")));
    assert_eq!(
        ready(fixture.check(&ctx, "wait_all", of.clone(), &all).await),
        json!(["B", "A"])
    );
}

#[tokio::test]
async fn a_group_whose_members_already_ended_settles_at_once() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let sent = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": agent_ref("agent", AGENT), "text": "Go"}),
        )
        .await;
    let id = sent["id"].as_str().unwrap().to_owned();
    let of = json!({"of": [{"$ref": "task", "id": id}, run("child")]});
    let (spec, _) = wait(fixture.execute(&ctx, "wait_any", of.clone()).await);
    assert_eq!(
        spec,
        WaitSpec::Group {
            all: false,
            tasks: vec![id.clone()],
            runs: vec!["child".into()],
        }
    );

    let task = fixture.task(&id).await;
    let finished = id.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.update_gated(
                &task.to_id,
                Writer::Daemon,
                &finished,
                Status::Done,
                Some("ok".into()),
                None,
                None,
            )
        })
        .await
        .unwrap();
    let Executed::Done(Outcome::Value(value)) = fixture.execute(&ctx, "wait_any", of.clone()).await
    else {
        panic!("expected an immediate value");
    };
    assert_eq!(value["index"], 0);
    assert_eq!(
        (
            value["value"]["$type"].as_str(),
            value["value"]["ok"].as_bool()
        ),
        (Some("Task"), Some(true))
    );
    assert_eq!(
        ready(fixture.check(&ctx, "wait_any", of, &spec).await)["index"],
        0
    );
}

#[tokio::test]
async fn a_timed_out_group_returns_finished_and_unfinished_members_in_order() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": agent_ref("agent", AGENT), "text": "Go"});
    let sent = fixture.value(&ctx, "task.send", send).await;
    let task = json!({"$ref": "task", "id": sent["id"]});
    let of = json!({
        "of": [run("open"), task, run("done")], "timeout": "1h", "on_timeout": "return",
    });
    ended(&fixture, "done", Outcome::Value(json!("D")));
    let (spec, _) = wait(fixture.execute(&ctx, "wait_all", of.clone()).await);
    let values = ready(fixture.expire(&ctx, "wait_all", of.clone(), &spec).await);
    let late = "timeout after 1h";
    assert_eq!(
        values[0],
        json!({"$type": "RunOutcome", "id": "open", "status": "running", "ok": false,
               "value": null, "error": late})
    );
    assert_eq!(
        (&values[1]["id"], &values[1]["ok"], &values[1]["error"]),
        (&sent["id"], &json!(false), &json!(late))
    );
    assert_eq!(values[2], "D");

    // A member that is gone still ends the group with its error.
    ended(&fixture, "open", Outcome::Error("no such run".into()));
    let failed = fixture.expire(&ctx, "wait_all", of, &spec).await;
    assert!(
        matches!(&failed, Checked::Ready(Outcome::Error(error)) if error.contains("no such run")),
        "{failed:?}"
    );
}

#[tokio::test]
async fn a_member_that_failed_or_vanished_ends_the_group_with_its_error() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    ended(&fixture, "a", Outcome::Error("the child failed".into()));
    let failed = fixture
        .error(&ctx, "wait_all", json!({"of": [run("a"), run("b")]}))
        .await;
    assert!(failed.contains("the child failed"), "{failed}");

    let spec = WaitSpec::Group {
        all: true,
        tasks: vec!["gone".into()],
        runs: Vec::new(),
    };
    let of = json!({"of": [{"$ref": "task", "id": "gone"}]});
    let checked = fixture.check(&ctx, "wait_all", of, &spec).await;
    assert!(matches!(checked, Checked::Ready(Outcome::Error(e)) if e.contains("no task gone")));

    for (args, expected) in [
        (json!({"of": []}), "needs a task"),
        (
            json!({"of": [{"$ref": "card", "id": "c"}]}),
            "expected a task",
        ),
        (json!({"of": [run("a")], "timeout": "soon"}), "duration"),
    ] {
        let error = fixture.error(&ctx, "wait_any", args).await;
        assert!(error.contains(expected), "{error}");
    }
}

fn created(project: &str, name: &str) -> NewEvent {
    NewEvent {
        project: project.into(),
        actor: Actor::Host,
        cause: None,
        at_ms: 1,
        kind: EventKind::WorktreeCreated {
            worktree: format!("w-{name}"),
            name: name.into(),
        },
    }
}

#[tokio::test]
async fn a_failed_outbox_read_leaves_the_matching_event_for_the_next_check() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = json!({"trigger": {"type": "event", "kind": "worktree.created", "filter": {}}});
    let (spec, _) = wait(fixture.execute(&ctx, "wait_event", args.clone()).await);
    fixture
        .app
        .services
        .flow_events
        .workspace
        .record(created(PROJECT, "first"));

    // Hide the table for one scan, keeping the matching event intact.
    let path = fixture
        .app
        .services
        .decisions
        .path()
        .with_file_name("events.sqlite3");
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch("ALTER TABLE events RENAME TO offline")
        .unwrap();
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Unavailable
    );
    db.execute_batch("ALTER TABLE offline RENAME TO events")
        .unwrap();
    let event = ready(fixture.check(&ctx, "wait_event", args, &spec).await);
    assert_eq!(event["worktree"]["name"], "first");
}

#[tokio::test]
async fn an_event_wait_takes_the_first_match_of_its_project_after_it_started() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let log = &fixture.app.services.flow_events.workspace;
    log.record(created(PROJECT, "before"));
    let args = json!({"trigger": {"type": "event", "kind": "worktree.created", "filter": {}}});
    let (spec, deadline) = wait(fixture.execute(&ctx, "wait_event", args.clone()).await);
    assert_eq!(deadline, None);
    let WaitSpec::Event {
        after_workspace, ..
    } = &spec
    else {
        panic!("expected an event wait, got {spec:?}");
    };
    assert!(*after_workspace >= 1);
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Pending
    );

    log.record(created(ELSEWHERE, "elsewhere"));
    log.record(NewEvent {
        kind: EventKind::WorktreeRemoved {
            worktree: "w-x".into(),
            name: "x".into(),
        },
        ..created(PROJECT, "x")
    });
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Pending
    );
    log.record(created(PROJECT, "first"));
    log.record(created(PROJECT, "second"));
    let event = ready(fixture.check(&ctx, "wait_event", args.clone(), &spec).await);
    assert_eq!(event["$type"], "Event");
    assert_eq!(
        (event["kind"].as_str(), event["source"].as_str()),
        (Some("worktree.created"), Some("workspace"))
    );
    assert_eq!(event["worktree"]["name"], "first");

    // An event the engine hands over is taken when it matches, without a read.
    let handed = crate::flows::events::WorkspaceEvent {
        outbox: crate::flows::events::Outbox::Workspace,
        seq: after_workspace + 100,
        project: PROJECT.into(),
        actor: Actor::Host,
        cause: None,
        at_ms: 1,
        kind: EventKind::WorktreeCreated {
            worktree: "w-handed".into(),
            name: "handed".into(),
        },
    };
    let checked = fixture
        .executor
        .check(&ctx, &call("wait_event", args), &spec, Some(&handed))
        .await;
    assert_eq!(ready(checked)["worktree"]["name"], "handed");
}

#[tokio::test]
async fn an_event_wait_needs_an_event_trigger() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let error = fixture
        .error(&ctx, "wait_event", json!({"trigger": {"type": "start"}}))
        .await;
    assert!(error.contains("event trigger"), "{error}");
}

#[tokio::test]
async fn a_sleep_parks_until_its_deadline() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let (spec, deadline) = wait(
        fixture
            .execute(&ctx, "sleep", json!({"duration": "90s"}))
            .await,
    );
    assert_eq!(
        (spec.clone(), deadline),
        (WaitSpec::Sleep, Some(ctx.now_ms + 90_000))
    );
    assert_eq!(
        fixture
            .check(&ctx, "sleep", json!({"duration": "90s"}), &spec)
            .await,
        Checked::Pending
    );
    let error = fixture
        .error(&ctx, "sleep", json!({"duration": "a while"}))
        .await;
    assert!(error.contains("duration"), "{error}");
}

fn handed(seq: i64, kind: EventKind) -> crate::flows::events::WorkspaceEvent {
    crate::flows::events::WorkspaceEvent {
        outbox: kind.outbox(),
        seq,
        project: PROJECT.into(),
        actor: Actor::Host,
        cause: None,
        at_ms: 1,
        kind,
    }
}

#[tokio::test]
async fn a_woken_event_wait_checks_the_given_event_without_scanning() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = json!({"trigger": {"type": "event", "kind": "worktree.created", "filter": {}}});
    let (spec, _) = wait(fixture.execute(&ctx, "wait_event", args.clone()).await);
    fixture
        .app
        .services
        .flow_events
        .workspace
        .record(created(PROJECT, "logged"));
    // Woken by another event: no match, though the log holds one ...
    let other = handed(
        1_000,
        EventKind::WorktreeRemoved {
            worktree: "w".into(),
            name: "w".into(),
        },
    );
    let call = call("wait_event", args.clone());
    let checked = fixture
        .executor
        .check(&ctx, &call, &spec, Some(&other))
        .await;
    assert_eq!(checked, Checked::Pending);
    // ... which the catch-up check after a restart (no event) finds.
    let caught = fixture.executor.check(&ctx, &call, &spec, None).await;
    assert_eq!(ready(caught)["worktree"]["name"], "logged");
}

#[tokio::test]
async fn an_event_shows_only_what_the_run_may_read() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Visible", "ready").await;
    let ours = fixture
        .app
        .sessions
        .create_task_with(
            crate::tasks::Participant::named("host".into()),
            crate::tasks::Participant {
                name: "other".into(),
                identity: OTHER.into(),
            },
            "Theirs".into(),
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let finished = handed(
        1,
        EventKind::TaskFinished {
            task: ours.id.clone(),
            status: "queued".into(),
        },
    );
    let column = |name: &str| crate::flows::events::ColumnRef {
        id: name.into(),
        name: name.into(),
        role: None,
        shadowed: None,
    };
    let moved = handed(
        2,
        EventKind::CardMoved {
            card: crate::flows::events::CardRef {
                id: card.id.clone(),
                key: card.key.clone(),
                board: PROJECT.into(),
            },
            from: column("Ready"),
            to: column("Done"),
        },
    );
    let app = &fixture.app;

    // A run reads the tasks and cards of its project.
    let ctx = fixture.ctx();
    let task = super::event_value(app, &ctx, &finished)
        .await
        .unwrap()
        .task
        .unwrap();
    assert_eq!(
        (task.id.as_str(), task.recipient.as_str()),
        (ours.id.as_str(), "other")
    );
    let event = super::event_value(app, &ctx, &moved).await.unwrap();
    assert_eq!(event.card.unwrap().key, card.key);
    assert_eq!(event.details["to"]["name"], "Done");

    let event = super::event_value(app, &ctx, &finished).await.unwrap();
    assert_eq!(event.details["status"], "queued");

    // A run of another project sees the task only by ID, in the details too.
    let mut outside = fixture.ctx();
    outside.project = ELSEWHERE.into();
    let event = super::event_value(app, &outside, &finished).await.unwrap();
    assert_eq!(event.kind, "task.finished");
    assert_eq!(event.details, json!({"task": ours.id}));
    let task = event.task.unwrap();
    assert_eq!(task.id, ours.id);
    assert!(task.recipient.is_empty() && task.status.is_empty() && task.note.is_none());

    // A run without board access sees no card and no details of a card event.
    let mut blind = fixture.ctx();
    blind.permissions.board_access = crate::config::BoardAccess::Off;
    let event = super::event_value(app, &blind, &moved).await.unwrap();
    assert_eq!(event.kind, "card.moved");
    assert!(event.card.is_none());
    assert_eq!(event.details, json!({}));
}

#[tokio::test]
async fn each_tick_scans_only_what_was_appended_since_the_last() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.index = 5;
    let args = json!({"trigger": {"type": "event", "kind": "worktree.created", "filter": {}}});
    let (spec, _) = wait(fixture.execute(&ctx, "wait_event", args.clone()).await);
    let WaitSpec::Event {
        after_board,
        after_workspace,
        ..
    } = spec.clone()
    else {
        panic!("expected an event wait");
    };
    let log = &fixture.app.services.flow_events.workspace;
    let scans = &fixture.executor.scans;
    assert_eq!(scans.get("r1", 5), None);

    // A tick over unrelated events remembers how far it read.
    log.record(created(ELSEWHERE, "elsewhere"));
    log.record(created(ELSEWHERE, "again"));
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Pending
    );
    let read = scans.get("r1", 5).unwrap();
    assert_eq!(
        (read.board, read.workspace),
        (after_board, after_workspace + 2)
    );
    // The next tick starts there: a position past an event means it is not read again.
    // (Shown by placing the position beyond a matching event.)
    log.record(created(PROJECT, "skipped"));
    let skipped = crate::flows::executor::scans::Positions {
        board: read.board,
        workspace: read.workspace + 1,
    };
    scans.record("r1", 5, skipped, ctx.now_ms);
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Pending
    );
    assert_eq!(scans.get("r1", 5), Some(skipped));
    log.record(created(PROJECT, "found"));
    let found = ready(fixture.check(&ctx, "wait_event", args.clone(), &spec).await);
    assert_eq!(found["worktree"]["name"], "found");
    // Satisfied: the wait's positions are gone.
    assert_eq!(scans.get("r1", 5), None);

    // A restarted executor knows no positions: its first tick catches up from the wait's
    // own start and finds the first match there.
    let restarted = crate::flows::executor::DaemonExecutor::new(
        &fixture.app,
        super::super::tests::FakeRuns::default(),
    );
    let caught = restarted
        .check(&ctx, &call("wait_event", args.clone()), &spec, None)
        .await;
    assert_eq!(ready(caught)["worktree"]["name"], "skipped");

    // Cancelling the run drops what its waits had read.
    scans.record("r1", 5, read, ctx.now_ms);
    fixture.executor.cancel(&ctx).await.unwrap();
    assert_eq!(scans.get("r1", 5), None);
}

impl Fixture {
    /// A task from `from` to `to` (sessions or the host), sent and finished for real: the
    /// task store writes its events to the workspace log.
    async fn finished_task(&self, from: &str, to: &str) -> String {
        let sessions = &self.app.sessions;
        let recipient = sessions.task_participant(to).await.unwrap();
        let task = sessions
            .create_task_with(
                sessions.task_participant(from).await.unwrap(),
                Participant {
                    name: recipient.name.clone(),
                    identity: recipient.identity.clone(),
                },
                "Do it".into(),
                None,
                Default::default(),
            )
            .await
            .unwrap();
        let id = task.id.clone();
        sessions
            .task_store()
            .run(move |tasks| {
                let by = Writer::from(&recipient);
                tasks.update(&recipient.identity, by, &id, Status::Done, None)
            })
            .await
            .unwrap();
        task.id
    }
}

#[tokio::test]
async fn a_real_task_finished_in_the_runs_project_satisfies_its_event_wait_and_one_elsewhere_does_not()
 {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = json!({"trigger": {"type": "event", "kind": "task.finished", "filter": {}}});
    let (spec, _) = wait(fixture.execute(&ctx, "wait_event", args.clone()).await);
    // Sent to an agent of another project, even by one of this project's agents.
    fixture.finished_task("agent", "stranger").await;
    fixture.finished_task("host", "stranger").await;
    assert_eq!(
        fixture.check(&ctx, "wait_event", args.clone(), &spec).await,
        Checked::Pending
    );
    // Between two agents of the project, with no finish gate.
    let ours = fixture.finished_task("agent", "other").await;
    assert!(fixture.task(&ours).await.gate.is_none());
    let event = ready(fixture.check(&ctx, "wait_event", args, &spec).await);
    assert_eq!(event["kind"], "task.finished");
    assert_eq!(event["task"]["id"], ours);
}
