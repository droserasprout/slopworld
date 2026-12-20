//! Group waits (order, immediate settling, members that end badly), event waits (positions,
//! the run's project, the event the engine passes) and sleep.
use serde_json::{Value as Json, json};

use crate::flows::events::{Actor, EventKind, NewEvent};
use crate::flows::exec::{Checked, Executed};
use crate::flows::executor::tests::{AGENT, ELSEWHERE, Fixture, PROJECT, agent_ref, call, ready};
use crate::flows::store::{Outcome, WaitSpec};
use crate::tasks::{Status, Writer};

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
    // Without the waiting call the order is the spec's own.
    let unordered = fixture.executor.check_call(&ctx, None, &all, None).await;
    assert_eq!(ready(unordered), json!(["B", "A"]));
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
    let checked = fixture.executor.check_call(&ctx, None, &spec, None).await;
    assert!(matches!(checked, Checked::Ready(Outcome::Error(e)) if e.contains("no longer exists")));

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
        .check_call(&ctx, Some(&call("wait_event", args)), &spec, Some(&handed))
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
