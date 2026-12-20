//! Flow write tokens: a retried edit applies once and answers what the first attempt made.
use super::*;
use wire::BoardEdit;

async fn board(store: &Store, projects: &[(String, String)]) -> wire::ProjectBoard {
    let enable = BoardEdit {
        board: "root".into(),
        text: "Root".into(),
        action: "enable-board".into(),
        ..Default::default()
    };
    store
        .run(projects.to_vec(), Some((enable, "host".into())))
        .await
        .unwrap();
    store
        .run(projects.to_vec(), None)
        .await
        .unwrap()
        .boards
        .remove(0)
}

#[tokio::test]
async fn a_retried_token_neither_creates_nor_comments_twice() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("boards.sqlite3"));
    let projects = vec![("root".to_owned(), "Root".to_owned())];
    let board = board(&store, &projects).await;
    let add = BoardEdit {
        board: board.id.clone(),
        column: board.columns[0].id.clone(),
        action: "add-card".into(),
        text: "Deliver".into(),
        ..Default::default()
    };
    let first = store
        .run_once(
            projects.clone(),
            add.clone(),
            "flow:d#1".into(),
            "1:4:0".into(),
        )
        .await
        .unwrap();
    let retry = store
        .run_once(projects.clone(), add, "flow:d#1".into(), "1:4:0".into())
        .await
        .unwrap();
    assert!(!first.created.is_empty());
    assert_eq!(retry.created, first.created);

    let comment = BoardEdit {
        board: board.id.clone(),
        card: first.created.clone(),
        action: "comment".into(),
        text: "Started".into(),
        ..Default::default()
    };
    for _ in 0..2 {
        store
            .run_once(
                projects.clone(),
                comment.clone(),
                "flow:d#1".into(),
                "1:5:0".into(),
            )
            .await
            .unwrap();
    }
    // Another token is another write.
    store
        .run_once(projects.clone(), comment, "flow:d#1".into(), "1:6:0".into())
        .await
        .unwrap();
    let catalog = store.run(projects, None).await.unwrap();
    let cards: Vec<_> = catalog.boards[0]
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .collect();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].comments.len(), 2);
}

#[tokio::test]
async fn a_refused_edit_records_no_token_so_its_retry_applies() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("boards.sqlite3"));
    let projects = vec![("root".to_owned(), "Root".to_owned())];
    let board = board(&store, &projects).await;
    let mut add = BoardEdit {
        board: board.id.clone(),
        column: board.columns[0].id.clone(),
        action: "add-card".into(),
        ..Default::default()
    };
    // No title: refused, and the token stays free.
    assert!(
        store
            .run_once(
                projects.clone(),
                add.clone(),
                "flow:d#1".into(),
                "1:1:0".into()
            )
            .await
            .is_err()
    );
    add.text = "Deliver".into();
    let created = store
        .run_once(projects, add, "flow:d#1".into(), "1:1:0".into())
        .await
        .unwrap()
        .created;
    assert!(!created.is_empty());
}
