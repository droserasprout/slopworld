//! Archiving cards: they leave the board's reads, keep their discussion, refuse edits
//! until restored, and outlive their column.
use super::*;
use snapshot::Filter;
use wire::BoardEdit;

fn board_with_cards<'a>(db: &'a mut Connection, titles: &[&str]) -> Transaction<'a> {
    db.execute_batch(include_str!("schema.sql")).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "SW").unwrap();
    let column = snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone();
    for title in titles {
        let add = BoardEdit {
            board: "root".into(),
            column: column.clone(),
            action: "add-card".into(),
            text: (*title).into(),
            ..Default::default()
        };
        edits::apply(&tx, &add, "host").unwrap();
    }
    tx
}

fn card_edit(action: &str, card: &str) -> BoardEdit {
    BoardEdit {
        board: "root".into(),
        action: action.into(),
        card: card.into(),
        ..Default::default()
    }
}

fn with_archive(tx: &Transaction<'_>) -> wire::ProjectBoard {
    let filter = Filter {
        archived: true,
        ..Default::default()
    };
    snapshot::read_filtered(tx, filter)
        .unwrap()
        .boards
        .remove(0)
}

fn keys(cards: &[wire::BoardCard]) -> Vec<&str> {
    cards.iter().map(|card| card.key.as_str()).collect()
}

#[test]
fn archived_cards_leave_the_board_and_come_back_at_the_end_of_their_column() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two", "Three"]);
    let comment = BoardEdit {
        text: "kept".into(),
        ..card_edit("comment", "SW-1")
    };
    edits::apply(&tx, &comment, "host").unwrap();
    edits::apply(&tx, &card_edit("archive-card", "SW-1"), "agent").unwrap();
    // A repeat is refused rather than stamped again.
    edits::apply(&tx, &card_edit("archive-card", "SW-1"), "agent").unwrap_err();

    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    assert_eq!(keys(&board.columns[0].cards), ["SW-2", "SW-3"]);
    assert!(board.columns[0].archived_cards.is_empty());

    let board = with_archive(&tx);
    assert_eq!(keys(&board.columns[0].cards), ["SW-2", "SW-3"]);
    let archived = &board.columns[0].archived_cards[0];
    assert_eq!(archived.key, "SW-1");
    assert!(archived.archived_ms > 0);
    assert_eq!(archived.comments[0].text, "kept");
    assert_eq!(
        archived.activity.last().unwrap().text,
        format!("Archived from {}", board.columns[0].name)
    );

    edits::apply(&tx, &card_edit("restore-card", "SW-1"), "host").unwrap();
    edits::apply(&tx, &card_edit("restore-card", "SW-1"), "host").unwrap_err();
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let column = &board.columns[0];
    assert_eq!(keys(&column.cards), ["SW-2", "SW-3", "SW-1"]);
    assert_eq!(column.cards[2].archived_ms, 0);
    assert_eq!(
        column.cards[2].activity.last().unwrap().text,
        format!("Restored to {}", column.name)
    );
}

#[test]
fn archived_cards_refuse_edits_but_can_be_deleted() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two"]);
    edits::apply(&tx, &card_edit("archive-card", "SW-1"), "host").unwrap();
    for action in ["comment", "title", "priority", "archive-card"] {
        let edit = BoardEdit {
            text: "x".into(),
            ..card_edit(action, "SW-1")
        };
        edits::apply(&tx, &edit, "host").unwrap_err();
    }
    let column = snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone();
    let moved = BoardEdit {
        column: column.clone(),
        ..card_edit("move-card", "SW-1")
    };
    edits::apply(&tx, &moved, "host").unwrap_err();
    // Nothing lands before a card that is not on the board.
    let before = BoardEdit {
        column,
        before: "SW-1".into(),
        ..card_edit("move-card", "SW-2")
    };
    edits::apply(&tx, &before, "host").unwrap_err();
    edits::apply(&tx, &card_edit("remove-card", "SW-1"), "host").unwrap();
    assert!(with_archive(&tx).columns[0].archived_cards.is_empty());
}

#[test]
fn a_column_archives_at_once_and_restores_card_by_card_anywhere() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two", "Three"]);
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let (first, second) = (board.columns[0].id.clone(), board.columns[1].id.clone());
    edits::apply(&tx, &card_edit("archive-card", "SW-2"), "host").unwrap();
    let column = BoardEdit {
        board: "root".into(),
        action: "archive-column".into(),
        column: first,
        ..Default::default()
    };
    edits::apply(&tx, &column, "host").unwrap();
    edits::apply(&tx, &column, "host").unwrap();

    let board = with_archive(&tx);
    assert!(board.columns[0].cards.is_empty());
    assert_eq!(board.columns[0].archived_cards.len(), 3);
    let archived_once = |key: &str| {
        let card = board.columns[0]
            .archived_cards
            .iter()
            .find(|card| card.key == key)
            .unwrap();
        card.activity
            .iter()
            .filter(|entry| entry.text.starts_with("Archived"))
            .count()
    };
    assert_eq!(archived_once("SW-2"), 1);
    assert_eq!(archived_once("SW-3"), 1);

    let elsewhere = BoardEdit {
        column: second,
        ..card_edit("restore-card", "SW-3")
    };
    edits::apply(&tx, &elsewhere, "host").unwrap();
    assert_eq!(keys(&with_archive(&tx).columns[1].cards), ["SW-3"]);
}

#[test]
fn archived_cards_move_to_the_first_other_column_when_theirs_is_removed() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One"]);
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let doomed = board.columns[0].id.clone();
    let remove = |column: &str| BoardEdit {
        board: "root".into(),
        action: "remove-column".into(),
        column: column.into(),
        ..Default::default()
    };
    edits::apply(&tx, &remove(&doomed), "host").unwrap_err();
    edits::apply(&tx, &card_edit("archive-card", "SW-1"), "host").unwrap();
    edits::apply(&tx, &remove(&doomed), "host").unwrap();
    let board = with_archive(&tx);
    assert_eq!(keys(&board.columns[0].archived_cards), ["SW-1"]);

    // The last column keeps its archived cards rather than lose them.
    for column in &board.columns[1..] {
        edits::apply(&tx, &remove(&column.id), "host").unwrap();
    }
    let last = with_archive(&tx).columns[0].id.clone();
    edits::apply(&tx, &remove(&last), "host").unwrap_err();
}

#[test]
fn a_task_read_shows_archived_links_only_when_asked() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One"]);
    let link = BoardEdit {
        kind: "task".into(),
        text: "t1".into(),
        ..card_edit("link", "SW-1")
    };
    edits::apply(&tx, &link, "host").unwrap();
    edits::apply(&tx, &card_edit("archive-card", "SW-1"), "host").unwrap();
    let read = |archived| {
        snapshot::read_filtered(
            &tx,
            Filter {
                task: Some("t1"),
                archived,
            },
        )
        .unwrap()
    };
    assert!(read(false).boards.is_empty());
    assert_eq!(
        keys(&read(true).boards[0].columns[0].archived_cards),
        ["SW-1"]
    );
}

#[test]
fn a_version_three_store_gains_the_archive_column() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite3");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE cards (id TEXT PRIMARY KEY NOT NULL, public_key TEXT NOT NULL UNIQUE,
                 col TEXT NOT NULL, position INTEGER NOT NULL, title TEXT NOT NULL,
                 description TEXT NOT NULL DEFAULT '', assignee TEXT NOT NULL DEFAULT '',
                 priority TEXT NOT NULL DEFAULT '');
             INSERT INTO cards(id,public_key,col,position,title) VALUES('c','SW-1','x',0,'Old');
             PRAGMA user_version=3;",
        )
        .unwrap();
    }
    let db = open(&path).unwrap();
    let archived: i64 = db
        .query_row("SELECT archived_ms FROM cards WHERE id='c'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(archived, 0);
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 4);
}
