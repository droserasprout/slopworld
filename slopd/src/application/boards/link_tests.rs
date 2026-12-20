//! Link targets: every writer stores a card or worktree link as its ID, an unlink
//! matches any form an older link holds, and unknown targets are refused.
use super::*;
use snapshot::Filter;
use wire::BoardEdit;

fn board_with_cards<'a>(db: &'a mut Connection, titles: &[&str]) -> Transaction<'a> {
    create_tables(&db).unwrap();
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

fn link(action: &str, card: &str, kind: &str, target: &str) -> BoardEdit {
    BoardEdit {
        board: "root".into(),
        action: action.into(),
        card: card.into(),
        kind: kind.into(),
        text: target.into(),
        ..Default::default()
    }
}

/// Every card, archived ones too, by key.
fn card(tx: &Transaction<'_>, key: &str) -> wire::BoardCard {
    let filter = Filter {
        archived: true,
        ..Default::default()
    };
    snapshot::read_filtered(tx, filter).unwrap().boards[0]
        .columns
        .iter()
        .flat_map(|column| column.cards.iter().chain(&column.archived_cards))
        .find(|card| card.key == key)
        .cloned()
        .unwrap()
}

fn targets(card: &wire::BoardCard) -> Vec<(&str, &str)> {
    card.links
        .iter()
        .map(|link| (link.kind.as_str(), link.target.as_str()))
        .collect()
}

fn link_activity(card: &wire::BoardCard) -> usize {
    card.activity
        .iter()
        .filter(|entry| entry.text.contains("link"))
        .count()
}

fn editor(worktrees: &[(&str, &str, &str)]) -> Editor {
    Editor {
        author: "agent".into(),
        actor: crate::application::flow_events::actor("agent", None),
        worktrees: worktrees
            .iter()
            .map(|(id, name, path)| WorktreeTarget {
                id: (*id).into(),
                name: (*name).into(),
                path: (*path).into(),
                head: ReviewHead::Known(format!("head-of-{id}")),
            })
            .collect(),
    }
}

#[test]
fn card_links_store_the_id_whatever_names_the_card_and_unlink_by_any_name() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two"]);
    let two = card(&tx, "SW-2").id;
    // The CLI passes a key, the web client an ID; a typed key may differ in case.
    for target in ["sw-2", two.as_str(), "SW-2"] {
        edits::apply(&tx, &link("link", "SW-1", "card", target), "agent").unwrap();
    }
    let one = card(&tx, "SW-1");
    assert_eq!(targets(&one), [("card", two.as_str())]);
    assert_eq!(link_activity(&one), 1);
    edits::apply(&tx, &link("unlink", "SW-1", "card", "SW-2"), "agent").unwrap();
    assert!(card(&tx, "SW-1").links.is_empty());
    let missing = edits::apply(&tx, &link("unlink", "SW-1", "card", &two), "agent").unwrap_err();
    assert_eq!(missing.to_string(), format!("not linked: card {two}"));
}

#[test]
fn unknown_and_self_card_links_are_refused_and_archived_or_rekeyed_cards_resolve() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two", "Three"]);
    let refused = |target: &str| {
        edits::apply(&tx, &link("link", "SW-1", "card", target), "agent")
            .unwrap_err()
            .to_string()
    };
    assert_eq!(refused("SW-22"), "no card SW-22");
    assert_eq!(refused("SW-1"), "a card cannot link to itself");
    edits::apply(&tx, &link("archive-card", "SW-3", "", ""), "host").unwrap();
    edits::apply(&tx, &link("link", "SW-1", "card", "SW-3"), "agent").unwrap();
    edits::apply(&tx, &link("set-prefix", "", "", "NEW"), "host").unwrap();
    // A former key still names the card for a link and an unlink.
    edits::apply(&tx, &link("link", "NEW-1", "card", "SW-2"), "agent").unwrap();
    let ids = [card(&tx, "NEW-3").id, card(&tx, "NEW-2").id];
    let mut linked = targets(&card(&tx, "NEW-1"))
        .into_iter()
        .map(|(_, target)| target.to_owned())
        .collect::<Vec<_>>();
    linked.sort();
    let mut expected = ids.to_vec();
    expected.sort();
    assert_eq!(linked, expected);
    edits::apply(&tx, &link("unlink", "NEW-1", "card", "sw-3"), "agent").unwrap();
    assert_eq!(targets(&card(&tx, "NEW-1")), [("card", ids[1].as_str())]);
}

#[test]
fn older_key_forms_are_unlinked_by_id_and_rewritten_by_a_new_link() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One", "Two", "Three"]);
    let [one, two, three] = ["SW-1", "SW-2", "SW-3"].map(|key| card(&tx, key).id);
    // Links an earlier daemon stored verbatim, as keys.
    for target in ["sw-2", "SW-3"] {
        tx.execute(
            "INSERT INTO links(card,kind,target) VALUES(?,'card',?)",
            params![one, target],
        )
        .unwrap();
    }
    edits::apply(&tx, &link("unlink", "SW-1", "card", &two), "agent").unwrap();
    let activity = link_activity(&card(&tx, "SW-1"));
    edits::apply(&tx, &link("link", "SW-1", "card", &three), "agent").unwrap();
    let after = card(&tx, "SW-1");
    assert_eq!(targets(&after), [("card", three.as_str())]);
    // Rewriting an existing link to its ID attaches nothing new.
    assert_eq!(link_activity(&after), activity);
}

#[test]
fn worktree_links_store_the_id_and_unlink_by_name_path_or_stale_text() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["One"]);
    let trees = editor(&[
        ("wt-a", "board-links", "/src/.worktrees/board-links"),
        ("wt-b", "twin", "/src/.worktrees/twin"),
        ("wt-c", "twin", "/src/.worktrees/twin-2"),
    ]);
    let apply = |edit: BoardEdit| edits::apply(&tx, &edit, trees.clone());
    for target in [
        "board-links",
        "/src/.worktrees/board-links/",
        "wt-a",
        "wt-c",
    ] {
        apply(link("link", "SW-1", "worktree", target)).unwrap();
    }
    assert_eq!(
        targets(&card(&tx, "SW-1")),
        [("worktree", "wt-a"), ("worktree", "wt-c")]
    );
    assert_eq!(
        apply(link("link", "SW-1", "worktree", "twin"))
            .unwrap_err()
            .to_string(),
        "several worktrees are named twin; use an ID"
    );
    assert_eq!(
        apply(link("link", "SW-1", "worktree", "gone"))
            .unwrap_err()
            .to_string(),
        "no worktree gone in this project"
    );
    apply(link(
        "unlink",
        "SW-1",
        "worktree",
        "/src/.worktrees/board-links",
    ))
    .unwrap();
    // A removed worktree no longer resolves; its link still unlinks by the stored text.
    edits::apply(&tx, &link("unlink", "SW-1", "worktree", "wt-c"), "agent").unwrap();
    assert!(card(&tx, "SW-1").links.is_empty());
}

#[test]
fn entering_review_pins_each_linked_worktree_head_and_reentering_repins() {
    let mut db = Connection::open_in_memory().unwrap();
    let tx = board_with_cards(&mut db, &["Feature"]);
    let columns = snapshot::read(&tx).unwrap().boards[0].columns.clone();
    let (backlog, review) = (&columns[0].id, &columns[3].id);
    assert_eq!(columns[3].role, "review");
    let trees = [("wt-1", "feature", "/src/feature")];
    edits::apply(
        &tx,
        &link("link", "SW-1", "worktree", "feature"),
        editor(&trees),
    )
    .unwrap();
    let pinned = |tx: &Transaction<'_>| card(tx, "SW-1").links[0].reviewed_head.clone();
    // Outside review, linking pins nothing.
    assert_eq!(pinned(&tx), "");
    let move_to = |column: &str, head: &str| {
        let edit = BoardEdit {
            board: "root".into(),
            action: "move-card".into(),
            card: "SW-1".into(),
            column: column.into(),
            ..Default::default()
        };
        let editor = Editor {
            author: "agent".into(),
            actor: crate::application::flow_events::actor("agent", None),
            worktrees: vec![WorktreeTarget {
                id: "wt-1".into(),
                name: "feature".into(),
                path: "/src/feature".into(),
                head: ReviewHead::Known(head.into()),
            }],
        };
        edits::apply(&tx, &edit, editor).unwrap();
    };
    move_to(review, "aaa");
    assert_eq!(pinned(&tx), "aaa");
    // A reorder inside review keeps the pin; leaving and re-entering re-pins.
    move_to(review, "bbb");
    assert_eq!(pinned(&tx), "aaa");
    move_to(backlog, "ccc");
    assert_eq!(pinned(&tx), "aaa");
    move_to(review, "ddd");
    assert_eq!(pinned(&tx), "ddd");
    // A worktree linked while the card is in review is pinned at once; one whose HEAD
    // the editor did not read is left unpinned.
    edits::apply(
        &tx,
        &link("link", "SW-1", "worktree", "other"),
        editor(&[("wt-2", "other", "/src/other")]),
    )
    .unwrap();
    let card = card(&tx, "SW-1");
    let other = card.links.iter().find(|l| l.target == "wt-2").unwrap();
    assert_eq!(other.reviewed_head, "head-of-wt-2");
}
