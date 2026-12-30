//! `task.*` and `worker.*` as a run: the run as sender, bounded recipients, `run reassign`,
//! gated and plain waits and what `ok` means for each, result fields, cancellation.
use serde_json::{Value as Json, json};

use crate::config::PermissionScope;
use crate::flows::events::EventSource;
use crate::flows::exec::{Checked, Executed};
use crate::flows::executor::tests::{
    AGENT, ELSEWHERE, Fixture, OTHER, PROJECT, STRANGER, agent_ref, ready,
};
use crate::flows::store::{Outcome, WaitSpec};
use crate::tasks::{Gate, GateSettle, Status, Writer, result::FieldValue};

/// Ends task `id` as its recipient would, with a gate record and fields.
async fn end(
    fixture: &Fixture,
    id: &str,
    status: Status,
    gate: Option<Gate>,
    fields: &[(&str, FieldValue)],
) {
    let task = fixture.task(id).await;
    let fields = (!fields.is_empty()).then(|| {
        fields
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect()
    });
    let id = id.to_owned();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.update_gated(
                &task.to_id,
                Writer::Daemon,
                &id,
                status,
                Some("result".into()),
                gate,
                fields,
            )
        })
        .await
        .unwrap();
}

fn id(value: &Json) -> String {
    value["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_sent_task_records_the_run_as_sender_its_declared_result_and_its_cards() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Linked", "ready").await;
    let ctx = fixture.ctx();
    let sent = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": agent_ref("agent", AGENT), "text": "Review it",
                   "result": {"verdict": ["approve", "changes"], "notes": "text"},
                   "link": {"$ref": "card", "id": card.id, "key": card.key}}),
        )
        .await;
    assert_eq!(sent["$type"], "Task");
    assert_eq!(sent["sender"], "flow:deliver#r1");
    assert_eq!(sent["recipient"], "agent");
    assert_eq!(sent["status"], "queued");
    assert_eq!(sent["fields"], json!({}));
    let task = fixture.task(&id(&sent)).await;
    assert_eq!(task.from_id, "flow:deliver#r1");
    assert_eq!(task.to_id, AGENT);
    assert_eq!(task.result.len(), 2);
    assert!(!task.hold_gate);

    let catalog = fixture
        .app
        .services
        .boards
        .run(
            vec![(super::super::tests::PROJECT.into(), "repo".into())],
            None,
        )
        .await
        .unwrap();
    let links: Vec<_> = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .flat_map(|card| &card.links)
        .map(|link| (link.kind.as_str(), link.target.as_str()))
        .collect();
    assert_eq!(links, [("task", task.id.as_str())]);
}

#[tokio::test]
async fn recipients_are_bounded_like_an_agent_callers() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.permissions.followup = PermissionScope::Deny;
    let refused = fixture
        .error(&ctx, "task.send", json!({"to": "other", "text": "x"}))
        .await;
    assert!(refused.contains("`followup`"), "{refused}");
    // The host is always reachable.
    fixture
        .value(&ctx, "task.send", json!({"to": "host", "text": "x"}))
        .await;
    // Project scope stops at the project.
    ctx.permissions.followup = PermissionScope::ProjectAgents;
    fixture
        .value(&ctx, "task.send", json!({"to": "other", "text": "x"}))
        .await;
    let outside = fixture
        .error(&ctx, "task.send", json!({"to": "stranger", "text": "x"}))
        .await;
    assert!(outside.contains("`followup`"), "{outside}");
    let missing = fixture
        .error(&ctx, "task.send", json!({"to": "nobody", "text": "x"}))
        .await;
    assert!(missing.contains("no agent nobody"), "{missing}");
    // Two sends got through; refusals sent nothing.
    let sent = fixture
        .app
        .sessions
        .task_store()
        .all_tasks_async()
        .await
        .unwrap();
    assert_eq!(sent.len(), 2);
}

#[tokio::test]
async fn run_reassign_redirects_tasks_to_the_agent_given_by_value_only() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.agent_override = Some(json!({"$type": "Agent", "id": OTHER, "name": "other"}));
    let by_value = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": agent_ref("agent", AGENT), "text": "x"}),
        )
        .await;
    assert_eq!(by_value["recipient"], "other");
    let by_name = fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "x"}))
        .await;
    assert_eq!(by_name["recipient"], "agent");
    let host = fixture
        .value(&ctx, "task.send", json!({"to": "host", "text": "x"}))
        .await;
    assert_eq!(host["recipient"], "host");
}

#[tokio::test]
async fn a_gated_wait_holds_the_task_and_is_ok_only_on_a_passed_gate() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let args = json!({"to": "agent", "text": "Fix", "wait": true, "timeout": "8h"});
    let Executed::Wait {
        spec,
        deadline_ms,
        effect,
    } = fixture.execute(&ctx, "task.send", args.clone()).await
    else {
        panic!("expected a wait");
    };
    let task = id(&effect);
    assert_eq!(
        spec,
        WaitSpec::Task {
            task: task.clone(),
            gated: true
        }
    );
    assert_eq!(deadline_ms, Some(ctx.now_ms + 8 * 3_600_000));
    assert!(fixture.task(&task).await.hold_gate);
    assert_eq!(
        fixture.check(&ctx, "task.send", args.clone(), &spec).await,
        Checked::Pending
    );

    // Done with the gate skipped: ended, but not ok.
    let skipped = Gate {
        skipped: "no time".into(),
        ..Gate::default()
    };
    end(&fixture, &task, Status::Done, Some(skipped), &[]).await;
    let value = ready(fixture.check(&ctx, "task.send", args.clone(), &spec).await);
    assert_eq!(
        (value["status"].as_str(), value["ok"].as_bool()),
        (Some("done"), Some(false))
    );

    // Done on a passed gate: ok.
    let second = fixture.execute(&ctx, "task.send", args.clone()).await;
    let Executed::Wait { spec, effect, .. } = second else {
        panic!("expected a wait");
    };
    let passed = Gate {
        passed: true,
        ..Gate::default()
    };
    end(&fixture, &id(&effect), Status::Done, Some(passed), &[]).await;
    let value = ready(fixture.check(&ctx, "task.send", args, &spec).await);
    assert_eq!(value["ok"], true);

    // The task is held, so every read of the skipped one agrees it is not ok; a plain wait
    // still resumes with the task.
    for name in ["task.wait", "task.get"] {
        let read = fixture.value(&ctx, name, json!({"task": task})).await;
        assert_eq!(read["ok"], false, "{name}");
    }
    let plain = WaitSpec::Task {
        task: task.clone(),
        gated: false,
    };
    let waited = ready(
        fixture
            .check(&ctx, "task.wait", json!({"task": task}), &plain)
            .await,
    );
    assert_eq!(
        (waited["status"].as_str(), waited["ok"].as_bool()),
        (Some("done"), Some(false))
    );
}

#[tokio::test]
async fn a_gated_wait_that_ends_without_passing_is_a_value_not_ok() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    // A spawned worker's task is held the same way (no tmux here to start one, so the
    // spawn's wait is checked on a sent task).
    let spawn = json!({"template": "reviewer", "task": "Review", "wait": true});
    // Exhausted as the finish gate leaves it: `attempts` counts the rounds handed back
    // (the project's retries), and the final failed round is one more.
    let retries = fixture
        .app
        .config_authority
        .read_config()
        .await
        .project("repo")
        .unwrap()
        .finish_gate
        .retries;
    let exhausted = Gate {
        attempts: retries,
        project_id: PROJECT.into(),
        ..Gate::default()
    };
    let rounds = format!("checks failed after {} attempts", retries + 1);
    let passed = Gate {
        passed: true,
        attempts: 1,
        ..Gate::default()
    };
    // One retry handed back, then the second round failed too.
    let once = Gate {
        attempts: 1,
        ..Gate::default()
    };
    let first = Gate::default();
    let skipped = Gate {
        skipped: "no time".into(),
        ..Gate::default()
    };
    // `end` finishes with the note "result".
    for (name, args, status, gate, error) in [
        ("task.send", &send, Status::Done, Some(passed.clone()), ""),
        (
            "task.send",
            &send,
            Status::Done,
            Some(exhausted.clone()),
            rounds.as_str(),
        ),
        (
            "task.send",
            &send,
            Status::Done,
            Some(once),
            "checks failed after 2 attempts",
        ),
        (
            "task.send",
            &send,
            Status::Done,
            Some(first),
            "checks failed after 1 attempt",
        ),
        (
            "task.send",
            &send,
            Status::Done,
            Some(skipped),
            "gate skipped: no time",
        ),
        (
            "task.send",
            &send,
            Status::Done,
            None,
            "checks did not pass",
        ),
        ("task.send", &send, Status::Failed, None, "failed: result"),
        ("task.send", &send, Status::Canceled, None, "cancelled"),
        ("worker.spawn", &spawn, Status::Done, Some(passed), ""),
        (
            "worker.spawn",
            &spawn,
            Status::Done,
            Some(exhausted),
            rounds.as_str(),
        ),
    ] {
        let Executed::Wait { spec, .. } = fixture.execute(&ctx, "task.send", send.clone()).await
        else {
            panic!("expected a wait");
        };
        let WaitSpec::Task { task, .. } = &spec else {
            panic!("expected a task wait");
        };
        end(&fixture, task, status, gate, &[]).await;
        let value = ready(fixture.check(&ctx, name, args.clone(), &spec).await);
        let task_value = if name == "worker.spawn" {
            &value["task"]
        } else {
            &value
        };
        assert_eq!(task_value["id"], task.as_str(), "{name} {status:?}");
        assert_eq!(task_value["status"], status.name(), "{name} {status:?}");
        assert_eq!(task_value["ok"], error.is_empty(), "{name} {status:?}");
        assert_eq!(task_value["error"], error, "{name} {status:?}");
    }
}

#[tokio::test]
async fn without_project_checks_a_gated_task_is_ok_when_done() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = json!({"to": "agent", "text": "Fix", "wait": true});
    let Executed::Wait { spec, effect, .. } =
        fixture.execute(&ctx, "task.send", args.clone()).await
    else {
        panic!("expected a wait");
    };
    end(&fixture, &id(&effect), Status::Done, None, &[]).await;
    assert_eq!(
        ready(fixture.check(&ctx, "task.send", args, &spec).await)["ok"],
        true
    );
}

#[tokio::test]
async fn worker_result_answers_the_fields_and_fails_unless_done() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let declare =
        json!({"to": "agent", "text": "Review", "result": {"verdict": ["approve", "changes"]}});
    let done = id(&fixture.value(&ctx, "task.send", declare.clone()).await);
    let failed = id(&fixture.value(&ctx, "task.send", declare.clone()).await);
    let open = id(&fixture.value(&ctx, "task.send", declare).await);
    end(
        &fixture,
        &done,
        Status::Done,
        None,
        &[("verdict", FieldValue::Text("changes".into()))],
    )
    .await;
    end(&fixture, &failed, Status::Failed, None, &[]).await;

    let fields = fixture
        .value(&ctx, "worker.result", json!({"task": done}))
        .await;
    assert_eq!(fields, json!({"verdict": "changes"}));
    let error = fixture
        .error(&ctx, "worker.result", json!({"task": failed}))
        .await;
    assert!(error.contains("ended failed"), "{error}");

    let args = json!({"task": open, "timeout": "1h"});
    let Executed::Wait { spec, .. } = fixture.execute(&ctx, "worker.result", args.clone()).await
    else {
        panic!("expected a wait");
    };
    assert_eq!(
        spec,
        WaitSpec::Task {
            task: open.clone(),
            gated: false
        }
    );
    end(
        &fixture,
        &open,
        Status::Done,
        None,
        &[("verdict", FieldValue::Text("approve".into()))],
    )
    .await;
    assert_eq!(
        ready(fixture.check(&ctx, "worker.result", args, &spec).await),
        json!({"verdict": "approve"})
    );
}

#[tokio::test]
async fn a_wait_on_a_task_that_disappeared_ends_with_an_error() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let spec = WaitSpec::Task {
        task: "gone".into(),
        gated: false,
    };
    let checked = fixture
        .check(&ctx, "task.wait", json!({"task": "gone"}), &spec)
        .await;
    assert!(matches!(checked, Checked::Ready(Outcome::Error(e)) if e.contains("no longer exists")));
}

/// A task from the host to `recipient`.
async fn hosts_task(fixture: &Fixture, recipient: &str, identity: &str) -> crate::tasks::Task {
    fixture
        .app
        .sessions
        .create_task_with(
            crate::tasks::Participant::named("host".into()),
            crate::tasks::Participant {
                name: recipient.into(),
                identity: identity.into(),
            },
            "Theirs".into(),
            None,
            Default::default(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn a_run_reads_the_tasks_of_its_project() {
    let fixture = Fixture::new(&[]).await;
    let ours = hosts_task(&fixture, "other", OTHER).await;
    let elsewhere = hosts_task(&fixture, "stranger", STRANGER).await;
    let ctx = fixture.ctx();
    assert_eq!(
        fixture
            .value(&ctx, "task.get", json!({"task": ours.id}))
            .await["recipient"],
        "other"
    );
    let hidden = fixture
        .error(&ctx, "task.get", json!({"task": elsewhere.id}))
        .await;
    assert!(hidden.contains("no task"), "{hidden}");
}

#[tokio::test]
async fn cancelling_a_task_needs_the_cancel_scope_and_repeats_harmlessly() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let sent = id(&fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "x"}))
        .await);
    ctx.permissions.cancel = PermissionScope::Deny;
    let refused = fixture
        .error(&ctx, "task.cancel", json!({"task": sent}))
        .await;
    assert!(refused.contains("`cancel`"), "{refused}");
    assert_eq!(fixture.task(&sent).await.status, Status::Queued);

    ctx.permissions.cancel = PermissionScope::ProjectAgents;
    for _ in 0..2 {
        fixture
            .value(&ctx, "task.cancel", json!({"task": sent}))
            .await;
    }
    assert_eq!(fixture.task(&sent).await.status, Status::Canceled);

    // Its own question to the host needs no scope.
    ctx.permissions.cancel = PermissionScope::Deny;
    let asked = id(&fixture
        .value(&ctx, "task.send", json!({"to": "host", "text": "?"}))
        .await);
    fixture
        .value(&ctx, "task.cancel", json!({"task": asked}))
        .await;
    assert_eq!(fixture.task(&asked).await.status, Status::Canceled);
}

#[tokio::test]
async fn a_run_follows_up_only_on_tasks_it_sent() {
    let fixture = Fixture::new(&[]).await;
    let theirs = fixture
        .app
        .sessions
        .create_task_with(
            crate::tasks::Participant::named("host".into()),
            crate::tasks::Participant {
                name: "agent".into(),
                identity: AGENT.into(),
            },
            "Theirs".into(),
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let ctx = fixture.ctx();
    let refused = fixture
        .error(
            &ctx,
            "task.followup",
            json!({"task": theirs.id, "text": "more"}),
        )
        .await;
    assert!(refused.contains("only on tasks it sent"), "{refused}");
}

#[tokio::test]
async fn a_group_wait_refuses_a_task_the_run_may_not_read() {
    let fixture = Fixture::new(&[]).await;
    let ours = hosts_task(&fixture, "other", OTHER).await;
    let theirs = hosts_task(&fixture, "stranger", STRANGER).await;
    for task in [&ours, &theirs] {
        end(&fixture, &task.id, Status::Done, None, &[]).await;
    }
    // A task of the run's project is read ...
    let ctx = fixture.ctx();
    let of = json!({"of": [{"$ref": "task", "id": ours.id}]});
    let read = fixture.value(&ctx, "wait_any", of).await;
    assert_eq!(read["value"]["status"], "done");
    // ... another project's gets the answer an unknown task gets, through both paths.
    let of = json!({"of": [{"$ref": "task", "id": theirs.id}]});
    for name in ["wait_any", "wait_all"] {
        let refused = fixture.error(&ctx, name, of.clone()).await;
        assert!(refused.contains("no task"), "{refused}");
    }
    let spec = WaitSpec::Group {
        all: false,
        tasks: vec![theirs.id.clone()],
        runs: Vec::new(),
    };
    let checked = fixture.check(&ctx, "wait_any", of, &spec).await;
    assert!(
        matches!(&checked, Checked::Ready(Outcome::Error(e)) if e.contains("no task")),
        "{checked:?}"
    );
}

#[tokio::test]
async fn a_held_task_in_a_group_is_ok_only_on_a_passed_gate() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let Executed::Wait { effect, .. } = fixture
        .execute(
            &ctx,
            "task.send",
            json!({"to": "agent", "text": "Fix", "wait": true}),
        )
        .await
    else {
        panic!("expected a wait");
    };
    let held = id(&effect);
    let skipped = Gate {
        skipped: "no time".into(),
        ..Gate::default()
    };
    end(&fixture, &held, Status::Done, Some(skipped), &[]).await;
    let of = json!({"of": [{"$ref": "task", "id": held}]});
    let any = fixture.value(&ctx, "wait_any", of.clone()).await;
    assert_eq!(
        (
            any["value"]["status"].as_str(),
            any["value"]["ok"].as_bool()
        ),
        (Some("done"), Some(false))
    );
    let all = fixture.value(&ctx, "wait_all", of).await;
    assert_eq!(all[0]["ok"], false);
}

#[tokio::test]
async fn a_gated_tasks_ok_follows_its_recipients_project_checks_not_the_runs() {
    // `repo` (the run's project) has checks; `agent` moves to `elsewhere`, which has none, so
    // its finish is not gated and a done task is ok.
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let args = json!({"to": "agent", "text": "Fix", "wait": true});
    let Executed::Wait { spec, effect, .. } =
        fixture.execute(&ctx, "task.send", args.clone()).await
    else {
        panic!("expected a wait");
    };
    fixture
        .app
        .config_authority
        .write()
        .await
        .sessions
        .iter_mut()
        .find(|session| session.name == "agent")
        .unwrap()
        .project = "elsewhere".into();
    fixture.app.sessions.sync_from_config().await;
    end(&fixture, &id(&effect), Status::Done, None, &[]).await;
    assert_eq!(
        ready(fixture.check(&ctx, "task.send", args, &spec).await)["ok"],
        true
    );

    // The other way round: no checks in `repo`, checks in `elsewhere`, where the gate ran; a
    // done task whose gate did not pass is not ok.
    let fixture = Fixture::with(&[], |config| {
        let elsewhere = config
            .projects
            .iter_mut()
            .find(|project| project.name == "elsewhere")
            .unwrap();
        elsewhere.checks = vec![crate::config::CheckCfg {
            name: "check".into(),
            command: "true".into(),
            paths: Vec::new(),
            timeout_s: 60,
            network: false,
        }];
    })
    .await;
    let args = json!({"to": "agent", "text": "Fix", "wait": true});
    let Executed::Wait { spec, effect, .. } =
        fixture.execute(&ctx, "task.send", args.clone()).await
    else {
        panic!("expected a wait");
    };
    let failed = Gate {
        project_id: ELSEWHERE.into(),
        ..Gate::default()
    };
    end(&fixture, &id(&effect), Status::Done, Some(failed), &[]).await;
    assert_eq!(
        ready(fixture.check(&ctx, "task.send", args, &spec).await)["ok"],
        false
    );
}

#[tokio::test]
async fn a_followup_wait_holds_the_task_before_delivering_the_text() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let sent = fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "Fix"}))
        .await;
    let task = id(&sent);
    end(&fixture, &task, Status::Done, None, &[]).await;
    assert!(!fixture.task(&task).await.hold_gate);
    // A live recipient whose terminal (no tmux here) refuses the text: the delivery fails
    // after the run's checks, so whatever the store holds now was done before delivering.
    let cfg = fixture.app.sessions.session_cfg("agent").await.unwrap();
    let _input = fixture.manager.agent_input_fixture(cfg).await;
    let failed = fixture
        .error(
            &ctx,
            "task.followup",
            json!({"task": task, "text": "Again", "wait": true}),
        )
        .await;
    assert!(failed.contains("tmux"), "{failed}");
    let after = fixture.task(&task).await;
    // Held before the delivery; the failed delivery leaves the previous result.
    assert_eq!((after.status, after.hold_gate), (Status::Done, true));
}

#[tokio::test]
async fn a_task_that_ends_while_its_run_is_cancelled_keeps_its_result() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let first = id(&fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "One"}))
        .await);
    let second = id(&fixture
        .value(&ctx, "task.send", json!({"to": "agent", "text": "Two"}))
        .await);
    // Listed while both were open; the first finishes before the cancel commits.
    let listed = vec![first.clone(), second.clone()];
    end(&fixture, &first, Status::Done, None, &[]).await;
    let label = ctx.actor.label();
    let by = Writer::Participant {
        name: label.clone(),
        identity: label.clone(),
    };
    let result = fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| super::cancel_still_open(tasks, &label, by, listed))
        .await
        .unwrap();
    assert!(result.failed.is_empty());
    assert_eq!(fixture.task(&first).await.status, Status::Done);
    assert_eq!(fixture.task(&second).await.status, Status::Canceled);
    // The run's cancel, run again, finds nothing open and succeeds.
    crate::flows::exec::Executor::cancel(&fixture.executor, &ctx)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_recipient_that_moves_after_its_authorization_is_refused_with_no_task_and_no_event() {
    use crate::flows::executor::tests::PROJECT;
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.permissions.followup = PermissionScope::ProjectAgents;
    let app = &fixture.app;
    let log = &app.services.flow_events.workspace;
    let sent = || {
        log.read_after(0, 100)
            .unwrap()
            .into_iter()
            .filter(|event| matches!(event.kind, crate::flows::events::EventKind::TaskSent { .. }))
            .count()
    };

    // Authorized while in the run's project, and still there at commit: sent there.
    let to = super::recipient(app, &ctx, &json!("other")).await.unwrap();
    let task = super::create(app, &ctx, to, "Stay".into(), Default::default())
        .await
        .unwrap();
    assert_eq!(task.project_id, PROJECT);
    assert_eq!(sent(), 1);

    // Authorized, then moved to another project while the cards were looked up.
    let to = super::recipient(app, &ctx, &json!("other")).await.unwrap();
    {
        let mut config = fixture.manager.config_authority.write().await;
        let other = config
            .sessions
            .iter_mut()
            .find(|s| s.state_id == OTHER)
            .unwrap();
        other.project = "elsewhere".into();
    }
    let refused = super::create(app, &ctx, to, "Moved".into(), Default::default())
        .await
        .unwrap_err();
    assert!(format!("{refused:#}").contains("`followup`"), "{refused:#}");
    let tasks = app.sessions.task_store().all_tasks_async().await.unwrap();
    assert!(tasks.iter().all(|task| task.body != "Moved"));
    assert_eq!(sent(), 1, "no event");
    // Asked again, the moved agent is out of the run's reach.
    let error = fixture
        .error(&ctx, "task.send", json!({"to": "other", "text": "x"}))
        .await;
    assert!(error.contains("`followup`"), "{error}");
}

#[tokio::test]
async fn renaming_the_runs_project_and_reusing_its_name_does_not_move_the_authorization() {
    use crate::flows::executor::tests::PROJECT;
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.permissions.followup = PermissionScope::ProjectAgents;
    {
        // The run's project becomes `old` (its agents with it); the other project takes `repo`.
        let mut config = fixture.manager.config_authority.write().await;
        for project in &mut config.projects {
            project.name = if project.id == PROJECT { "old" } else { "repo" }.into();
        }
        for session in &mut config.sessions {
            session.project = if session.state_id == STRANGER {
                "repo"
            } else {
                "old"
            }
            .into();
        }
    }
    // An agent of the project named `repo` now is still outside the run's project.
    let error = fixture
        .error(&ctx, "task.send", json!({"to": "stranger", "text": "x"}))
        .await;
    assert!(error.contains("`followup`"), "{error}");
    // The run's own agents are reached under the new name, and their tasks are in it.
    let sent = fixture
        .value(&ctx, "task.send", json!({"to": "other", "text": "x"}))
        .await;
    let task = fixture.task(sent["id"].as_str().unwrap()).await;
    assert_eq!(task.project_id, PROJECT);
}

#[tokio::test]
async fn an_open_task_is_not_ok_and_says_so() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    let Executed::Wait { effect, .. } = fixture.execute(&ctx, "task.send", send.clone()).await
    else {
        panic!("expected a wait");
    };
    let open = fixture
        .value(&ctx, "task.get", json!({"task": effect["id"]}))
        .await;
    assert_eq!(
        (open["ok"].as_bool(), open["error"].as_str()),
        (Some(false), Some("not finished: queued"))
    );
}

#[tokio::test]
async fn a_timed_out_wait_returns_the_open_task_and_leaves_it_open() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let (spec, task) = held(&fixture, "agent").await;
    let wait = json!({"task": task, "timeout": "1h", "on_timeout": "return"});
    let Executed::Wait { spec: plain, .. } = fixture.execute(&ctx, "task.wait", wait.clone()).await
    else {
        panic!("expected a wait");
    };
    let spawn = json!({"template": "reviewer", "task": "Review", "wait": true});
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    for (name, args, spec) in [
        ("task.wait", &wait, &plain),
        ("task.send", &send, &spec),
        ("worker.spawn", &spawn, &spec),
    ] {
        let value = ready(fixture.expire(&ctx, name, args.clone(), spec).await);
        let value = if name == "worker.spawn" {
            assert_eq!(value["agent"]["template"], "reviewer");
            &value["task"]
        } else {
            &value
        };
        assert_eq!(
            (
                value["id"].as_str(),
                value["status"].as_str(),
                value["ok"].as_bool(),
                value["error"].as_str()
            ),
            (
                Some(task.as_str()),
                Some("queued"),
                Some(false),
                Some("timeout after 1h")
            ),
            "{name}"
        );
    }
    assert_eq!(fixture.task(&task).await.status, Status::Queued);

    // Ended between the check and the timeout: the result wins.
    end(&fixture, &task, Status::Failed, None, &[]).await;
    let value = ready(fixture.expire(&ctx, "task.wait", wait, &plain).await);
    assert_eq!(value["error"], "failed: result");
}

/// Sends `to` a held task and returns the waiting call's spec and task ID.
async fn held(fixture: &Fixture, to: &str) -> (WaitSpec, String) {
    let args = json!({"to": to, "text": "Fix", "wait": true});
    let Executed::Wait { spec, effect, .. } =
        fixture.execute(&fixture.ctx(), "task.send", args).await
    else {
        panic!("expected a wait");
    };
    (spec, id(&effect))
}

#[tokio::test]
async fn a_recorded_gate_verdict_is_final_whatever_the_configuration_says_now() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});

    // A skipped gate records no project; its recipient is removed before the recheck.
    let (skipped_spec, skipped) = held(&fixture, "agent").await;
    let gate = Gate {
        skipped: "no time".into(),
        ..Gate::default()
    };
    end(&fixture, &skipped, Status::Done, Some(gate), &[]).await;
    // Exhausted in the project, whose checks are then removed.
    let (exhausted_spec, exhausted) = held(&fixture, "agent").await;
    let gate = Gate {
        attempts: 2,
        project_id: PROJECT.into(),
        ..Gate::default()
    };
    end(&fixture, &exhausted, Status::Done, Some(gate), &[]).await;
    {
        let mut config = fixture.app.config_authority.write().await;
        config.sessions.retain(|session| session.name != "agent");
        for project in &mut config.projects {
            project.checks.clear();
        }
    }

    let value = ready(
        fixture
            .check(&ctx, "task.send", send.clone(), &skipped_spec)
            .await,
    );
    assert_eq!(
        (value["ok"].as_bool(), value["error"].as_str()),
        (Some(false), Some("gate skipped: no time"))
    );
    let value = ready(
        fixture
            .check(&ctx, "task.send", send, &exhausted_spec)
            .await,
    );
    assert_eq!(
        (value["ok"].as_bool(), value["error"].as_str()),
        (Some(false), Some("checks failed after 3 attempts"))
    );
    for task in [&skipped, &exhausted] {
        assert_eq!(
            fixture.value(&ctx, "task.get", json!({"task": task})).await["ok"],
            false
        );
    }
}

#[tokio::test]
async fn a_task_pruned_before_its_gated_wait_resumes_is_a_value_not_ok() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    let spawn = json!({"template": "reviewer", "task": "Review", "wait": true});
    let (spec, task) = held(&fixture, "agent").await;
    end(&fixture, &task, Status::Done, None, &[]).await;
    let pruned = task.clone();
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| tasks.remove(Writer::Daemon, &pruned, true))
        .await
        .unwrap();

    let value = ready(fixture.check(&ctx, "task.send", send, &spec).await);
    assert_eq!(
        (
            value["id"].as_str(),
            value["ok"].as_bool(),
            value["error"].as_str()
        ),
        (Some(task.as_str()), Some(false), Some("task gone"))
    );
    // The spawn's wait keeps its Worker shape.
    let worker = ready(fixture.check(&ctx, "worker.spawn", spawn, &spec).await);
    assert_eq!(worker["$type"], "Worker");
    assert_eq!(worker["agent"]["template"], "reviewer");
    assert_eq!(
        (
            worker["task"]["id"].as_str(),
            worker["task"]["error"].as_str()
        ),
        (Some(task.as_str()), Some("task gone"))
    );
    // A plain wait keeps its error.
    let plain = WaitSpec::Task {
        task: task.clone(),
        gated: false,
    };
    let checked = fixture
        .check(&ctx, "task.wait", json!({"task": task}), &plain)
        .await;
    assert!(
        matches!(&checked, Checked::Ready(Outcome::Error(error)) if error.contains("no longer exists")),
        "{checked:?}"
    );
}

#[tokio::test]
async fn an_ungated_finish_after_a_followup_drops_the_previous_finishs_gate() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    let (spec, task) = held(&fixture, "agent").await;
    let passed = Gate {
        passed: true,
        project_id: PROJECT.into(),
        ..Gate::default()
    };
    end(&fixture, &task, Status::Done, Some(passed), &[]).await;
    // The project drops its checks; a follow-up reopens the task, which is taken and
    // finished again without a gate.
    fixture
        .app
        .config_authority
        .write()
        .await
        .projects
        .iter_mut()
        .for_each(|project| project.checks.clear());
    let (id, recipient) = (task.clone(), fixture.task(&task).await.to_id);
    fixture
        .app
        .sessions
        .task_store()
        .run(move |tasks| {
            tasks.reopen_for_followup(&id, &recipient, Writer::Daemon)?;
            tasks.update(&recipient, &recipient, &id, Status::Accepted, None)?;
            // The recipient's own finish, which no gate held.
            tasks.update(
                &recipient,
                &recipient,
                &id,
                Status::Done,
                Some("again".into()),
            )
        })
        .await
        .unwrap();
    assert!(fixture.task(&task).await.gate.is_none());
    let value = ready(fixture.check(&ctx, "task.send", send, &spec).await);
    assert_eq!(
        (value["ok"].as_bool(), value["error"].as_str()),
        (Some(true), Some(""))
    );
}

#[tokio::test]
async fn a_multiline_skip_reason_is_one_line_in_the_error() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    let (spec, task) = held(&fixture, "agent").await;
    let skipped = Gate {
        skipped: "no time\r\nCI is down\n".into(),
        ..Gate::default()
    };
    end(&fixture, &task, Status::Done, Some(skipped), &[]).await;
    let value = ready(fixture.check(&ctx, "task.send", send, &spec).await);
    assert_eq!(value["error"], "gate skipped: no time CI is down");
}

/// How a failed gated task came to end, for the reason test.
enum Failure {
    /// The gate settled a round as failed.
    Gate(&'static str),
    /// The gate failed the finish, a follow-up reopened it and the worker exited before
    /// taking it, so the earlier result was restored under a rewritten note.
    Restored(&'static str),
    /// The worker failed it itself.
    Worker(&'static str),
}

#[tokio::test]
async fn a_failure_states_the_gates_reason_not_the_workers_note() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let send = json!({"to": "agent", "text": "Fix", "wait": true});
    let (_, sent) = held(&fixture, "agent").await;
    let sender = fixture.task(&sent).await.from_id;
    for (failure, error) in [
        (
            Failure::Gate("Checks did not run: the worktree is relocating.\nmore detail"),
            "failed: Checks did not run: the worktree is relocating.",
        ),
        (
            Failure::Gate("Worker exited; checks failed: client exit 1.\n--- client ---\nboom"),
            "failed: Worker exited; checks failed: client exit 1.",
        ),
        (
            Failure::Restored("Checks did not run: the worktree is relocating.\nmore detail"),
            "failed: Checks did not run: the worktree is relocating.",
        ),
        (
            Failure::Worker("Tests are red\nsee the log"),
            "failed: Tests are red",
        ),
    ] {
        let sender = sender.clone();
        let id = fixture
            .app
            .sessions
            .task_store()
            .run(move |tasks| {
                let task = tasks.create_worker(
                    sender.clone(),
                    "worker".into(),
                    "Fix".into(),
                    sender,
                    true,
                )?;
                let id = task.id;
                let fail = |tasks: &mut crate::tasks::Tasks, verdict: &str| {
                    let gate = Gate {
                        finish_note: "Built it.".into(),
                        project_id: PROJECT.into(),
                        ..Gate::default()
                    };
                    let note = Some("Built it.".to_owned());
                    let checking = Status::Checking;
                    tasks.update_gated(
                        "worker",
                        "worker",
                        &id,
                        checking,
                        note,
                        Some(gate),
                        None,
                    )?;
                    tasks.set_gate_runs(&id, vec!["run-1".into()])?;
                    let settle = GateSettle::Settle(Status::Failed, verdict.into());
                    tasks.settle_gate(&id, &["run-1".into()], settle)
                };
                match failure {
                    Failure::Gate(verdict) => {
                        fail(tasks, verdict)?;
                    }
                    Failure::Restored(verdict) => {
                        fail(tasks, verdict)?;
                        tasks.reopen_for_followup(&id, "worker", "worker")?;
                        let restored =
                            tasks.fail_worker(&id, "worker", "worker session stopped".into())?;
                        let note = restored.and_then(|task| task.note).unwrap_or_default();
                        assert!(note.starts_with("Follow-up not answered"), "{note}");
                    }
                    Failure::Worker(note) => {
                        let failed = Status::Failed;
                        tasks.update("worker", "worker", &id, failed, Some(note.into()))?;
                    }
                }
                anyhow::Ok(id)
            })
            .await
            .unwrap();
        let spec = WaitSpec::Task {
            task: id,
            gated: true,
        };
        let value = ready(fixture.check(&ctx, "task.send", send.clone(), &spec).await);
        assert_eq!(value["error"], error);
    }
}

#[tokio::test]
async fn a_send_links_each_card_once_however_often_the_link_names_it() {
    let fixture = Fixture::new(&[]).await;
    let first = fixture.card("First", "ready").await;
    let second = fixture.card("Second one", "ready").await;
    let mut ctx = fixture.ctx();
    ctx.index = 2;
    let tree = json!({"$ref": "worktree", "id": crate::flows::executor::tests::TREE});
    fixture
        .value(
            &ctx,
            "card.link",
            json!({"cards": [first.key, second.key], "target": tree}),
        )
        .await;
    ctx.index = 3;
    // The worktree's cards are First and Second; First again is not adjacent to itself.
    let sent = fixture
        .value(
            &ctx,
            "task.send",
            json!({"to": agent_ref("agent", AGENT), "text": "Review it",
                   "link": [tree, {"$ref": "card", "id": first.id, "key": first.key}]}),
        )
        .await;
    let projects = vec![(super::super::tests::PROJECT.into(), "repo".into())];
    let boards = &fixture.app.services.boards;
    let catalog = boards.run(projects, None).await.unwrap();
    let linked: Vec<_> = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .map(|card| {
            card.links
                .iter()
                .filter(|link| link.kind == "task" && link.target == id(&sent))
                .count()
        })
        .collect();
    assert_eq!(linked, [1, 1]);
}
