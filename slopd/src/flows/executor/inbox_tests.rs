//! `ask.host` and `notify.host` through the Inbox trait (a fake until M4 lands).
use serde_json::json;

use crate::flows::api::values::Answer;
use crate::flows::exec::{Checked, Executed};
use crate::flows::executor::tests::{Fixture, ready};
use crate::flows::store::{CommentRule, Outcome, WaitSpec};

#[tokio::test]
async fn an_ask_parks_on_its_decision_until_the_user_answers() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    ctx.index = 12;
    let args = json!({
        "text": "Land it?", "title": "feature", "about": {"$ref": "worktree", "id": "w"},
        "choices": [
            {"key": "land", "label": "Land", "comment": "none"},
            {"key": "changes", "label": "Request changes", "comment": "required"},
        ],
        "comment": "none",
    });
    let Executed::Wait {
        spec,
        deadline_ms,
        effect,
    } = fixture.execute(&ctx, "ask.host", args.clone()).await
    else {
        panic!("expected a wait");
    };
    assert_eq!(
        spec,
        WaitSpec::Decision {
            decision: "decision-1".into()
        }
    );
    assert_eq!(deadline_ms, None);
    assert_eq!(effect, json!({"decision": "decision-1"}));
    let question = fixture.executor.inbox.asked.lock().unwrap()[0].clone();
    assert_eq!(question.thread, "run:r1:12");
    assert_eq!(question.asker, ctx.actor);
    assert_eq!(question.choices[1].comment, CommentRule::Required);

    assert_eq!(
        fixture.check(&ctx, "ask.host", args.clone(), &spec).await,
        Checked::Pending
    );
    let answer = Answer {
        decision: "decision-1".into(),
        choice: "changes".into(),
        comment: "Rename it".into(),
        by: "host".into(),
        expired: false,
    };
    fixture
        .executor
        .inbox
        .answers
        .lock()
        .unwrap()
        .insert("decision-1".into(), answer);
    let answered = ready(fixture.check(&ctx, "ask.host", args, &spec).await);
    assert_eq!(
        (answered["choice"].as_str(), answered["comment"].as_str()),
        (Some("changes"), Some("Rename it"))
    );

    let withdrawn = WaitSpec::Decision {
        decision: "withdrawn".into(),
    };
    let checked = fixture.check(&ctx, "ask.host", json!({}), &withdrawn).await;
    assert!(matches!(checked, Checked::Ready(Outcome::Error(e)) if e.contains("withdrawn")));
}

#[tokio::test]
async fn a_deadline_with_a_default_is_the_inboxs_and_without_one_the_waits() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let choices = json!([{"key": "yes", "label": "Yes"}, {"key": "no", "label": "No"}]);
    let Executed::Wait { deadline_ms, .. } = fixture
        .execute(
            &ctx,
            "ask.host",
            json!({"text": "?", "choices": choices, "deadline": "24h", "default": "no"}),
        )
        .await
    else {
        panic!("expected a wait");
    };
    assert_eq!(deadline_ms, None);
    let asked = fixture.executor.inbox.asked.lock().unwrap()[0].clone();
    assert_eq!(asked.deadline_ms, Some(ctx.now_ms + 24 * 3_600_000));
    assert_eq!(asked.default.as_deref(), Some("no"));
    let Executed::Wait { deadline_ms, .. } = fixture
        .execute(
            &ctx,
            "ask.host",
            json!({"text": "?", "choices": choices, "deadline": "1h"}),
        )
        .await
    else {
        panic!("expected a wait");
    };
    assert_eq!(deadline_ms, Some(ctx.now_ms + 3_600_000));
}

#[tokio::test]
async fn malformed_questions_are_refused_before_anything_is_asked() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let choices = json!([{"key": "yes", "label": "Yes"}]);
    for (args, expected) in [
        (json!({"text": "?", "comment": "none"}), "takes a comment"),
        (
            json!({"text": "?", "choices": choices, "default": "maybe", "deadline": "1h"}),
            "none of the choices",
        ),
        (
            json!({"text": "?", "choices": choices, "default": "yes"}),
            "set deadline",
        ),
        (
            json!({"text": "?", "choices": choices, "comment": "sometimes"}),
            "optional or required",
        ),
    ] {
        let error = fixture.error(&ctx, "ask.host", args).await;
        assert!(error.contains(expected), "{error}");
    }
    assert!(fixture.executor.inbox.asked.lock().unwrap().is_empty());
    // An open question with a comment is fine.
    let open = fixture
        .execute(
            &ctx,
            "ask.host",
            json!({"text": "Why?", "comment": "required"}),
        )
        .await;
    assert!(matches!(open, Executed::Wait { .. }));
}

#[tokio::test]
async fn a_notice_goes_to_the_inbox_as_the_run() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    fixture
        .value(
            &ctx,
            "notify.host",
            json!({"text": "Deployed", "about": null}),
        )
        .await;
    let notices = fixture.executor.inbox.notices.lock().unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(
        (notices[0].text.as_str(), &notices[0].sender),
        ("Deployed", &ctx.actor)
    );
}
