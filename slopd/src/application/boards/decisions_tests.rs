//! Decision references resolve on the decision's own board, and an answer leaves one
//! activity row per live card, skipping cards that are gone.
use super::super::*;
use super::{DecisionActivity, DecisionCard};
use wire::BoardEdit;

async fn board_with_card(store: &Store, projects: &[(String, String)]) -> wire::BoardCard {
    for (id, name) in projects {
        let enable = BoardEdit {
            board: id.clone(),
            text: name.clone(),
            action: "enable-board".into(),
            ..Default::default()
        };
        store
            .run(projects.to_vec(), Some((enable, "host".into())))
            .await
            .unwrap();
    }
    let catalog = store.run(projects.to_vec(), None).await.unwrap();
    let add = BoardEdit {
        action: "add-card".into(),
        board: "p1".into(),
        column: catalog.boards[0].columns[0].id.clone(),
        text: "Ship it".into(),
        ..Default::default()
    };
    let catalog = store
        .run(projects.to_vec(), Some((add, "host".into())))
        .await
        .unwrap();
    catalog.boards[0].columns[0].cards[0].clone()
}

#[tokio::test]
async fn references_resolve_on_the_decisions_board_and_answers_record_activity() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("boards.sqlite3"));
    let projects = vec![("p1".to_owned(), "One".to_owned())];
    let card = board_with_card(&store, &projects).await;

    let found = store
        .decision_cards(
            projects.clone(),
            "p1".into(),
            vec![card.key.clone(), "XX-9".into()],
        )
        .await
        .unwrap();
    assert_eq!(
        found,
        vec![
            Some(DecisionCard {
                id: card.id.clone(),
                key: card.key.clone(),
                title: "Ship it".into(),
            }),
            None,
        ]
    );
    // Another project's board does not resolve the key.
    let elsewhere = store
        .decision_cards(projects.clone(), "p2".into(), vec![card.key.clone()])
        .await
        .unwrap();
    assert_eq!(elsewhere, vec![None]);

    let answer = |decision: &str, cards: Vec<String>| DecisionActivity {
        decision: decision.into(),
        board: "p1".into(),
        cards,
        author: "host".into(),
        text: "Answered “Deploy?”: Land".into(),
        at_ms: 1_700_000_000_123,
    };
    // The same card twice, by key and by ID, and a missing one: one row.
    let written = store
        .record_decisions(
            projects.clone(),
            vec![answer(
                "d1",
                vec![
                    card.key.clone(),
                    card.id.clone(),
                    card.key.clone(),
                    "XX-9".into(),
                ],
            )],
        )
        .await
        .unwrap();
    assert_eq!(written, 1);
    // A replay of the same answer writes nothing; another decision writes its own.
    let replayed = store
        .record_decisions(
            projects.clone(),
            vec![
                answer("d1", vec![card.key.clone()]),
                answer("d2", vec![card.key.clone()]),
            ],
        )
        .await
        .unwrap();
    assert_eq!(replayed, 1);
    let catalog = store
        .read(
            projects,
            Read {
                cards: vec![card.key.clone()],
                ..Read::default()
            },
        )
        .await
        .unwrap();
    let activity = &catalog.boards[0].columns[0].cards[0].activity;
    let answers = activity
        .iter()
        .filter(|entry| entry.text == "Answered “Deploy?”: Land")
        .count();
    assert_eq!(answers, 2, "one row per decision on the card");
    let last = activity.last().unwrap();
    assert_eq!(last.author, "host");
    assert_eq!(last.text, "Answered “Deploy?”: Land");
    // Dated when the answer took effect, not when it was written.
    assert_eq!(last.timestamp_ms, 1_700_000_000_123);
}
