//! The board outbox: each card action writes its typed event in the edit's transaction,
//! no-op repeats and refused edits write none, payloads carry no card text, and the
//! outbox reads, resumes after a reopen and keeps retention through `BoardOutbox`.
use super::tests::edit;
use super::*;
use crate::application::flow_events::outbox::{BOARD_TABLE, read_after};
use crate::flows::events::{Actor, CardRef, Cause, EventKind, EventSource, Outbox, WorkspaceEvent};
use wire::BoardEdit;

/// A board `root` with prefix SW, its default columns, and card SW-1 in Backlog.
fn board(db: &mut Connection) -> (Transaction<'_>, Vec<String>) {
    create_tables(db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "SW").unwrap();
    let columns = snapshot::read(&tx).unwrap().boards[0]
        .columns
        .iter()
        .map(|column| column.id.clone())
        .collect();
    (tx, columns)
}

fn add(tx: &Transaction<'_>, column: &str, title: &str) -> String {
    let add = BoardEdit {
        column: column.into(),
        ..edit("add-card", "", title)
    };
    edits::apply(tx, &add, "host").unwrap().unwrap()
}

fn events(tx: &Transaction<'_>) -> Vec<WorkspaceEvent> {
    read_after(tx, BOARD_TABLE, Outbox::Board, 0, 1000).unwrap()
}

/// The events written since `after`, as kinds.
fn kinds_after(tx: &Transaction<'_>, after: usize) -> Vec<EventKind> {
    events(tx).into_iter().skip(after).map(|e| e.kind).collect()
}

fn card(tx: &Transaction<'_>, id: &str) -> CardRef {
    let key = tx
        .query_row("SELECT public_key FROM cards WHERE id=?", [id], |r| {
            r.get(0)
        })
        .unwrap();
    CardRef {
        id: id.into(),
        key,
        board: "root".into(),
    }
}

/// Applies `action` to SW-1 and asserts the events it wrote.
fn expect(tx: &Transaction<'_>, edit: &BoardEdit, expected: &[EventKind]) {
    let seen = events(tx).len();
    edits::apply(tx, edit, "host").unwrap();
    assert_eq!(kinds_after(tx, seen), expected, "{edit:?}");
}

/// A board with SW-1 in Backlog: its columns and card reference.
fn with_card(db: &mut Connection) -> (Transaction<'_>, Vec<String>, CardRef) {
    let (tx, columns) = board(db);
    let id = add(&tx, &columns[0], "Secret plan");
    let one = card(&tx, &id);
    (tx, columns, one)
}

#[test]
fn adding_a_card_names_it_and_its_column_with_role() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns, one) = with_card(&mut db);
    let created = events(&tx);
    assert_eq!(created.len(), 1);
    let EventKind::CardCreated { card: c, column } = &created[0].kind else {
        panic!("{created:?}");
    };
    assert_eq!(*c, one);
    assert_eq!(
        (
            column.id.as_str(),
            column.name.as_str(),
            column.role.as_deref()
        ),
        (columns[0].as_str(), "Backlog", Some("backlog"))
    );
    assert_eq!(created[0].project, "root");
    assert_eq!(created[0].actor, Actor::Host);
    assert_eq!(created[0].cause, None);
}

#[test]
fn a_column_named_like_a_role_another_holds_says_so_in_its_events() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns) = board(&mut db);
    let done = columns.last().unwrap();
    let role = |column: &str, role: &str| {
        let set = BoardEdit {
            column: column.into(),
            ..edit("set-column-role", "", role)
        };
        edits::apply(&tx, &set, "host").unwrap();
    };
    let shadowed = |title: &str| {
        add(&tx, done, title);
        match events(&tx).pop().unwrap().kind {
            EventKind::CardCreated { column, .. } => (column.name, column.role, column.shadowed),
            other => panic!("{other:?}"),
        }
    };
    let role_of = |name: &str| Some(name.to_owned());
    assert_eq!(shadowed("a"), ("Done".into(), role_of("done"), None));
    role(done, "");
    assert_eq!(shadowed("b"), ("Done".into(), None, None));
    role(&columns[0], "");
    role(&columns[0], "done");
    assert_eq!(shadowed("c"), ("Done".into(), None, role_of("done")));
}

#[test]
fn field_edits_write_updated_assigned_and_labeled_and_repeats_write_none() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, _, one) = with_card(&mut db);
    let updated = |field: &str| {
        vec![EventKind::CardUpdated {
            card: one.clone(),
            fields: vec![field.into()],
        }]
    };
    let assigned = |to: Option<&str>| {
        vec![EventKind::CardAssigned {
            card: one.clone(),
            to: to.map(str::to_owned),
        }]
    };
    let labeled = |added: &[&str], removed: &[&str]| {
        vec![EventKind::CardLabeled {
            card: one.clone(),
            added: added.iter().map(|l| (*l).to_owned()).collect(),
            removed: removed.iter().map(|l| (*l).to_owned()).collect(),
        }]
    };
    for (action, text, expected) in [
        ("title", "Renamed plan", updated("title")),
        ("title", "Renamed plan", vec![]),
        ("describe", "Body text", updated("description")),
        ("describe", "Body text", vec![]),
        ("priority", "high", updated("priority")),
        ("priority", "high", vec![]),
        ("assign", "worker", assigned(Some("worker"))),
        ("assign", "worker", vec![]),
        ("assign", "", assigned(None)),
        ("label", "daemon", labeled(&["daemon"], &[])),
        ("label", "daemon", vec![]),
        ("unlabel", "daemon", labeled(&[], &["daemon"])),
        ("unlabel", "daemon", vec![]),
        // Labels match without regard to case; removal reports the stored spelling.
        ("label", "Bug", labeled(&["Bug"], &[])),
        ("label", "bug", vec![]),
        ("unlabel", "bug", labeled(&[], &["Bug"])),
        ("unlabel", "BUG", vec![]),
    ] {
        expect(&tx, &edit(action, "SW-1", text), &expected);
    }
    assert_no_card_text(&tx);
}

#[test]
fn checklist_toggles_and_comments_write_their_entry_ids() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, _, one) = with_card(&mut db);
    expect(&tx, &edit("add-check", "SW-1", "Write tests"), &[]);
    let item: i64 = tx
        .query_row("SELECT sequence FROM checklist_items", [], |r| r.get(0))
        .unwrap();
    let checked = |done: bool| {
        vec![EventKind::CardChecked {
            card: one.clone(),
            item,
            done,
        }]
    };
    for (action, expected) in [
        ("check", checked(true)),
        ("check", vec![]),
        ("uncheck", checked(false)),
        ("uncheck", vec![]),
    ] {
        let toggle = BoardEdit {
            entry_id: item,
            ..edit(action, "SW-1", "")
        };
        expect(&tx, &toggle, &expected);
    }
    let seen = events(&tx).len();
    edits::apply(&tx, &edit("comment", "SW-1", "Looks good"), "host").unwrap();
    let comment: i64 = tx
        .query_row("SELECT sequence FROM comments", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        kinds_after(&tx, seen),
        [EventKind::CardCommented { card: one, comment }]
    );
    assert_no_card_text(&tx);
}

#[test]
fn links_name_their_stored_target_and_moves_their_columns() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns, one) = with_card(&mut db);
    // A card link stores the card's ID.
    let other = add(&tx, &columns[0], "Other");
    let linked = |added: bool| {
        [EventKind::CardLinked {
            card: one.clone(),
            link_kind: "card".into(),
            target: other.clone(),
            added,
        }]
    };
    let link = |action: &str| BoardEdit {
        kind: "card".into(),
        ..edit(action, "SW-1", "SW-2")
    };
    expect(&tx, &link("link"), &linked(true));
    expect(&tx, &link("link"), &[]);
    expect(&tx, &link("unlink"), &linked(false));

    // A move names both columns with their roles; a reorder in place is no move.
    let moved = BoardEdit {
        column: columns[3].clone(),
        ..edit("move-card", "SW-1", "")
    };
    let seen = events(&tx).len();
    edits::apply(&tx, &moved, "host").unwrap();
    edits::apply(&tx, &moved, "host").unwrap();
    let kinds = kinds_after(&tx, seen);
    let [EventKind::CardMoved { card: c, from, to }] = kinds.as_slice() else {
        panic!("{kinds:?}");
    };
    assert_eq!(*c, one);
    assert_eq!(from.role.as_deref(), Some("backlog"));
    assert_eq!(
        (to.name.as_str(), to.role.as_deref()),
        ("Review", Some("review"))
    );
    assert!(to.matches("review"));
}

#[test]
fn archiving_restoring_and_removing_a_card_write_their_events_in_order() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, _, one) = with_card(&mut db);
    let archived = |restored: bool| {
        [EventKind::CardArchived {
            card: one.clone(),
            restored,
        }]
    };
    expect(&tx, &edit("archive-card", "SW-1", ""), &archived(false));
    expect(&tx, &edit("restore-card", "SW-1", ""), &archived(true));
    // The removed card is named as it was, though its row is gone.
    expect(
        &tx,
        &edit("remove-card", "SW-1", ""),
        &[EventKind::CardRemoved { card: one }],
    );
    let sequences: Vec<i64> = events(&tx).iter().map(|e| e.seq).collect();
    assert_eq!(sequences.len(), 4);
    assert!(sequences.windows(2).all(|w| w[0] < w[1]), "{sequences:?}");
}

/// Payloads carry identities and small values, never card text.
fn assert_no_card_text(tx: &Transaction<'_>) {
    for event in events(tx) {
        let payload = serde_json::to_string(&event.kind).unwrap();
        for text in [
            "Secret plan",
            "Renamed plan",
            "Body text",
            "Looks good",
            "Write tests",
        ] {
            assert!(!payload.contains(text), "{payload}");
        }
    }
}

#[test]
fn a_rolled_back_transaction_takes_its_events_with_it() {
    let mut db = Connection::open_in_memory().unwrap();
    {
        let (tx, columns) = board(&mut db);
        add(&tx, &columns[0], "Card");
        assert_eq!(events(&tx).len(), 1);
        tx.commit().unwrap();
    }
    let tx = db.transaction().unwrap();
    edits::apply(&tx, &edit("title", "SW-1", "Renamed"), "host").unwrap();
    assert_eq!(events(&tx).len(), 2);
    tx.rollback().unwrap();
    let tx = db.transaction().unwrap();
    assert_eq!(events(&tx).len(), 1);
}

#[test]
fn archiving_a_column_writes_an_event_per_live_card() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns) = board(&mut db);
    let first = add(&tx, &columns[1], "One");
    let second = add(&tx, &columns[1], "Two");
    let third = add(&tx, &columns[1], "Three");
    edits::apply(&tx, &edit("archive-card", &third, ""), "host").unwrap();
    let seen = events(&tx).len();
    let column = BoardEdit {
        column: columns[1].clone(),
        ..edit("archive-column", "", "")
    };
    edits::apply(&tx, &column, "host").unwrap();
    edits::apply(&tx, &column, "host").unwrap();
    assert_eq!(
        kinds_after(&tx, seen),
        [first, second].map(|id| EventKind::CardArchived {
            card: card(&tx, &id),
            restored: false,
        })
    );
}

#[test]
fn a_new_cards_details_are_part_of_its_created_event() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns) = board(&mut db);
    let add = BoardEdit {
        column: columns[0].clone(),
        description: "Details".into(),
        assignee: "worker".into(),
        labels: vec!["daemon".into()],
        priority: "high".into(),
        ..edit("add-card", "", "Card")
    };
    edits::apply(&tx, &add, "host").unwrap();
    let kinds = kinds_after(&tx, 0);
    assert!(
        matches!(kinds.as_slice(), [EventKind::CardCreated { .. }]),
        "{kinds:?}"
    );
}

#[test]
fn events_record_the_editors_actor_and_a_runs_cause() {
    let mut db = Connection::open_in_memory().unwrap();
    let (tx, columns) = board(&mut db);
    add(&tx, &columns[0], "Card");
    let agent = Actor::Agent {
        id: "0123456789abcdef".into(),
        name: "worker".into(),
    };
    edits::apply(
        &tx,
        &edit("comment", "SW-1", "From an agent"),
        Editor::new(agent.clone(), Vec::new()),
    )
    .unwrap();
    edits::apply(&tx, &edit("title", "SW-1", "By a flow"), "flow:deliver#r7").unwrap();
    edits::apply(&tx, &edit("title", "SW-1", "By the daemon"), "slopd").unwrap();
    let recorded: Vec<_> = events(&tx)
        .into_iter()
        .skip(1)
        .map(|e| (e.actor, e.cause))
        .collect();
    assert_eq!(
        recorded,
        [
            (agent, None),
            (
                Actor::Run {
                    flow: "deliver".into(),
                    run: "r7".into()
                },
                Some(Cause {
                    flow: "deliver".into(),
                    run: "r7".into()
                })
            ),
            (Actor::Daemon, None),
        ]
    );
    // Activity still shows the author's name.
    let author: String = tx
        .query_row(
            "SELECT author FROM card_activity ORDER BY sequence DESC LIMIT 1 OFFSET 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(author, "flow:deliver#r7");
}

fn projects() -> Vec<(String, String)> {
    vec![("root".into(), "Root".into())]
}

/// A store with board `root` enabled, and its first column.
async fn store(path: &std::path::Path) -> (Store, String) {
    let store = Store::new(path.to_owned());
    let enable = BoardEdit {
        board: "root".into(),
        text: "Root".into(),
        prefix: "SW".into(),
        action: "enable-board".into(),
        ..Default::default()
    };
    let catalog = store
        .run(projects(), Some((enable, "host".into())))
        .await
        .unwrap();
    let column = catalog.boards[0].columns[0].id.clone();
    (store, column)
}

async fn add_through(store: &Store, column: &str, title: &str) -> Result<wire::BoardCatalog> {
    let add = BoardEdit {
        column: column.into(),
        ..edit("add-card", "", title)
    };
    store.run(projects(), Some((add, "host".into()))).await
}

#[tokio::test]
async fn committed_edits_signal_and_refused_edits_roll_their_events_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite3");
    let appended = Arc::new(Notify::new());
    let (store, column) = store(&path).await;
    let store = store.notifying(appended.clone());
    let outbox = store.outbox();
    // Enabling a board is no card change.
    assert!(outbox.read_after(0, 10).unwrap().is_empty());

    add_through(&store, &column, "Kept").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(20), appended.notified())
        .await
        .expect("a commit that wrote events signals");
    assert_eq!(outbox.read_after(0, 10).unwrap().len(), 1);

    // A detail refused after the card's insert and its event fails the whole edit.
    let refused = BoardEdit {
        column: column.clone(),
        labels: vec!["x".repeat(41)],
        ..edit("add-card", "", "Refused")
    };
    store
        .run(projects(), Some((refused, "host".into())))
        .await
        .unwrap_err();
    // So does an edit refused before any write.
    store
        .run(
            projects(),
            Some((edit("title", "SW-9", "Nope"), "host".into())),
        )
        .await
        .unwrap_err();
    // A commit that wrote no event leaves no permit behind.
    store
        .run(
            projects(),
            Some((edit("title", "SW-1", "Kept"), "host".into())),
        )
        .await
        .unwrap();
    let events = outbox.read_after(0, 10).unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    let cards: i64 = store
        .blocking(|db| Ok(db.query_row("SELECT COUNT(*) FROM cards", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(cards, 1);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), appended.notified())
            .await
            .is_err(),
        "no event, no wake"
    );
}

#[tokio::test]
async fn reads_resume_from_a_position_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite3");
    let (store, column) = store(&path).await;
    for title in ["One", "Two", "Three"] {
        add_through(&store, &column, title).await.unwrap();
    }
    let first = store.outbox().read_after(0, 2).unwrap();
    assert_eq!(first.len(), 2);
    let position = first[1].seq;
    drop(store);

    let reopened = Store::new(path.clone());
    let outbox = reopened.outbox();
    let rest = outbox.read_after(position, 10).unwrap();
    assert_eq!(rest.len(), 1);
    assert!(rest[0].seq > position);
    assert_eq!(rest[0].outbox, Outbox::Board);
}

#[tokio::test]
async fn retention_keeps_the_newest_events_and_drops_old_ones() {
    let dir = tempfile::tempdir().unwrap();
    let (store, column) = store(&dir.path().join("boards.sqlite3")).await;
    for title in ["One", "Two", "Three"] {
        add_through(&store, &column, title).await.unwrap();
    }
    let outbox = store.outbox();
    assert_eq!(outbox.cap(2, 0).unwrap(), 1);
    let kept = outbox.read_after(0, 10).unwrap();
    assert_eq!(kept.len(), 2);
    assert_eq!(outbox.cap(10, u64::MAX).unwrap(), 2);
    assert!(outbox.read_after(0, 10).unwrap().is_empty());
    // A dropped sequence is never reissued, so saved positions stay valid.
    add_through(&store, &column, "Four").await.unwrap();
    let after = outbox.read_after(kept[1].seq, 10).unwrap();
    assert_eq!(after.len(), 1);
    assert!(after[0].seq > kept[1].seq);
}
