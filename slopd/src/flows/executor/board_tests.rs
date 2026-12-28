//! `card.*` as a run: values, edits by role or name, the write tokens of retried calls,
//! board permissions, and card-column waits.
use serde_json::json;

use crate::config::BoardAccess;
use crate::flows::exec::{Checked, Executed};
use crate::flows::executor::tests::{Fixture, ready};
use crate::flows::store::WaitSpec;

#[tokio::test]
async fn a_card_is_created_and_updated_as_the_run_by_role_or_name() {
    let fixture = Fixture::new(&[]).await;
    let mut ctx = fixture.ctx();
    let card = fixture
        .value(
            &ctx,
            "card.create",
            json!({"title": "Deliver", "column": "ready", "labels": ["flow"],
                   "assignee": "agent", "description": "Ship it"}),
        )
        .await;
    assert_eq!(card["$type"], "Card");
    assert_eq!(card["column"], "ready");
    assert_eq!(card["column_name"], "TODO");
    assert_eq!(card["assignee"], "agent");
    assert_eq!(card["labels"], json!(["flow"]));
    assert_eq!(card["project"], super::super::tests::PROJECT);

    ctx.index = 2;
    let updated = fixture
        .value(
            &ctx,
            "card.update",
            json!({"cards": [{"$ref": "card", "id": card["id"], "key": card["key"]}],
                   "column": "in progress", "assignee": "host", "labels": ["urgent"],
                   "comment": "Started by the flow"}),
        )
        .await;
    assert_eq!(updated[0]["column"], "in_progress");
    assert_eq!(updated[0]["assignee"], "host");
    assert_eq!(updated[0]["labels"], json!(["flow", "urgent"]));

    // The comment carries the run's label as its author.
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
    let comments: Vec<_> = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .flat_map(|card| &card.comments)
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].author, "flow:deliver#r1");
}

#[tokio::test]
async fn a_retried_call_applies_its_edits_once_and_the_next_call_applies_again() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Retry", "backlog").await;
    let mut ctx = fixture.ctx();
    let comment = json!({"cards": card.key, "text": "Checks failed"});
    // Each call retried as the engine retries a repeatable call after a crash.
    for _ in 0..2 {
        ctx.index = 5;
        fixture.value(&ctx, "card.comment", comment.clone()).await;
        ctx.index = 6;
        fixture
            .value(
                &ctx,
                "card.update",
                json!({"cards": card.key, "comment": "x"}),
            )
            .await;
    }
    ctx.index = 7;
    fixture.value(&ctx, "card.comment", comment).await;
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
    let texts: Vec<&str> = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .flat_map(|card| &card.comments)
        .map(|comment| comment.text.as_str())
        .collect();
    // Calls 5 and 6 once each, then call 7.
    assert_eq!(texts, ["Checks failed", "x", "Checks failed"]);
}

#[tokio::test]
async fn board_permissions_bound_reads_and_writes() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Guarded", "backlog").await;
    let mut ctx = fixture.ctx();
    ctx.permissions.board_access = BoardAccess::Read;
    assert_eq!(
        fixture
            .value(&ctx, "card.get", json!({"key": card.key}))
            .await["title"],
        "Guarded"
    );
    let refused = fixture
        .error(
            &ctx,
            "card.comment",
            json!({"cards": card.key, "text": "no"}),
        )
        .await;
    assert!(refused.contains("board_access: write"), "{refused}");
}

#[tokio::test]
async fn unknown_cards_and_columns_are_errors_that_change_nothing() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Known", "backlog").await;
    let ctx = fixture.ctx();
    let unknown = fixture
        .error(
            &ctx,
            "card.update",
            json!({"cards": [card.key, "SW-404"], "column": "done"}),
        )
        .await;
    assert!(unknown.contains("no card SW-404"), "{unknown}");
    let column = fixture
        .error(
            &ctx,
            "card.update",
            json!({"cards": card.key, "column": "Nowhere"}),
        )
        .await;
    assert!(column.contains("no column Nowhere"), "{column}");
    let after = fixture
        .value(&ctx, "card.get", json!({"key": card.key}))
        .await;
    assert_eq!(after["column"], "backlog");
}

#[tokio::test]
async fn a_card_column_wait_is_satisfied_at_once_or_once_the_card_moves() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Waited", "review").await;
    let ctx = fixture.ctx();
    let at_once = fixture
        .value(
            &ctx,
            "card.wait_column",
            json!({"cards": card.key, "column": "Review"}),
        )
        .await;
    assert_eq!(at_once["key"], card.key);

    let args = json!({"cards": card.key, "column": "done", "timeout": "1h"});
    let Executed::Wait {
        spec, deadline_ms, ..
    } = fixture
        .execute(&ctx, "card.wait_column", args.clone())
        .await
    else {
        panic!("expected a wait");
    };
    assert_eq!(
        spec,
        WaitSpec::CardColumn {
            cards: vec![card.id.clone()],
            column: "done".into(),
            keys: vec![card.key.clone()],
        }
    );
    assert_eq!(deadline_ms, Some(ctx.now_ms + 3_600_000));
    assert_eq!(
        fixture
            .check(&ctx, "card.wait_column", args.clone(), &spec)
            .await,
        Checked::Pending
    );
    let mut mover = fixture.ctx();
    mover.index = 3;
    fixture
        .value(
            &mover,
            "card.update",
            json!({"cards": card.key, "column": "done"}),
        )
        .await;
    let moved = ready(fixture.check(&ctx, "card.wait_column", args, &spec).await);
    assert_eq!(moved["column"], "done");
}

#[tokio::test]
async fn a_card_named_twice_is_edited_once() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Twice", "backlog").await;
    let ctx = fixture.ctx();
    // By key and by ID: the same card.
    let updated = fixture
        .value(
            &ctx,
            "card.update",
            json!({"cards": [card.key, card.id, card.key], "comment": "once"}),
        )
        .await;
    assert_eq!(updated.as_array().unwrap().len(), 1, "{updated}");
    assert_eq!(updated[0]["id"], card.id);
    let projects = vec![(super::super::tests::PROJECT.into(), "repo".into())];
    let boards = &fixture.app.services.boards;
    let catalog = boards.run(projects, None).await.unwrap();
    let comments = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .flat_map(|card| &card.comments)
        .count();
    assert_eq!(comments, 1);
}

/// The done role sits on "Released", right of a column that is only named "Done".
#[tokio::test]
async fn a_role_means_its_holder_and_not_a_column_named_like_it() {
    let fixture = Fixture::new(&[]).await;
    let project = super::super::tests::PROJECT;
    let edit = async |edit: crate::shared::wire::BoardEdit| {
        fixture
            .app
            .services
            .boards
            .run(
                vec![(project.into(), "repo".into())],
                Some((edit, "host".into())),
            )
            .await
            .unwrap()
            .boards
            .remove(0)
    };
    let board = edit(crate::shared::wire::BoardEdit {
        action: "add-column".into(),
        board: project.into(),
        text: "Released".into(),
        ..Default::default()
    })
    .await;
    let id = |name: &str| {
        let column = board.columns.iter().find(|column| column.name == name);
        column.unwrap().id.clone()
    };
    for (column, role) in [("Done", ""), ("Released", "done")] {
        edit(crate::shared::wire::BoardEdit {
            action: "set-column-role".into(),
            board: project.into(),
            column: id(column),
            text: role.into(),
            ..Default::default()
        })
        .await;
    }

    let created = fixture.card("Created", "done").await;
    assert_eq!(created.column_name, "Released");
    let mut ctx = fixture.ctx();
    let moved = async |ctx: &crate::flows::exec::RunContext, column: &str| {
        let args = json!({"cards": created.key, "column": column});
        fixture.value(ctx, "card.update", args).await[0]["column_name"].clone()
    };
    // Written as the column's name and not as the role, it is the column's name.
    ctx.index = 2;
    assert_eq!(moved(&ctx, "Done").await, "Done");
    let args = json!({"cards": created.key, "column": "done"});
    let waiting = fixture
        .execute(&ctx, "card.wait_column", args.clone())
        .await;
    assert!(matches!(waiting, Executed::Wait { .. }), "{waiting:?}");
    ctx.index = 3;
    assert_eq!(moved(&ctx, "done").await, "Released");
    let there = fixture.value(&ctx, "card.wait_column", args).await;
    assert_eq!(there["column_name"], "Released");
}
