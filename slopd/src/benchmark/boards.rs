//! Board read scaling. A disposable store is seeded in one transaction with cards shaped
//! like a long-lived board's: a description, a few comments and an activity log each.
//! Reads go through `boards::Store` as the API's would, so they include the transaction,
//! the store's revision checks and encoding-sized replies, not HTTP.
#![expect(
    clippy::expect_used,
    reason = "benchmark fixture validation aborts measurements on unexpected storage failure"
)]

use anyhow::Result;
use prost::Message;
use rusqlite::{Connection, params};

use super::{Scratch, measure};
use crate::application::boards::{Editor, Read, Store};
use crate::shared::wire::{BoardCatalog, BoardEdit};

const DESCRIPTION: usize = 3_000;
const COMMENTS: usize = 3;
const COMMENT: usize = 800;
const ACTIVITY: usize = 10;

pub(super) fn run() -> Result<()> {
    let scratch = Scratch::new("boards")?;
    println!(
        "board fixtures: description={DESCRIPTION} bytes, {COMMENTS} comments of {COMMENT} bytes, {ACTIVITY} activity entries per card"
    );
    for count in [500, 5_000] {
        benchmark_reads(&scratch, count)?;
    }
    Ok(())
}

/// Await a store call from the benchmark's synchronous code on the daemon's runtime.
fn wait<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(future))
}

fn host() -> Editor {
    Editor {
        author: "host".into(),
        actor: crate::application::flow_events::actor("host", None),
        worktrees: Vec::new(),
    }
}

fn projects() -> Vec<(String, String)> {
    vec![("root".to_owned(), "Root".to_owned())]
}

fn seed(path: &std::path::Path, store: &Store, count: usize) -> Result<()> {
    let enable = BoardEdit {
        board: "root".into(),
        text: "Root".into(),
        prefix: "SW".into(),
        action: "enable-board".into(),
        ..Default::default()
    };
    wait(store.run(projects(), Some((enable, host()))))?;
    let mut db = Connection::open(path)?;
    let tx = db.transaction()?;
    let columns: Vec<String> = tx
        .prepare("SELECT id FROM columns WHERE board='root' ORDER BY position")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let description = "d".repeat(DESCRIPTION);
    let comment = "c".repeat(COMMENT);
    for index in 0..count {
        let id = format!("card-{index}");
        let column = columns
            .get(index % columns.len())
            .expect("a new board has columns");
        tx.execute(
            "INSERT INTO cards(id,public_key,col,position,title,description) VALUES(?,?,?,?,?,?)",
            params![
                id,
                format!("SW-{}", index + 1),
                column,
                i64::try_from(index)?,
                format!("Card {index}"),
                description
            ],
        )?;
        for _ in 0..COMMENTS {
            tx.execute(
                "INSERT INTO comments(card,author,text) VALUES(?,'host',?)",
                params![id, comment],
            )?;
        }
        for step in 0..ACTIVITY {
            tx.execute(
                "INSERT INTO card_activity(card,author,text) VALUES(?,'host',?)",
                params![id, format!("Moved: Backlog → Step {step}")],
            )?;
        }
    }
    tx.execute(
        "UPDATE board_counters SET issued=? WHERE owner='root'",
        [i64::try_from(count)?],
    )?;
    tx.execute(
        "UPDATE cards SET changed=(SELECT counter FROM board_revision)",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

fn read(store: &Store, request: &Read) -> BoardCatalog {
    wait(store.read(projects(), request.clone())).expect("board read")
}

fn benchmark_reads(scratch: &Scratch, count: usize) -> Result<()> {
    let path = scratch.0.join(format!("boards-{count}.sqlite3"));
    let store = Store::new(path.clone());
    seed(&path, &store, count)?;
    let held = read(&store, &Read::default()).revision;
    let comment = BoardEdit {
        board: "root".into(),
        action: "comment".into(),
        card: "SW-1".into(),
        text: "One more".into(),
        ..Default::default()
    };
    wait(store.run(projects(), Some((comment, host()))))?;

    let cases = [
        ("full", Read::default()),
        (
            "summary",
            Read {
                summary: true,
                ..Read::default()
            },
        ),
        (
            "delta of one card",
            Read {
                known: Some(held),
                delta: true,
                summary: true,
                ..Read::default()
            },
        ),
        (
            "one card",
            Read {
                cards: vec!["SW-1".into()],
                archived: true,
                ..Read::default()
            },
        ),
    ];
    for (name, request) in &cases {
        let bytes = read(&store, request).encoded_len();
        println!("board {name} read {count} cards: {bytes} bytes");
        measure(&format!("board {name} read {count} cards"), |_| {
            read(&store, request).boards.len()
        });
    }
    Ok(())
}
