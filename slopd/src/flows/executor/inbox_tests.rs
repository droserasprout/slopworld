//! `ask.host`, `notify.host` and a cancelled run's decisions against the real Inbox.
use serde_json::{Value as Json, json};

use crate::application::inbox::{Inbox, Viewer};
use crate::application::notifications::NotificationKind;
use crate::config::BoardAccess;
use crate::flows::decisions::{AskRequest, MAX_ABOUT, RefKind, Reply};
use crate::flows::engine::host::FailedRun;
use crate::flows::exec::{Checked, Executed, Executor};
use crate::flows::executor::inbox::{NOTICE_TITLE_CHARS, headline, report_failed_run};
use crate::flows::executor::tests::{Fixture, STRANGER, TREE, ready};
use crate::flows::store::{
    CommentRule, DecisionChoice, DecisionItemAnswer, DecisionState, Outcome, WaitSpec,
};

/// Asks and answers the decision's ID with the wait's deadline.
#[track_caller]
fn asked(executed: Executed) -> (String, WaitSpec, Option<u64>) {
    match executed {
        Executed::Wait {
            spec,
            deadline_ms,
            effect,
        } => (
            effect["decision"].as_str().unwrap().to_owned(),
            spec,
            deadline_ms,
        ),
        other @ Executed::Done(_) => panic!("expected a decision wait, got {other:?}"),
    }
}

async fn assert_no_open_decisions(fixture: &Fixture) {
    let decisions = &fixture.app.services.decisions;
    assert!(decisions.open().await.unwrap().is_empty());
}

fn review(about: &Json) -> Json {
    json!({
        "text": "Land it?\n\nThe checks passed.", "title": "Land feature", "about": about,
        "choices": [
            {"key": "land", "label": "Land"},
            {"key": "changes", "label": "Request changes", "comment": "required"},
        ],
    })
}

#[tokio::test]
async fn an_ask_parks_on_its_decision_until_the_user_answers() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.index = 12;
    let card = fixture.card("Feature", "review").await;
    let args = review(&json!([
        {"$ref": "worktree", "id": TREE},
        {"$ref": "card", "id": card.id, "key": card.key},
    ]));
    let (id, spec, deadline_ms) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    assert_eq!(
        spec,
        WaitSpec::Decision {
            decision: id.clone()
        }
    );
    assert_eq!(deadline_ms, None);

    let decision = fixture
        .app
        .services
        .decisions
        .get(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(decision.thread, "run:r1::7");
    assert_eq!(
        (decision.run.as_deref(), decision.idx),
        (Some("r1"), Some(12))
    );
    assert_eq!(decision.asker, ctx.actor);
    assert_eq!(decision.project, ctx.project);
    assert_eq!(decision.title, "Land feature");
    assert_eq!(decision.choices[1].comment, CommentRule::Required);
    let about: Vec<_> = decision
        .about
        .iter()
        .map(|r| (r.kind, r.label.as_str()))
        .collect();
    assert_eq!(
        about,
        [(RefKind::Worktree, "feature"), (RefKind::Card, "Feature")]
    );

    assert_eq!(
        fixture.check(&ctx, "ask.host", args.clone(), &spec).await,
        Checked::Pending
    );
    let reply = Reply {
        choice: "changes".into(),
        comment: "Rename it".into(),
        items: Vec::new(),
    };
    Inbox::new(&fixture.app).answer(&id, reply).await.unwrap();
    let answer = ready(fixture.check(&ctx, "ask.host", args, &spec).await);
    assert_eq!(
        answer,
        json!({"$type": "Answer", "decision": id, "choice": "changes", "comment": "Rename it",
               "by": "host", "expired": false, "items": []})
    );
}

#[tokio::test]
async fn a_repeated_ask_of_the_same_step_shares_its_thread() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let (first, ..) = asked(fixture.execute(&ctx, "ask.host", review(&Json::Null)).await);
    let reply = Reply {
        choice: "land".into(),
        comment: String::new(),
        items: Vec::new(),
    };
    Inbox::new(&fixture.app)
        .answer(&first, reply)
        .await
        .unwrap();
    // The loop comes back to the same line; the journal has moved on.
    ctx.index += 2;
    let (second, ..) = asked(fixture.execute(&ctx, "ask.host", review(&Json::Null)).await);
    let decision = fixture
        .app
        .services
        .decisions
        .get(&second)
        .await
        .unwrap()
        .unwrap();
    let earlier: Vec<_> = decision.earlier.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(earlier, [first.as_str()]);

    // The same line of a file it loads is another step.
    ctx.index += 1;
    ctx.place.as_mut().unwrap().path = "review.star".into();
    let (other, ..) = asked(fixture.execute(&ctx, "ask.host", review(&Json::Null)).await);
    let decisions = &fixture.app.services.decisions;
    let other = decisions.get(&other).await.unwrap().unwrap();
    assert!(other.earlier.is_empty());
}

#[tokio::test]
async fn an_ask_repeated_after_a_crash_waits_on_the_question_still_open() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let args = json!({"text": "Go?", "choices": [{"key": "yes", "label": "Yes"}],
                      "deadline": "1h"});
    // The engine's question about the call is not the call's own.
    let uncertain = AskRequest {
        project: ctx.project.clone(),
        asker: ctx.actor.clone(),
        run: Some(ctx.run.clone()),
        idx: Some(i64::from(ctx.index)),
        thread: Some("run:r1:1:uncertain".into()),
        title: String::new(),
        body: "Go?".into(),
        about: Vec::new(),
        choices: vec![DecisionChoice {
            key: "yes".into(),
            label: "Yes".into(),
            comment: CommentRule::None,
        }],
        comment: CommentRule::None,
        items: Vec::new(),
        deadline_ms: None,
        default_choice: None,
    };
    let inbox = Inbox::new(&fixture.app);
    let uncertain = inbox.ask(uncertain, Viewer::Any).await.unwrap();
    let (first, _, deadline) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    assert_ne!(first, uncertain.id);
    // The daemon died before the engine parked the wait; Retry asks again, later.
    ctx.now_ms += 60_000;
    let (second, _, again) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    assert_eq!(second, first);
    assert_eq!(again, deadline, "the open question's own deadline");
    let decisions = &fixture.app.services.decisions;
    assert_eq!(decisions.open().await.unwrap().len(), 2);
    // The next ask is a question of its own, though it is on the same line.
    ctx.index += 1;
    let (other, ..) = asked(fixture.execute(&ctx, "ask.host", args).await);
    assert_ne!(other, first);
    assert_ne!(other, uncertain.id);
    let other = decisions.get(&other).await.unwrap().unwrap();
    assert_eq!(other.thread, "run:r1::7");
}

#[tokio::test]
async fn a_deadline_with_a_default_is_the_inboxs_and_without_one_the_waits() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let choices = json!([{"key": "yes", "label": "Yes"}, {"key": "no", "label": "No"}]);
    let args = json!({"text": "Deploy?", "choices": choices, "deadline": "24h", "default": "no"});
    let (id, spec, deadline_ms) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    assert_eq!(deadline_ms, None);
    let decision = fixture
        .app
        .services
        .decisions
        .get(&id)
        .await
        .unwrap()
        .unwrap();
    let due = decision.deadline_ms.unwrap();
    assert!(due > crate::clock::unix_ms(), "{due}");
    assert_eq!(decision.default_choice.as_deref(), Some("no"));
    // The deadline passes: the default answers, and the wait reads it as expired.
    Inbox::new(&fixture.app).expire_due(due + 1).await.unwrap();
    let answer = ready(fixture.check(&ctx, "ask.host", args, &spec).await);
    assert_eq!(
        (
            answer["choice"].as_str(),
            answer["by"].as_str(),
            answer["expired"].as_bool()
        ),
        (Some("no"), Some("deadline"), Some(true))
    );

    let (_, _, deadline_ms) = asked(
        fixture
            .execute(
                &ctx,
                "ask.host",
                json!({"text": "?", "choices": choices, "deadline": "1h"}),
            )
            .await,
    );
    assert_eq!(deadline_ms, Some(ctx.now_ms + 3_600_000));
}

#[tokio::test]
async fn a_withdrawn_or_unknown_decision_ends_the_wait_with_an_error() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = review(&Json::Null);
    let (id, spec, _) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    fixture.executor.cancel(&ctx).await.unwrap();
    let decision = fixture
        .app
        .services
        .decisions
        .get(&id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(decision.state, DecisionState::Withdrawn);
    let checked = fixture.check(&ctx, "ask.host", args.clone(), &spec).await;
    assert!(
        matches!(&checked, Checked::Ready(Outcome::Error(e)) if e.contains("withdrawn")),
        "{checked:?}"
    );
    let unknown = WaitSpec::Decision {
        decision: "0000000000000000".into(),
    };
    let checked = fixture.check(&ctx, "ask.host", args, &unknown).await;
    assert!(
        matches!(&checked, Checked::Ready(Outcome::Error(e)) if e.contains("no decision")),
        "{checked:?}"
    );
}

#[tokio::test]
async fn a_recheck_that_cannot_read_its_decision_stays_parked() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = review(&Json::Null);
    let (id, spec, _) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    // The store cannot be read: the decision is neither open nor gone.
    let db = crate::flows::store::open(fixture.app.services.decisions.path()).unwrap();
    db.execute("ALTER TABLE decisions RENAME TO decisions_away", [])
        .unwrap();
    let checked = fixture.check(&ctx, "ask.host", args.clone(), &spec).await;
    assert_eq!(checked, Checked::Unavailable);

    // Once it reads again the same wait ends on the answer.
    db.execute("ALTER TABLE decisions_away RENAME TO decisions", [])
        .unwrap();
    Inbox::new(&fixture.app)
        .answer(
            &id,
            Reply {
                choice: "land".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await
        .unwrap();
    let answer = ready(fixture.check(&ctx, "ask.host", args, &spec).await);
    assert_eq!(answer["choice"], "land");
}

#[tokio::test]
async fn malformed_questions_are_refused_before_anything_is_asked() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let choices = json!([{"key": "yes", "label": "Yes"}]);
    for (args, expected) in [
        (json!({"text": "?", "comment": "none"}), "open question"),
        (
            json!({"text": "?", "choices": choices, "default": "maybe", "deadline": "1h"}),
            "not one of the choices",
        ),
        (
            json!({"text": "?", "choices": choices, "default": "yes"}),
            "set deadline",
        ),
        (
            json!({"text": "?", "choices": choices, "comment": "sometimes"}),
            "optional or required",
        ),
        (
            json!({"text": "?", "choices": choices, "deadline": "soon"}),
            "duration",
        ),
        (
            json!({"text": "?", "comment": "optional", "about": {"$ref": "worktree", "id": "nope"}}),
            "No worktree",
        ),
    ] {
        let error = fixture.error(&ctx, "ask.host", args).await;
        assert!(error.contains(expected), "{error}");
    }
    assert_no_open_decisions(&fixture).await;
}

#[tokio::test]
async fn an_ask_names_only_what_the_run_may_read() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Hidden", "ready").await;
    let theirs = fixture
        .app
        .sessions
        .create_task_with(
            crate::tasks::Participant::named("host".into()),
            crate::tasks::Participant {
                name: "stranger".into(),
                identity: STRANGER.into(),
            },
            "Theirs".into(),
            None,
            Default::default(),
        )
        .await
        .unwrap();
    let mut ctx = fixture.ctx();
    let task = fixture
        .error(
            &ctx,
            "ask.host",
            json!({"text": "?", "comment": "optional", "about": {"$ref": "task", "id": theirs.id}}),
        )
        .await;
    assert!(task.contains("No task"), "{task}");
    ctx.permissions.board_access = BoardAccess::Off;
    let card = fixture
        .error(
            &ctx,
            "ask.host",
            json!({"text": "?", "comment": "optional", "about": {"$ref": "card", "id": card.id}}),
        )
        .await;
    assert!(card.contains("No card"), "{card}");
    assert_no_open_decisions(&fixture).await;
}

#[tokio::test]
async fn a_notice_stays_in_the_inbox_linked_to_its_run_and_subject_until_dismissed() {
    let fixture = Fixture::new(&["Backlog"]).await;
    let card = fixture.card("Fix it", "Backlog").await;
    let ctx = fixture.ctx();
    for about in [
        json!({"$ref": "card", "id": card.id}),
        // Gone: a notice may be about what the flow just removed.
        json!({"$ref": "worktree", "id": "removed"}),
    ] {
        let args = json!({"text": "Deployed\n\nAll green.\nTwo hosts.", "about": about});
        fixture.value(&ctx, "notify.host", args).await;
    }
    let notifications = &fixture.app.services.notifications;
    let pending = notifications.pending();
    assert_eq!(pending.len(), 2, "one does not replace the other");
    let kept = &pending[0];
    assert!(kept.persistent && kept.kind.is_alert());
    assert_eq!(kept.title, "flow:deliver#r1: Deployed");
    assert_eq!(kept.body, "All green.\nTwo hosts.");
    assert_eq!(kept.project, ctx.project);
    let about = |index: usize| {
        pending[index]
            .about
            .iter()
            .map(|link| (link.kind, link.label.as_str()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        about(0),
        [(RefKind::Run, "flow:deliver#r1"), (RefKind::Card, "Fix it")]
    );
    assert_eq!(about(1)[1], (RefKind::Worktree, ""));
    // With the card resolved, the list still encodes for every client.
    let event = crate::application::Event::Attention {
        pending: pending.clone(),
    };
    event.to_protobuf().unwrap();
    assert_no_open_decisions(&fixture).await;

    notifications.dismiss(&[kept.id], None);
    assert_eq!(notifications.pending().len(), 1);

    // As many subjects as an ask takes, and the run.
    let subjects: Vec<_> = (0..MAX_ABOUT)
        .map(|index| json!({"$ref": "worktree", "id": format!("removed-{index}")}))
        .collect();
    let args = json!({"text": "Cleaned up", "about": subjects});
    fixture.value(&ctx, "notify.host", args).await;
    let last = &notifications.pending()[1].about;
    assert_eq!(last.len(), MAX_ABOUT + 1);
    assert_eq!(last[MAX_ABOUT].id, format!("removed-{}", MAX_ABOUT - 1));
}

#[tokio::test]
async fn a_failed_run_raises_an_alert_with_its_flow_subject_and_the_errors_first_line() {
    let fixture = Fixture::new(&["Backlog"]).await;
    let card = fixture.card("Fix it", "Backlog").await;
    let project = fixture.ctx().project;
    let on_card = json!({"$ref": "card", "id": card.id, "label": card.key});
    for (subject, dry_run) in [
        (Some(on_card.clone()), false),
        // Nothing links to an agent.
        (
            Some(json!({"$ref": "agent", "id": "id-a", "label": "slop-1"})),
            false,
        ),
        (None, false),
        (Some(on_card), true),
    ] {
        let failed = FailedRun {
            project: project.clone(),
            run: "r1".into(),
            flow: "deliver".into(),
            subject,
            error: "line 3: nope\n  in main".into(),
            dry_run,
        };
        report_failed_run(&fixture.app, failed).await;
    }
    let notifications = &fixture.app.services.notifications;
    let pending = notifications.pending();
    let titles: Vec<_> = pending.iter().map(|view| view.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            format!("flow:deliver#r1 failed for {}", card.key).as_str(),
            "flow:deliver#r1 failed for slop-1",
            "flow:deliver#r1 failed",
            format!("flow:deliver#r1 failed for {} (dry run)", card.key).as_str(),
        ]
    );
    let alert = &pending[0];
    assert_eq!(alert.kind, NotificationKind::FlowFailed);
    assert!(alert.persistent && alert.kind.is_alert());
    assert_eq!(alert.body, "line 3: nope");
    assert_eq!(alert.project, project);
    let about: Vec<_> = alert.about.iter().map(|r| (r.kind, &*r.label)).collect();
    assert_eq!(
        about,
        [(RefKind::Run, "flow:deliver#r1"), (RefKind::Card, "Fix it")]
    );
    assert_eq!(pending[1].about.len(), 1);
}

#[test]
fn a_notice_s_title_is_its_first_line_and_a_cut_one_is_repeated_whole() {
    assert_eq!(headline("Done"), ("Done".to_owned(), String::new()));
    let long = format!("{}\nrest", "é".repeat(NOTICE_TITLE_CHARS + 1));
    let (title, body) = headline(&long);
    assert_eq!(title.chars().count(), NOTICE_TITLE_CHARS);
    assert!(title.ends_with('…'));
    assert_eq!(body, long);
}

fn cleanup(items: &Json) -> Json {
    json!({"text": "Clean up?", "choices": [{"key": "go", "label": "Go"}], "items": items})
}

#[tokio::test]
async fn an_ask_with_items_answers_every_row_in_the_asked_order() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let args = cleanup(&json!([
        {"key": "logs", "label": "Old logs", "description": "3 GiB", "checked": true,
         "input": "optional"},
        {"key": "cache", "label": "Cache", "checked": false, "input": "required"},
        {"key": "tmp", "label": "Temp files"},
    ]));
    let (id, spec, _) = asked(fixture.execute(&ctx, "ask.host", args.clone()).await);
    let decision = fixture
        .app
        .services
        .decisions
        .get(&id)
        .await
        .unwrap()
        .unwrap();
    let rows: Vec<_> = decision
        .items
        .iter()
        .map(|item| (item.key.as_str(), item.checked, item.input))
        .collect();
    assert_eq!(
        rows,
        [
            ("logs", true, CommentRule::Optional),
            ("cache", false, CommentRule::Required),
            // Left out: ticked, optional text.
            ("tmp", true, CommentRule::Optional),
        ]
    );
    assert_eq!(decision.items[0].description, "3 GiB");

    let reply = Reply {
        choice: "go".into(),
        comment: String::new(),
        items: vec![DecisionItemAnswer {
            key: "cache".into(),
            checked: true,
            text: "only the build cache".into(),
        }],
    };
    Inbox::new(&fixture.app).answer(&id, reply).await.unwrap();
    let answer = ready(fixture.check(&ctx, "ask.host", args, &spec).await);
    assert_eq!(
        answer["items"],
        json!([
            {"$type": "ItemAnswer", "key": "logs", "checked": true, "text": ""},
            {"$type": "ItemAnswer", "key": "cache", "checked": true, "text": "only the build cache"},
            {"$type": "ItemAnswer", "key": "tmp", "checked": true, "text": ""},
        ])
    );
}

#[tokio::test]
async fn an_ask_with_invalid_items_is_refused_before_anything_is_asked() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    for (items, refusal) in [
        (
            json!([{"key": "a", "label": "A"}, {"key": "a", "label": "B"}]),
            "given twice",
        ),
        (
            json!([{"key": "a", "label": "A", "input": "maybe"}]),
            "input must be",
        ),
        (json!([{"key": "", "label": "A"}]), "needs a key"),
    ] {
        let error = fixture.error(&ctx, "ask.host", cleanup(&items)).await;
        assert!(error.contains(refusal), "{error}");
    }
    assert_no_open_decisions(&fixture).await;
}

#[tokio::test]
async fn a_dry_run_answers_each_item_with_its_default_and_asks_nothing() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.mode = crate::flows::store::FlowMode::DryRun;
    let answer = fixture
        .value(
            &ctx,
            "ask.host",
            cleanup(&json!([
                {"key": "logs", "label": "Old logs", "checked": true, "input": "none"},
                {"key": "cache", "label": "Cache", "checked": false, "input": "required"},
            ])),
        )
        .await;
    assert_eq!(answer["choice"], "go");
    assert_eq!(
        answer["items"],
        json!([
            {"$type": "ItemAnswer", "key": "logs", "checked": true, "text": ""},
            {"$type": "ItemAnswer", "key": "cache", "checked": false, "text": ""},
        ])
    );
    assert_no_open_decisions(&fixture).await;
    // A dry run refuses the items a real ask would.
    let error = fixture
        .error(
            &ctx,
            "ask.host",
            cleanup(&json!([{"key": "a", "label": "A"}, {"key": "a", "label": "B"}])),
        )
        .await;
    assert!(error.contains("given twice"), "{error}");
}
