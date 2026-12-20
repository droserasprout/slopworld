//! Decision references resolve on the decision's own board, and an answer leaves one
//! activity row per live card, skipping cards that are gone.
use super::super::*;
use super::DecisionCard;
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

    let written = store
        .record_decision(
            projects.clone(),
            "p1".into(),
            vec![card.key.clone(), "XX-9".into()],
            "host".into(),
            "Answered “Deploy?”: Land".into(),
        )
        .await
        .unwrap();
    assert_eq!(written, 1);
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
    let last = activity.last().unwrap();
    assert_eq!(last.author, "host");
    assert_eq!(last.text, "Answered “Deploy?”: Land");
}
