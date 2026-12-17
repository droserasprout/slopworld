//! Reads that scale with what they show: deltas since a revision, summaries without
//! discussion, and reads of the cards a reference names.
use super::*;
use wire::{BoardCatalog, BoardEdit};

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    store: Store,
    projects: Vec<(String, String)>,
    columns: Vec<String>,
}

impl Fixture {
    /// A root board keyed `SW` with cards `SW-1`.. titled by `titles`, in its first column.
    async fn new(titles: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("boards.sqlite3");
        let store = Store::new(path.clone());
        let projects = vec![("root".to_owned(), "Root".to_owned())];
        let enable = BoardEdit {
            board: "root".into(),
            text: "Root".into(),
            prefix: "SW".into(),
            action: "enable-board".into(),
            ..Default::default()
        };
        let enabled = store
            .run(projects.clone(), Some((enable, "host".into())))
            .await
            .unwrap();
        let columns = enabled.boards[0]
            .columns
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let fixture = Self {
            _dir: dir,
            path,
            store,
            projects,
            columns,
        };
        for title in titles {
            fixture.add(title, "").await;
        }
        fixture
    }

    async fn edit(&self, edit: BoardEdit) -> BoardCatalog {
        let edit = BoardEdit {
            board: "root".into(),
            ..edit
        };
        self.store
            .run(self.projects.clone(), Some((edit, "host".into())))
            .await
            .unwrap()
    }

    async fn add(&self, title: &str, before: &str) -> BoardCatalog {
        self.edit(BoardEdit {
            action: "add-card".into(),
            column: self.columns[0].clone(),
            text: title.into(),
            before: before.into(),
            ..Default::default()
        })
        .await
    }

    async fn on_card(&self, action: &str, card: &str, text: &str) -> BoardCatalog {
        self.edit(BoardEdit {
            action: action.into(),
            card: card.into(),
            text: text.into(),
            ..Default::default()
        })
        .await
    }

    async fn read(&self, request: Read) -> BoardCatalog {
        self.store
            .read(self.projects.clone(), request)
            .await
            .unwrap()
    }

    async fn delta(&self, known: &str) -> BoardCatalog {
        self.read(Read {
            known: Some(known.into()),
            delta: true,
            summary: true,
            ..Read::default()
        })
        .await
    }
}

fn titles(cards: &[wire::BoardCard]) -> Vec<&str> {
    cards.iter().map(|card| card.title.as_str()).collect()
}

/// The titles of `ids`, looked up in a full read.
fn titles_of<'a>(full: &'a BoardCatalog, ids: &[String]) -> Vec<&'a str> {
    let cards: Vec<_> = full.boards[0]
        .columns
        .iter()
        .flat_map(|c| c.cards.iter().chain(&c.archived_cards))
        .collect();
    ids.iter()
        .map(|id| {
            cards
                .iter()
                .find(|card| &card.id == id)
                .map_or("?", |card| card.title.as_str())
        })
        .collect()
}

#[tokio::test]
async fn a_delta_carries_only_changed_cards_and_every_card_place() {
    let board = Fixture::new(&["One", "Two", "Three"]).await;
    let held = board.read(Read::default()).await;
    assert!(!held.delta && held.boards[0].columns[0].card_ids.is_empty());

    board.on_card("comment", "SW-2", "Looks right").await;
    // Inserting at the top shifts the others' positions, which is not content.
    board.add("Zero", "SW-1").await;
    let delta = board.delta(&held.revision).await;
    assert!(delta.delta && delta.summary);
    let column = &delta.boards[0].columns[0];
    assert_eq!(titles(&column.cards), ["Zero", "Two"]);
    let full = board.read(Read::default()).await;
    assert_eq!(
        titles_of(&full, &column.card_ids),
        ["Zero", "One", "Two", "Three"]
    );
    assert_eq!(column.cards[1].comment_count, 1);
    assert!(column.cards[1].comments.is_empty());
    // Every column lists its places, empty ones too.
    assert_eq!(delta.boards[0].columns.len(), 6);
    assert!(delta.boards[0].columns[1].card_ids.is_empty());

    // A delta from the delta's own revision is unchanged; a later one carries the
    // moved card in its new column and drops a removed card's place.
    assert!(board.delta(&delta.revision).await.unchanged);
    board
        .edit(BoardEdit {
            action: "move-card".into(),
            card: "SW-1".into(),
            column: board.columns[1].clone(),
            ..Default::default()
        })
        .await;
    board.on_card("remove-card", "SW-3", "").await;
    let next = board.delta(&delta.revision).await;
    let columns = &next.boards[0].columns;
    assert!(columns[0].cards.is_empty());
    assert_eq!(titles_of(&full, &columns[0].card_ids), ["Zero", "Two"]);
    assert_eq!(titles(&columns[1].cards), ["One"]);
    assert_eq!(columns[1].card_ids, [columns[1].cards[0].id.clone()]);
}

#[tokio::test]
async fn every_card_detail_marks_its_card_changed() {
    let board = Fixture::new(&["One", "Two"]).await;
    let edits: &[(&str, &str)] = &[
        ("title", "Renamed"),
        ("describe", "Why"),
        ("assign", "slop-1"),
        ("priority", "high"),
        ("label", "perf"),
        ("add-check", "Measure"),
        ("link", "SW-2"),
        ("comment", "Noted"),
        ("archive-card", ""),
        ("restore-card", ""),
    ];
    for (action, text) in edits {
        let before = board.read(Read::default()).await.revision;
        let mut edit = BoardEdit {
            action: (*action).into(),
            card: "SW-1".into(),
            text: (*text).into(),
            ..Default::default()
        };
        if *action == "link" {
            edit.kind = "card".into();
        }
        board.edit(edit).await;
        let delta = board.delta(&before).await;
        let carried: Vec<_> = delta.boards[0]
            .columns
            .iter()
            .flat_map(|c| titles(&c.cards))
            .collect();
        // An archived card leaves the board's reads; every other edit carries it.
        let expected: &[&str] = if *action == "archive-card" {
            &[]
        } else {
            &["Renamed"]
        };
        assert_eq!(carried, expected, "{action}");
    }
    // A prefix change rekeys every card, so each is carried.
    let before = board.read(Read::default()).await.revision;
    board
        .edit(BoardEdit {
            action: "set-prefix".into(),
            text: "NEW".into(),
            ..Default::default()
        })
        .await;
    let delta = board.delta(&before).await;
    let carried: usize = delta.boards[0].columns.iter().map(|c| c.cards.len()).sum();
    assert_eq!(carried, 2);
}

#[tokio::test]
async fn a_delta_is_refused_where_it_could_miss_a_change() {
    let board = Fixture::new(&["One"]).await;
    let held = board.read(Read::default()).await;
    board.on_card("comment", "SW-1", "Noted").await;
    let (store, counter) = held.revision.split_once('-').unwrap();
    let counter: i64 = counter.parse().unwrap();
    for known in [
        format!("{store}-{}", counter + 50),
        format!("0000000000000000-{counter}"),
        format!("{store}-{counter}-0123456789abcdef"),
        "garbage".to_owned(),
    ] {
        let reply = board.delta(&known).await;
        assert!(!reply.delta && !reply.unchanged, "{known}");
        assert_eq!(reply.boards[0].columns[0].cards.len(), 1);
    }
    // Task and reference reads are always complete.
    for read in [
        Read {
            task: Some("t1".into()),
            ..Read::default()
        },
        Read {
            cards: vec!["SW-1".into()],
            ..Read::default()
        },
    ] {
        let reply = board
            .read(Read {
                known: Some(held.revision.clone()),
                delta: true,
                ..read
            })
            .await;
        assert!(!reply.delta);
    }
}

#[tokio::test]
async fn a_scoped_delta_needs_the_same_scope() {
    let board = Fixture::new(&["One"]).await;
    let scoped = |known: Option<String>, visible: &[&str]| Read {
        known,
        delta: true,
        visible: Some(visible.iter().map(|id| (*id).to_owned()).collect()),
        ..Read::default()
    };
    let held = board.read(scoped(None, &["root"])).await;
    assert_eq!(held.boards.len(), 1);
    assert!(held.revision.matches('-').count() == 2);
    board.on_card("comment", "SW-1", "Noted").await;
    assert!(
        board
            .read(scoped(Some(held.revision.clone()), &["root"]))
            .await
            .delta
    );
    let wider = board
        .read(scoped(Some(held.revision.clone()), &["root", "other"]))
        .await;
    assert!(!wider.delta && wider.boards.len() == 1);
    let hidden = board.read(scoped(None, &["other"])).await;
    assert!(hidden.boards.is_empty());
}

#[tokio::test]
async fn a_summary_counts_comments_and_leaves_discussion_out() {
    let board = Fixture::new(&["One"]).await;
    board.on_card("comment", "SW-1", "First").await;
    board.on_card("comment", "SW-1", "Second").await;
    board.on_card("add-check", "SW-1", "Measure").await;
    let summary = board
        .read(Read {
            summary: true,
            ..Read::default()
        })
        .await;
    let card = &summary.boards[0].columns[0].cards[0];
    assert!(summary.summary && card.comments.is_empty() && card.activity.is_empty());
    assert_eq!(card.comment_count, 2);
    assert_eq!(card.checklist.len(), 1);
    let full = board.read(Read::default()).await;
    let card = &full.boards[0].columns[0].cards[0];
    assert!(!full.summary && card.comments.len() == 2 && !card.activity.is_empty());
    assert_eq!(card.comment_count, 2);
}

#[tokio::test]
async fn a_reference_read_shows_the_named_cards_and_summaries_of_their_links() {
    let board = Fixture::new(&["One", "Two", "Three"]).await;
    board
        .edit(BoardEdit {
            action: "link".into(),
            card: "SW-1".into(),
            kind: "card".into(),
            text: "SW-2".into(),
            ..Default::default()
        })
        .await;
    board.on_card("comment", "SW-2", "On two").await;
    board.on_card("comment", "SW-1", "On one").await;
    let read = |cards: &[&str], archived| Read {
        cards: cards.iter().map(|card| (*card).to_owned()).collect(),
        archived,
        ..Read::default()
    };
    // Keys match case-insensitively; the linked card comes without its discussion.
    let reply = board.read(read(&["sw-1"], false)).await;
    assert_eq!(reply.boards[0].columns.len(), 6);
    let cards = &reply.boards[0].columns[0].cards;
    assert_eq!(titles(cards), ["One", "Two"]);
    assert_eq!(cards[0].comments.len(), 1);
    assert!(cards[1].comments.is_empty() && cards[1].activity.is_empty());
    assert_eq!(cards[1].comment_count, 1);

    // Several references, and an earlier key after a prefix change.
    board
        .edit(BoardEdit {
            action: "set-prefix".into(),
            text: "NEW".into(),
            ..Default::default()
        })
        .await;
    let reply = board.read(read(&["SW-3", "NEW-2", "nope"], false)).await;
    assert_eq!(titles(&reply.boards[0].columns[0].cards), ["Two", "Three"]);

    // Archived cards show only when the read asks for them.
    board.on_card("archive-card", "NEW-3", "").await;
    let reply = board.read(read(&["NEW-3"], false)).await;
    assert!(reply.boards[0].columns[0].cards.is_empty());
    let reply = board.read(read(&["NEW-3"], true)).await;
    assert_eq!(
        titles(&reply.boards[0].columns[0].archived_cards),
        ["Three"]
    );
}

#[tokio::test]
async fn an_older_store_gains_change_stamps_and_a_new_identity() {
    let board = Fixture::new(&["One", "Two"]).await;
    let held = board.read(Read::default()).await;
    drop(board.store);
    {
        // Back to the schema before change stamps.
        let db = Connection::open(&board.path).unwrap();
        let triggers: Vec<String> = db
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type='trigger' AND name!='recycle_card_key'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for name in triggers {
            db.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
        }
        db.execute_batch("DROP INDEX cards_changed; ALTER TABLE cards DROP COLUMN changed;")
            .unwrap();
    }
    let reopened = Store::new(board.path.clone());
    let projects = board.projects.clone();
    let reply = reopened
        .read(
            projects.clone(),
            Read {
                known: Some(held.revision.clone()),
                delta: true,
                ..Read::default()
            },
        )
        .await
        .unwrap();
    assert!(!reply.delta && !reply.unchanged);
    assert_ne!(
        reply.revision.split('-').next(),
        held.revision.split('-').next()
    );
    assert_eq!(reply.boards[0].columns[0].cards.len(), 2);
    // Stamped cards are not carried by a delta from the new revision; a change is.
    let edit = BoardEdit {
        board: "root".into(),
        action: "comment".into(),
        card: "SW-2".into(),
        text: "After the upgrade".into(),
        ..Default::default()
    };
    reopened
        .run(projects.clone(), Some((edit, "host".into())))
        .await
        .unwrap();
    let delta = reopened
        .read(
            projects,
            Read {
                known: Some(reply.revision),
                delta: true,
                ..Read::default()
            },
        )
        .await
        .unwrap();
    assert!(delta.delta);
    assert_eq!(titles(&delta.boards[0].columns[0].cards), ["Two"]);
}
