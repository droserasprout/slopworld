//! Card times: `created_ms` is set once when a card is added; `updated_ms` follows what
//! a person sees change.
use super::tests::{board_with_cards, edit};
use super::*;
use wire::BoardEdit;

/// `(created_ms, updated_ms)` of a card.
fn times(tx: &Transaction<'_>, key: &str) -> (i64, i64) {
    tx.query_row(
        "SELECT created_ms,updated_ms FROM cards WHERE public_key=?",
        [key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

/// Wind the card's update time back to 1, so the next edit shows whether it moved.
fn rewind(tx: &Transaction<'_>, key: &str) {
    tx.execute("UPDATE cards SET updated_ms=1 WHERE public_key=?", [key])
        .unwrap();
}

#[test]
fn a_new_card_carries_both_times_in_reads() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One"]);
    let (created, updated) = times(&tx, "SW-1");
    assert!(created > 1_700_000_000_000);
    assert!(updated >= created);
    let card = &snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0];
    assert_eq!((card.created_ms, card.updated_ms), (created, updated));
}

#[test]
fn edits_comments_and_checklist_changes_update_the_card() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One"]);
    let created = times(&tx, "SW-1").0;
    for change in [
        edit("title", "SW-1", "Renamed"),
        edit("comment", "SW-1", "note"),
        edit("add-check", "SW-1", "step"),
        edit("label", "SW-1", "bug"),
    ] {
        rewind(&tx, "SW-1");
        edits::apply(&tx, &change, "host").unwrap();
        let (kept, updated) = times(&tx, "SW-1");
        assert_eq!(kept, created, "{} kept the creation time", change.action);
        assert!(updated > 1, "{} updated the card", change.action);
    }
}

#[test]
fn reorders_key_changes_and_unchanged_saves_are_not_updates() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two"]);
    let column = snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone();
    rewind(&tx, "SW-2");
    let reorder = BoardEdit {
        column,
        before: tx
            .query_row("SELECT id FROM cards WHERE public_key='SW-1'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
        ..edit("move-card", "SW-2", "")
    };
    edits::apply(&tx, &reorder, "host").unwrap();
    edits::apply(&tx, &edit("title", "SW-2", "Two"), "host").unwrap();
    edits::apply(&tx, &edit("set-prefix", "", "NEW"), "host").unwrap();
    assert_eq!(times(&tx, "NEW-2").1, 1);
}
