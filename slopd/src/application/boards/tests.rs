//! Drive complete collaboration and archival through the persisted store.
use super::*;
use wire::BoardEdit;

/// A board `root` with prefix SW and one card per title in its first column.
pub(super) fn board_with_cards<'a>(db: &'a mut Connection, titles: &[&str]) -> Transaction<'a> {
    create_tables(db).unwrap();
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

pub(super) fn edit(action: &str, card: &str, text: &str) -> BoardEdit {
    BoardEdit {
        board: "root".into(),
        action: action.into(),
        card: card.into(),
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn column_transition_is_recorded_once_across_retries() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let mut edit = BoardEdit {
        board: board.id,
        column: board.columns[0].id.clone(),
        action: "add-card".into(),
        text: "Read the feed".into(),
        ..Default::default()
    };
    edits::apply(&tx, &edit, "host").unwrap();
    edit.card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0]
        .id
        .clone();
    edit.action = "move-card".into();
    edits::apply(&tx, &edit, "host").unwrap();
    edit.column.clone_from(&board.columns[1].id);
    for _ in 0..2 {
        edits::apply(&tx, &edit, "host").unwrap();
    }
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let activity = &board.columns[1].cards[0].activity;
    assert_eq!(activity.len(), 2);
    assert_eq!(
        activity[1].text,
        format!(
            "Moved: {} → {}",
            board.columns[0].name, board.columns[1].name
        )
    );
}

async fn enable_project_boards(store: &Store, projects: &[(String, String)]) -> wire::BoardCatalog {
    assert!(
        store
            .run(projects.to_vec(), None)
            .await
            .unwrap()
            .boards
            .is_empty()
    );
    for (id, name) in projects {
        store
            .run(
                projects.to_vec(),
                Some((
                    BoardEdit {
                        board: id.clone(),
                        text: name.clone(),
                        action: "enable-board".into(),
                        ..Default::default()
                    },
                    "host".into(),
                )),
            )
            .await
            .unwrap();
    }
    store.run(projects.to_vec(), None).await.unwrap()
}

#[tokio::test]
async fn review_edits_request_only_linked_heads_and_retry_the_pin_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("boards.sqlite3"));
    let projects = vec![("root".into(), "Root".into())];
    let board = enable_project_boards(&store, &projects)
        .await
        .boards
        .remove(0);
    let mut editor = Editor {
        author: "agent".into(),
        actor: crate::application::flow_events::actor("agent", None),
        worktrees: ["one", "two", "three"]
            .into_iter()
            .map(|id| WorktreeTarget {
                id: id.into(),
                name: id.into(),
                path: format!("/src/{id}"),
                head: ReviewHead::Pending,
            })
            .collect(),
    };
    let mut edit = BoardEdit {
        board: board.id.clone(),
        column: board.columns[0].id.clone(),
        action: "add-card".into(),
        text: "Review".into(),
        ..Default::default()
    };
    let added = store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    edit.card = added.created;
    edit.action = "link".into();
    edit.kind = "worktree".into();
    edit.text = "one".into();
    // Linking outside review needs no heads.
    store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    edit.action = "move-card".into();
    edit.column = board.columns[2].id.clone();
    // Moving outside review needs no heads either.
    store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    edit.column = board.columns[3].id.clone();
    let missing = store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap_err();
    assert_eq!(missing.downcast_ref::<ReviewHeads>().unwrap().0, ["one"]);
    let snapshot = store.run(projects.clone(), None).await.unwrap();
    assert_eq!(
        snapshot.boards[0].columns[2].cards.len(),
        1,
        "the edit rolled back"
    );
    editor.worktrees[0].head = ReviewHead::Known("head-one".into());
    let reviewed = store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    assert_eq!(
        reviewed.boards[0].columns[3].cards[0].links[0].reviewed_head,
        "head-one"
    );
    // A new worktree link while in review reads just that worktree.
    edit.action = "link".into();
    edit.text = "two".into();
    let missing = store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap_err();
    assert_eq!(missing.downcast_ref::<ReviewHeads>().unwrap().0, ["two"]);
    editor.worktrees[1].head = ReviewHead::Known("head-two".into());
    let linked = store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    assert_eq!(
        linked.boards[0].columns[3].cards[0].links[1].reviewed_head,
        "head-two"
    );
    // Other link kinds and within-column reordering never request a head.
    edit.kind = "task".into();
    edit.text = "assignment".into();
    store
        .run(projects.clone(), Some((edit.clone(), editor.clone())))
        .await
        .unwrap();
    edit.action = "move-card".into();
    for tree in &mut editor.worktrees {
        tree.head = ReviewHead::Pending;
    }
    store.run(projects, Some((edit, editor))).await.unwrap();
}

#[tokio::test]
async fn move_from_archive_is_rejected_and_preserves_discussion() {
    let path = std::env::temp_dir().join(format!("boards-{}.sqlite3", uuid::Uuid::new_v4()));
    let store = Store::new(path.clone());
    let projects = vec![
        ("root".into(), "Root".into()),
        ("stable".into(), "Project".into()),
    ];
    let catalog = enable_project_boards(&store, &projects).await;
    let backlog = catalog.boards[1].columns[0].id.clone();
    let done = catalog.boards[0].columns[5].id.clone();
    let mut edit = BoardEdit {
        action: "add-card".into(),
        board: "stable".into(),
        column: backlog,
        text: "Review".into(),
        ..Default::default()
    };
    let catalog = store
        .run(projects.clone(), Some((edit.clone(), "human".into())))
        .await
        .unwrap();
    edit.card = catalog.boards[1].columns[0].cards[0].id.clone();
    for (action, text) in [
        ("assign", "agent"),
        ("link", "checkout"),
        ("comment", "ready"),
    ] {
        edit.action = action.into();
        edit.text = text.into();
        edit.kind = "worktree".into();
        let editor = Editor {
            author: "agent".into(),
            actor: crate::application::flow_events::actor("agent", None),
            worktrees: vec![WorktreeTarget {
                id: "wt-1".into(),
                name: "checkout".into(),
                path: "/src/checkout".into(),
                ..Default::default()
            }],
        };
        store
            .run(projects.clone(), Some((edit.clone(), editor)))
            .await
            .unwrap();
    }
    let root = vec![("root".into(), "Root".into())];
    let catalog = store.run(root.clone(), None).await.unwrap();
    assert!(catalog.boards[1].archived);
    assert!(
        store
            .run(root.clone(), Some((edit.clone(), "agent".into())))
            .await
            .unwrap_err()
            .to_string()
            .contains("board is archived")
    );
    edit.board = "root".into();
    edit.column = done;
    edit.action = "move-card".into();
    assert!(
        store
            .run(root.clone(), Some((edit.clone(), "human".into())))
            .await
            .unwrap_err()
            .to_string()
            .contains("card no longer belongs to this board")
    );
    let card = &catalog.boards[1].columns[0].cards[0];
    assert_eq!(card.key, "Project-1");
    assert_eq!(card.id, edit.card);
    assert_eq!(card.comments[0].author, "agent");
    edit.board = "stable".into();
    edit.action = "delete-archive".into();
    assert!(
        store
            .run(root.clone(), Some((edit.clone(), "human".into())))
            .await
            .unwrap_err()
            .to_string()
            .contains("requires explicit confirmation")
    );
    edit.confirm = true;
    store
        .run(root.clone(), Some((edit, "human".into())))
        .await
        .unwrap();
    let reopened_store = Store::new(path.clone());
    let reservations = reopened_store.sync_projects(root.clone()).await.unwrap();
    assert!(reservations.contains(&"stable".into()));
    let reopened = reopened_store.run(root, None).await.unwrap();
    assert_eq!(reopened.boards.len(), 1);
    assert!(reopened.boards[0].columns[5].cards.is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn an_expected_title_refuses_a_write_aimed_at_another_card() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let mut edit = BoardEdit {
        board: "root".into(),
        action: "add-card".into(),
        column: snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone(),
        text: "Plan".into(),
        ..Default::default()
    };
    edits::apply(&tx, &edit, "host").unwrap();
    let card = || snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0].clone();
    edit.card = card().key;
    edit.if_title = "Other card".into();
    for (action, text) in [("describe", "Overwrite"), ("title", "Overwrite")] {
        edit.action = action.into();
        edit.text = text.into();
        let refusal = edits::apply(&tx, &edit, "host").unwrap_err().to_string();
        assert!(
            refusal.contains(r#"titled "Plan", not "Other card""#),
            "{refusal}"
        );
    }
    let unchanged = card();
    assert_eq!(
        (unchanged.title.as_str(), unchanged.description.as_str()),
        ("Plan", "")
    );
    // Only title and describe take the guard.
    edit.action = "assign".into();
    edit.if_title = "Plan".into();
    edits::apply(&tx, &edit, "host").unwrap_err();
    edit.action = "describe".into();
    edit.text = "Details".into();
    edits::apply(&tx, &edit, "host").unwrap();
    edit.action = "title".into();
    edit.text = "Renamed".into();
    edits::apply(&tx, &edit, "host").unwrap();
    let card = card();
    assert_eq!(
        (card.title.as_str(), card.description.as_str()),
        ("Renamed", "Details")
    );
}

#[test]
fn exact_insertion_and_repeated_link_removal_preserve_neighbors() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let mut edit = wire::BoardEdit {
        board: "root".into(),
        action: "add-card".into(),
        column: snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone(),
        ..Default::default()
    };
    for title in ["A", "B", "C"] {
        edit.text = title.into();
        edits::apply(&tx, &edit, "agent").unwrap();
    }
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let [a, b, c] = board.columns[0].cards.as_slice() else {
        panic!("expected three cards")
    };
    edit.card = c.id.clone();
    edit.before = b.id.clone();
    edit.action = "move-card".into();
    edits::apply(&tx, &edit, "agent").unwrap();
    edits::apply(&tx, &edit, "agent").unwrap();
    edit.action = "title".into();
    edit.text = "Renamed".into();
    edits::apply(&tx, &edit, "agent").unwrap();
    edit.action = "describe".into();
    edit.text = "Body".into();
    edits::apply(&tx, &edit, "agent").unwrap();
    edit.kind = "branch".into();
    edit.text = "main".into();
    for action in ["link", "link", "unlink"] {
        edit.action = action.into();
        edits::apply(&tx, &edit, "agent").unwrap();
    }
    // A repeated unlink finds nothing to remove and says so.
    let missing = edits::apply(&tx, &edit, "agent").unwrap_err();
    assert_eq!(missing.to_string(), "not linked: branch main");
    edit.action = "rename-column".into();
    edit.text = "Review".into();
    edits::apply(&tx, &edit, "agent").unwrap();
    let board = snapshot::read(&tx).unwrap().boards.remove(0);
    let column = &board.columns[0];
    assert_eq!(column.name, "Review");
    assert_eq!(
        column.cards.iter().map(|card| &card.id).collect::<Vec<_>>(),
        [&a.id, &c.id, &b.id]
    );
    assert_eq!(column.cards[1].description, "Body");
    assert!(column.cards[1].links.is_empty());
    edit.action = "remove-column".into();
    edits::apply(&tx, &edit, "agent").unwrap_err();
    edit.action = "remove-card".into();
    for card in [a, b, c] {
        edit.card = card.id.clone();
        edits::apply(&tx, &edit, "agent").unwrap();
    }
    edit.action = "remove-column".into();
    edits::apply(&tx, &edit, "agent").unwrap();
    assert_eq!(snapshot::read(&tx).unwrap().boards[0].columns.len(), 5);
}

#[tokio::test]
async fn concurrent_creation_and_retirement_survive_restart_and_prefix_change() {
    let path = std::env::temp_dir().join(format!("boards-{}.sqlite3", uuid::Uuid::new_v4()));
    let store = Store::new(path.clone());
    let projects = vec![
        ("root".into(), "Root".into()),
        ("sw".into(), "Before rename".into()),
    ];
    let catalog = enable_project_boards(&store, &projects).await;
    assert_eq!(catalog.boards[0].prefix, "Root");
    let mut edit = BoardEdit {
        action: "add-card".into(),
        board: "sw".into(),
        column: catalog.boards[1].columns[0].id.clone(),
        text: "plan".into(),
        ..Default::default()
    };
    let mut writers = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let (store, projects, edit) = (store.clone(), projects.clone(), edit.clone());
        writers.spawn(async move {
            store
                .run(projects, Some((edit, "host".into())))
                .await
                .unwrap()
        });
    }
    while let Some(result) = writers.join_next().await {
        result.unwrap();
    }
    let store = Store::new(path.clone());
    let projects = vec![
        ("root".into(), "Root".into()),
        ("sw".into(), "Renamed".into()),
    ];
    let catalog = store.run(projects.clone(), None).await.unwrap();
    let board = &catalog.boards[1];
    assert_eq!(board.name, "Before rename");
    for (index, card) in board.columns[0].cards.iter().enumerate() {
        assert_eq!(card.key, format!("Before-rename-{}", index + 1));
    }
    let original = board.columns[0].cards[0].clone();
    edit.card = "Before-rename-8".into();
    edit.action = "remove-card".into();
    store
        .run(projects.clone(), Some((edit.clone(), "host".into())))
        .await
        .unwrap();
    let store = Store::new(path.clone());
    edit.action = "set-prefix".into();
    edit.text = "PLAN".into();
    store
        .run(projects.clone(), Some((edit.clone(), "host".into())))
        .await
        .unwrap();
    edit.action = "add-card".into();
    edit.card.clear();
    let catalog = store
        .run(projects.clone(), Some((edit.clone(), "host".into())))
        .await
        .unwrap();
    assert_eq!(
        catalog.boards[1].columns[0].cards.last().unwrap().key,
        "PLAN-9"
    );
    edit.action = "move-card".into();
    edit.card = original.key.clone();
    edit.column = board.columns[1].id.clone();
    let catalog = store
        .run(projects.clone(), Some((edit.clone(), "host".into())))
        .await
        .unwrap();
    let moved = &catalog.boards[1].columns[1].cards[0];
    assert_eq!(moved.key, "PLAN-1");
    assert_eq!(moved.id, original.id);
    assert_eq!(moved.previous_keys, [original.key]);
    let catalog = store.run(projects.clone(), None).await.unwrap();
    for card in &catalog.boards[1].columns[0].cards {
        assert!(card.key.starts_with("PLAN-"));
    }
    edit.board = "root".into();
    edit.action = "set-prefix".into();
    edit.text = "Before-rename".into();
    assert!(
        store
            .run(projects, Some((edit, "host".into())))
            .await
            .unwrap_err()
            .to_string()
            .contains("prefix already reserved")
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn default_prefix_avoids_root_and_other_reserved_project_names() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    ensure_board(&tx, "one", "Root", "").unwrap();
    ensure_board(&tx, "two", "Root-2", "").unwrap();
    let catalog = snapshot::read(&tx).unwrap();
    assert_eq!(
        catalog
            .boards
            .iter()
            .map(|b| b.prefix.as_str())
            .collect::<Vec<_>>(),
        ["root", "Root-2", "Root-2-2"]
    );
}

#[test]
fn rekeying_recycles_the_previous_key_and_preserves_relations() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    ensure_board(&tx, "p", "P", "").unwrap();
    let mut edit = BoardEdit {
        board: "root".into(),
        ..Default::default()
    };
    let boards = snapshot::read(&tx).unwrap().boards;
    for board in &boards {
        edit.board.clone_from(&board.id);
        edit.action = "add-card".into();
        edit.column.clone_from(&board.columns[0].id);
        edit.text = "plan".into();
        edits::apply(&tx, &edit, "human").unwrap();
    }
    edit.board = "root".into();
    edit.card = "root-1".into();
    edit.action = "link".into();
    edit.kind = "task".into();
    edit.text = "task-id".into();
    edits::apply(&tx, &edit, "human").unwrap();
    edit.action = "comment".into();
    edit.text = "still reachable".into();
    edits::apply(&tx, &edit, "human").unwrap();
    let mut before = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0].clone();
    for prefix in ["older", "my-2nd-board", "root", "root"] {
        edit.action = "set-prefix".into();
        edit.text = prefix.into();
        edits::apply(&tx, &edit, "human").unwrap();
    }
    edit.card = "older-1".into();
    edit.action = "comment".into();
    edit.text = "stale write".into();
    edits::apply(&tx, &edit, "human").unwrap_err();
    let boards = snapshot::read(&tx).unwrap().boards;
    let card = &boards[0].columns[0].cards[0];
    assert_eq!(card.key, "root-1");
    before.previous_keys = vec!["my-2nd-board-1".into()];
    assert_eq!(card, &before);
    assert_eq!(card.links[0].target, "task-id");
    assert_eq!(card.comments[0].text, "still reachable");
    assert_eq!(boards[1].columns[0].cards[0].key, "P-1");
    edit.card = "my-2nd-board-1".into();
    edits::apply(&tx, &edit, "human").unwrap();
}

#[test]
fn priority_labels_and_checklist_round_trip_with_activity() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let mut edit = BoardEdit {
        board: "root".into(),
        action: "add-card".into(),
        column: snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone(),
        text: "Plan".into(),
        ..Default::default()
    };
    edits::apply(&tx, &edit, "host").unwrap();
    edit.card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0]
        .id
        .clone();
    let apply = |edit: &BoardEdit| edits::apply(&tx, edit, "host");
    let card =
        |tx: &Transaction<'_>| snapshot::read(tx).unwrap().boards[0].columns[0].cards[0].clone();

    edit.action = "priority".into();
    edit.text = "urgent".into();
    apply(&edit).unwrap();
    apply(&edit).unwrap();
    edit.text = "someday".into();
    apply(&edit).unwrap_err();

    edit.action = "label".into();
    for text in ["ui", "Bug", "UI", " bug "] {
        edit.text = text.into();
        apply(&edit).unwrap();
    }
    edit.text = "x".repeat(41);
    apply(&edit).unwrap_err();
    edit.action = "unlabel".into();
    edit.text = "Ui".into();
    apply(&edit).unwrap();

    edit.action = "add-check".into();
    for text in ["Schema", "Wire"] {
        edit.text = text.into();
        apply(&edit).unwrap();
    }
    let items = card(&tx).checklist;
    edit.entry_id = items[0].id;
    edit.action = "check".into();
    apply(&edit).unwrap();
    apply(&edit).unwrap();
    edit.action = "edit-check".into();
    edit.text = "Schema step".into();
    apply(&edit).unwrap();
    edit.entry_id = items[1].id;
    edit.action = "remove-check".into();
    apply(&edit).unwrap();
    apply(&edit).unwrap_err();
    edit.action = "check".into();
    apply(&edit).unwrap_err();

    let card = card(&tx);
    assert_eq!(card.priority, "urgent");
    assert_eq!(card.labels, ["Bug"]);
    assert_eq!(card.checklist.len(), 1);
    assert_eq!(
        (card.checklist[0].text.as_str(), card.checklist[0].done),
        ("Schema step", true)
    );
    // Repeated edits that change nothing record no activity.
    let activity: Vec<_> = card
        .activity
        .iter()
        .map(|entry| entry.text.as_str())
        .collect();
    assert_eq!(
        activity[1..],
        [
            "Changed the priority",
            "Added a label",
            "Added a label",
            "Removed a label",
            "Completed a checklist item"
        ]
    );
}

#[test]
fn pictures_need_a_supported_type_and_leave_with_their_card() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let mut edit = BoardEdit {
        board: "root".into(),
        action: "add-card".into(),
        column: snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone(),
        text: "Shot".into(),
        ..Default::default()
    };
    edits::apply(&tx, &edit, "host").unwrap();
    edit.card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0]
        .id
        .clone();
    let apply = |edit: &BoardEdit| edits::apply(&tx, edit, "host");
    let stored = |tx: &Transaction<'_>| -> i64 {
        tx.query_row("SELECT COUNT(*) FROM attachments", [], |r| r.get(0))
            .unwrap()
    };

    edit.action = "attach".into();
    edit.text = "  ".into();
    edit.kind = "image/svg+xml".into();
    edit.data = b"<svg/>".to_vec();
    apply(&edit).unwrap_err();
    edit.kind = "image/png".into();
    edit.data.clear();
    apply(&edit).unwrap_err();
    edit.data = vec![1, 2, 3];
    apply(&edit).unwrap();

    let card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0].clone();
    let picture = &card.attachments[0];
    assert_eq!(
        (picture.name.as_str(), picture.mime.as_str(), picture.size),
        ("Pasted image", "image/png", 3)
    );
    assert_eq!(card.activity.last().unwrap().text, "Attached a picture");

    edit.action = "detach".into();
    edit.text = picture.id.clone();
    apply(&edit).unwrap();
    apply(&edit).unwrap_err();
    assert_eq!(stored(&tx), 0);

    edit.action = "attach".into();
    edit.text = "again.png".into();
    apply(&edit).unwrap();
    edit.action = "remove-card".into();
    apply(&edit).unwrap();
    assert_eq!(stored(&tx), 0);
}

#[test]
fn unchanged_text_saves_record_no_activity() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    let mut edit = BoardEdit {
        board: "root".into(),
        action: "add-card".into(),
        column: snapshot::read(&tx).unwrap().boards[0].columns[0].id.clone(),
        text: "Plan".into(),
        ..Default::default()
    };
    edits::apply(&tx, &edit, "host").unwrap();
    edit.card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0]
        .id
        .clone();
    for (action, text) in [("title", "Plan"), ("describe", ""), ("assign", "")] {
        edit.action = action.into();
        edit.text = text.into();
        edits::apply(&tx, &edit, "host").unwrap();
    }
    let card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0].clone();
    assert_eq!(card.activity.len(), 1);
    edit.action = "describe".into();
    edit.text = "Details".into();
    for _ in 0..2 {
        edits::apply(&tx, &edit, "host").unwrap();
    }
    let card = snapshot::read(&tx).unwrap().boards[0].columns[0].cards[0].clone();
    assert_eq!(card.activity.len(), 2);
}

#[tokio::test]
async fn reads_proceed_while_another_connection_holds_the_write_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite");
    let store = Store::new(path.clone());
    let projects = vec![("root".to_owned(), "Root".to_owned())];
    enable_project_boards(&store, &projects).await;
    let mut writer = Connection::open(&path).unwrap();
    let held = writer
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    // Well inside the 5 s busy timeout an IMMEDIATE begin would wait out.
    let reads = async {
        let catalog = store.run(projects.clone(), None).await.unwrap();
        store
            .read(
                projects.clone(),
                Read {
                    task: Some("task".into()),
                    ..Read::default()
                },
            )
            .await
            .unwrap();
        store.sync_projects(projects.clone()).await.unwrap();
        catalog
    };
    let catalog = tokio::time::timeout(Duration::from_secs(20), reads)
        .await
        .expect("a read waited for the writer");
    assert_eq!(catalog.boards.len(), 1);
    drop(held);
}

/// A write stalled in its commit's sync holds the store's writer connection. Reads use
/// the reader connection, answer from the last commit meanwhile, and see the write after.
#[tokio::test]
async fn reads_proceed_while_the_stores_writer_is_busy() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("boards.sqlite"));
    let projects = vec![("root".to_owned(), "Root".to_owned())];
    let enabled = enable_project_boards(&store, &projects).await;
    let column = enabled.boards[0].columns[0].id.clone();
    let before = store.run(projects.clone(), None).await.unwrap().revision;
    let (held, wait_held) = std::sync::mpsc::channel();
    let (release, wait_release) = std::sync::mpsc::channel::<()>();
    let writer = std::thread::spawn({
        let db = Arc::clone(&store.db);
        move || {
            let _busy = db.lock().unwrap();
            held.send(()).unwrap();
            wait_release.recv().unwrap();
        }
    });
    wait_held.recv().unwrap();
    let edit = tokio::spawn({
        let (store, projects) = (store.clone(), projects.clone());
        async move {
            let edit = BoardEdit {
                board: "root".into(),
                column,
                action: "add-card".into(),
                text: "Written after the stall".into(),
                ..Default::default()
            };
            store.run(projects, Some((edit, "host".into()))).await
        }
    });
    let reads = async {
        let catalog = store.run(projects.clone(), None).await.unwrap();
        let unchanged = store
            .read(
                projects.clone(),
                Read {
                    known: Some(before.clone()),
                    ..Read::default()
                },
            )
            .await
            .unwrap();
        store.sync_projects(projects.clone()).await.unwrap();
        (catalog, unchanged)
    };
    let (catalog, unchanged) = tokio::time::timeout(Duration::from_secs(20), reads)
        .await
        .expect("a read waited for the store's writer");
    assert_eq!(catalog.revision, before);
    assert!(catalog.boards[0].columns[0].cards.is_empty());
    assert!(unchanged.unchanged);
    release.send(()).unwrap();
    writer.join().unwrap();
    edit.await.unwrap().unwrap();
    let after = store.run(projects, None).await.unwrap();
    assert_ne!(after.revision, before);
    assert_eq!(after.boards[0].columns[0].cards.len(), 1);
}

#[tokio::test]
async fn a_read_that_must_archive_waits_for_a_concurrent_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite");
    let store = Store::new(path.clone());
    store.run(Vec::new(), None).await.unwrap();
    {
        let mut db = Connection::open(&path).unwrap();
        let tx = db.transaction().unwrap();
        ensure_board(&tx, "gone", "Gone", "gone").unwrap();
        tx.commit().unwrap();
    }
    let (locked, wait_locked) = std::sync::mpsc::channel();
    let writer = std::thread::spawn({
        let path = path.clone();
        move || {
            let mut db = Connection::open(&path).unwrap();
            let tx = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap();
            locked.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            tx.commit().unwrap();
        }
    });
    wait_locked.recv().unwrap();
    let catalog = store.run(Vec::new(), None).await;
    writer.join().unwrap();
    catalog.unwrap();
    let archived: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT archived FROM boards WHERE id='gone'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(archived, 1);
}

#[test]
fn a_board_read_costs_the_same_queries_for_any_number_of_cards() {
    let mut db = Connection::open_in_memory().unwrap();
    create_tables(&db).unwrap();
    let tx = db.transaction().unwrap();
    ensure_board(&tx, "root", "Root", "root").unwrap();
    ensure_board(&tx, "other", "Other", "other").unwrap();
    let columns: Vec<_> = snapshot::read(&tx).unwrap().boards[0]
        .columns
        .iter()
        .map(|c| c.id.clone())
        .collect();
    for n in 0..50 {
        let mut edit = BoardEdit {
            board: "root".into(),
            action: "add-card".into(),
            column: columns[n % columns.len()].clone(),
            text: format!("Card {n}"),
            ..Default::default()
        };
        edits::apply(&tx, &edit, "host").unwrap();
        edit.card = format!("root-{}", n + 1);
        for (action, text) in [
            ("comment", "Looks right"),
            ("label", "perf"),
            ("add-check", "Measure"),
        ] {
            edit.action = action.into();
            edit.text = text.into();
            edits::apply(&tx, &edit, "host").unwrap();
        }
    }
    snapshot::QUERIES.with(|count| count.set(0));
    let catalog = snapshot::read(&tx).unwrap();
    let issued = snapshot::QUERIES.with(std::cell::Cell::get);
    let board = &catalog.boards[0];
    assert_eq!(board.id, "root");
    assert!(catalog.boards[1].columns.iter().all(|c| c.cards.is_empty()));
    let cards: Vec<_> = board.columns.iter().flat_map(|c| &c.cards).collect();
    assert_eq!(cards.len(), 50);
    // Each card keeps its own details, and columns keep their order.
    assert!(cards.iter().all(|card| card.comments.len() == 1
        && card.labels == ["perf"]
        && card.checklist.len() == 1
        && card.activity.len() == 2));
    assert_eq!(board.columns[1].cards[0].title, "Card 1");
    assert_eq!(board.columns[1].cards[1].title, "Card 7");
    assert!(issued <= 10, "{issued} queries");
}

#[tokio::test]
async fn conditional_reads_skip_unchanged_boards_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.sqlite");
    let store = Store::new(path.clone());
    let projects = vec![("root".to_owned(), "Root".to_owned())];
    let catalog = enable_project_boards(&store, &projects).await;
    let read = |store: Store, known: Option<String>| {
        let projects = projects.clone();
        async move {
            store
                .read(
                    projects,
                    Read {
                        known,
                        ..Read::default()
                    },
                )
                .await
                .unwrap()
        }
    };
    let first = read(store.clone(), None).await;
    assert_eq!(first.revision, catalog.revision);
    assert!(!first.unchanged && first.boards.len() == 1);
    let same = read(store.clone(), Some(first.revision.clone())).await;
    assert!(same.unchanged && same.boards.is_empty());
    assert_eq!(same.revision, first.revision);

    // A rejected edit rolls back with the revision; a committed one moves it.
    let mut edit = BoardEdit {
        action: "rename-column".into(),
        board: "root".into(),
        column: first.boards[0].columns[0].id.clone(),
        ..Default::default()
    };
    let edited = |edit: BoardEdit| {
        let (store, projects) = (store.clone(), projects.clone());
        async move { store.run(projects, Some((edit, "host".into()))).await }
    };
    edited(edit.clone()).await.unwrap_err();
    assert!(
        read(store.clone(), Some(first.revision.clone()))
            .await
            .unchanged
    );
    edit.text = "Ideas".into();
    let renamed = edited(edit).await.unwrap();
    assert_ne!(renamed.revision, first.revision);
    let changed = read(store.clone(), Some(first.revision.clone())).await;
    assert!(!changed.unchanged);
    assert_eq!(changed.revision, renamed.revision);
    assert_eq!(changed.boards[0].columns[0].name, "Ideas");

    // Archiving during a read changes the boards, so it moves the revision too.
    let archived = store
        .read(
            Vec::new(),
            Read {
                known: Some(renamed.revision.clone()),
                ..Read::default()
            },
        )
        .await
        .unwrap();
    assert!(!archived.unchanged && archived.boards[0].archived);

    // The revision is stored with the boards, so a restart keeps it.
    drop(store);
    let restarted = read(Store::new(path.clone()), Some(archived.revision.clone())).await;
    assert!(restarted.unchanged);
    // Another store never matches, even at the same counter.
    let other = Store::new(dir.path().join("other.sqlite"));
    let fresh = read(other, Some(archived.revision.clone())).await;
    assert!(!fresh.unchanged);
    assert_ne!(fresh.revision, archived.revision);
}

#[tokio::test]
async fn saves_use_a_write_ahead_log_that_survives_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("boards.sqlite3");
    let projects = vec![("root".into(), "Root".into())];
    // A database from before the write-ahead log.
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("schema.sql")).unwrap();
    drop(old);
    let store = Store::new(path.clone());
    enable_project_boards(&store, &projects).await;
    {
        let slot = store.db.lock().unwrap();
        let pragma = |name: &str| {
            slot.as_ref()
                .unwrap()
                .pragma_query_value(None, name, |r| r.get::<_, rusqlite::types::Value>(0))
                .unwrap()
        };
        assert_eq!(pragma("journal_mode"), "wal".to_owned().into());
        // FULL: a reported save is on disk.
        assert_eq!(pragma("synchronous"), 2.into());
    }
    // Reopened while the first connection still holds its log, as after a crash.
    let reopened = Store::new(path).run(projects, None).await.unwrap();
    assert_eq!(reopened.boards.len(), 1);
}

/// Two writers append to one column: each reply names the caller's own card, even though
/// the other card sits before it in the column.
#[tokio::test]
async fn add_card_reply_names_the_created_card_and_sets_its_details_in_one_edit() {
    let path = std::env::temp_dir().join(format!("boards-{}.sqlite3", uuid::Uuid::new_v4()));
    let store = Store::new(path.clone());
    let projects = vec![("root".into(), "Root".into())];
    let catalog = enable_project_boards(&store, &projects).await;
    let backlog = catalog.boards[0].columns[0].id.clone();
    let add = |text: &str| BoardEdit {
        action: "add-card".into(),
        board: "root".into(),
        column: backlog.clone(),
        text: text.into(),
        ..Default::default()
    };
    let other = store
        .run(projects.clone(), Some((add("Other"), "b".into())))
        .await
        .unwrap();
    let mine = store
        .run(
            projects.clone(),
            Some((
                BoardEdit {
                    description: "Steps".into(),
                    labels: vec!["bug".into(), "cli".into()],
                    priority: "high".into(),
                    assignee: "a".into(),
                    links: vec![wire::BoardLink {
                        kind: "card".into(),
                        target: "ROOT-1".into(),
                        ..Default::default()
                    }],
                    ..add("Mine")
                },
                "a".into(),
            )),
        )
        .await
        .unwrap();
    // The reply carries the created card alone; a full read shows both in order.
    assert_eq!(mine.boards[0].columns[0].cards.len(), 1);
    let read = store.run(projects.clone(), None).await.unwrap();
    let cards = &read.boards[0].columns[0].cards;
    assert_eq!(cards[0].id, other.created);
    assert_eq!(cards[1].id, mine.created);
    assert_eq!(cards[1], mine.boards[0].columns[0].cards[0]);
    let card = &cards[1];
    assert_eq!(
        (
            card.title.as_str(),
            card.description.as_str(),
            card.labels.clone(),
            card.priority.as_str(),
            card.assignee.as_str(),
        ),
        (
            "Mine",
            "Steps",
            vec!["bug".into(), "cli".into()],
            "high",
            "a"
        )
    );
    // A card link stores the card's ID, whatever names it.
    assert_eq!(
        (card.links[0].kind.as_str(), card.links[0].target.as_str()),
        ("card", other.created.as_str())
    );
    std::fs::remove_file(path).unwrap();
}

/// A bad detail refuses the whole create, and only add-card takes details.
#[tokio::test]
async fn add_card_details_are_validated_with_the_create() {
    let path = std::env::temp_dir().join(format!("boards-{}.sqlite3", uuid::Uuid::new_v4()));
    let store = Store::new(path.clone());
    let projects = vec![("root".into(), "Root".into())];
    let catalog = enable_project_boards(&store, &projects).await;
    let backlog = catalog.boards[0].columns[0].id.clone();
    let add = |text: &str| BoardEdit {
        action: "add-card".into(),
        board: "root".into(),
        column: backlog.clone(),
        text: text.into(),
        ..Default::default()
    };
    let mine = store
        .run(projects.clone(), Some((add("Mine"), "a".into())))
        .await
        .unwrap();
    let error = store
        .run(
            projects.clone(),
            Some((
                BoardEdit {
                    priority: "soon".into(),
                    ..add("Refused")
                },
                "a".into(),
            )),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("priority"), "{error}");
    // Details belong to add-card only, and other replies name no created card.
    let error = store
        .run(
            projects.clone(),
            Some((
                BoardEdit {
                    action: "title".into(),
                    card: mine.created.clone(),
                    labels: vec!["bug".into()],
                    ..add("Renamed")
                },
                "a".into(),
            )),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("add-card"), "{error}");
    let titled = store
        .run(
            projects.clone(),
            Some((
                BoardEdit {
                    action: "title".into(),
                    card: mine.created.clone(),
                    ..add("Renamed")
                },
                "a".into(),
            )),
        )
        .await
        .unwrap();
    assert!(titled.created.is_empty());
    assert_eq!(titled.boards[0].columns[0].cards.len(), 1);
    std::fs::remove_file(path).unwrap();
}

/// An edit answers with the card it touched, or the cards of the board it edited, not
/// every card with its discussion; boards and columns stay listed for the caller's lookups.
#[tokio::test]
async fn edit_replies_carry_only_what_the_edit_touched() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::new(directory.path().join("boards.sqlite3"));
    let projects = vec![
        ("root".into(), "Root".into()),
        ("sw".into(), "Project".into()),
    ];
    let catalog = enable_project_boards(&store, &projects).await;
    let edit = |board: &str, action: &str, card: &str, text: &str| {
        let column = catalog
            .boards
            .iter()
            .find(|b| b.id == board)
            .unwrap()
            .columns[0]
            .id
            .clone();
        let edit = BoardEdit {
            action: action.into(),
            board: board.into(),
            column,
            card: card.into(),
            text: text.into(),
            ..Default::default()
        };
        let (store, projects) = (store.clone(), projects.clone());
        async move {
            store
                .run(projects, Some((edit, "host".into())))
                .await
                .unwrap()
        }
    };
    for (board, title) in [("root", "Elsewhere"), ("sw", "First"), ("sw", "Second")] {
        edit(board, "add-card", "", title).await;
    }
    let cards = |catalog: &wire::BoardCatalog| {
        let mut titles: Vec<_> = catalog
            .boards
            .iter()
            .flat_map(|b| &b.columns)
            .flat_map(|c| &c.cards)
            .map(|card| card.title.clone())
            .collect();
        titles.sort();
        titles
    };
    // A card edit named by key answers with that card and its discussion.
    let commented = edit("sw", "comment", "Project-2", "ready").await;
    assert_eq!(cards(&commented), ["Second"]);
    assert_eq!(commented.boards.len(), 2);
    assert_eq!(commented.boards[1].columns.len(), 6);
    assert_eq!(
        commented.boards[1].columns[0].cards[0].comments[0].text,
        "ready"
    );
    // A board edit answers with that board's cards; other boards keep only their columns.
    let renamed = edit("sw", "rename-column", "", "Ideas").await;
    assert_eq!(cards(&renamed), ["First", "Second"]);
    assert_eq!(renamed.boards[1].columns[0].name, "Ideas");
    // A removed card leaves nothing to show.
    let removed = edit("sw", "remove-card", "Project-1", "").await;
    assert!(cards(&removed).is_empty());
    // A read without an edit still shows every card, at the edit's revision.
    let full = store.run(projects.clone(), None).await.unwrap();
    assert_eq!(cards(&full), ["Elsewhere", "Second"]);
    assert_eq!(full.revision, removed.revision);
}

#[tokio::test]
async fn names_shown_on_one_line_refuse_control_characters() {
    let path = std::env::temp_dir().join(format!("boards-{}.sqlite3", uuid::Uuid::new_v4()));
    let store = Store::new(path.clone());
    let projects = vec![("root".into(), "Root".into())];
    let catalog = enable_project_boards(&store, &projects).await;
    let column = catalog.boards[0].columns[0].id.clone();
    let edit = |action: &str, text: &str| BoardEdit {
        action: action.into(),
        board: "root".into(),
        column: column.clone(),
        text: text.into(),
        ..Default::default()
    };
    for refused in [
        edit("add-card", "One\n  SW-9  Forged"),
        edit("add-column", "Late\u{1b}[2K"),
        edit("rename-column", "Now\rLater"),
        BoardEdit {
            labels: vec!["a\nb".into()],
            ..edit("add-card", "Labelled")
        },
    ] {
        let error = store
            .run(projects.clone(), Some((refused, "a".into())))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("control characters"), "{error}");
    }
    // Command output often ends in a line break, which is no part of the name.
    let trimmed = store
        .run(
            projects.clone(),
            Some((edit("add-card", " Built \n"), "a".into())),
        )
        .await
        .unwrap();
    let cards = &trimmed.boards[0].columns[0].cards;
    assert!(cards.iter().any(|card| card.title == "Built"));
    // Longer text keeps its lines.
    let described = BoardEdit {
        description: "First\nSecond".into(),
        ..edit("add-card", "Plain")
    };
    store
        .run(projects, Some((described, "a".into())))
        .await
        .unwrap();
    std::fs::remove_file(path).unwrap();
}
