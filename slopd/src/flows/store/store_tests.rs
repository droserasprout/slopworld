use super::*;

#[test]
fn schema_is_idempotent_and_enforces_one_live_run_per_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(FILE_NAME);
    drop(open(&path).expect("first open"));
    let db = open(&path).expect("second open");
    db.execute("INSERT INTO sources VALUES ('h', 'p', 'd.star', '', 0)", [])
        .expect("source");
    let insert = |id: &str, status: &str| {
        db.execute(
            "INSERT INTO runs (id, project, flow, entry, inputs, trigger, key, owner, mode, status, started_ms, updated_ms)
             VALUES (?1, 'p', 'deliver', 'h', '{}', '{}', 'wt1', '{}', 'on', ?2, 0, 0)",
            [id, status],
        )
    };
    insert("r1", RunStatus::Waiting.as_str()).expect("first live run");
    assert!(
        insert("r2", RunStatus::Running.as_str()).is_err(),
        "second live run with the same key"
    );
    insert("r3", RunStatus::Done.as_str()).expect("finished runs do not hold the key");
}

#[test]
fn text_enums_round_trip() {
    for status in [
        RunStatus::Running,
        RunStatus::NeedsYou,
        RunStatus::Cancelled,
    ] {
        assert_eq!(RunStatus::parse(status.as_str()), Some(status));
    }
    assert!(!RunStatus::Failed.is_live());
    assert_eq!(FlowMode::parse("dry_run"), Some(FlowMode::DryRun));
}

#[test]
fn a_pending_cleanup_clears_only_at_the_generation_an_attempt_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = open(&dir.path().join(FILE_NAME)).expect("open");
    db.execute("INSERT INTO sources VALUES ('h', 'p', 'd.star', '', 0)", [])
        .expect("source");
    db.execute(
        "INSERT INTO runs (id, project, flow, entry, inputs, trigger, owner, mode, status, started_ms, updated_ms)
         VALUES ('r1', 'p', 'deliver', 'h', '{}', '{}', '{}', 'on', 'cancelled', 0, 0)",
        [],
    )
    .expect("run");
    assert_eq!(pending_cleanup(&db, "r1").expect("read"), None);

    add_cleanup(&db, "r1", 5).expect("add");
    add_cleanup(&db, "r1", 6).expect("adding again keeps the mark");
    assert_eq!(pending_cleanup(&db, "r1").expect("read"), Some(0));
    assert_eq!(pending_cleanups(&db).expect("list"), ["r1"]);

    // An attempt read generation 0; another failed meanwhile and bumped it.
    retry_cleanup(&db, "r1", 7).expect("retry");
    assert!(!finish_cleanup(&db, "r1", 0).expect("stale finish"));
    assert_eq!(pending_cleanup(&db, "r1").expect("read"), Some(1));
    assert!(finish_cleanup(&db, "r1", 1).expect("finish"));
    assert!(pending_cleanups(&db).expect("list").is_empty());
    assert!(!finish_cleanup(&db, "r1", 1).expect("finishing twice is harmless"));

    // A retry with no mark left (a call in flight at the cancel returned) marks it again.
    retry_cleanup(&db, "r1", 8).expect("mark again");
    assert_eq!(pending_cleanup(&db, "r1").expect("read"), Some(0));
}

/// A `flows.sqlite3` written before decisions had items (SW-716) gains the item columns
/// when opened, keeping its rows; opening again changes nothing.
#[test]
fn opening_an_older_file_adds_the_decision_item_columns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(FILE_NAME);
    {
        let old = Connection::open(&path).expect("old file");
        old.execute_batch(
            "CREATE TABLE decisions (
                 id TEXT PRIMARY KEY,
                 project TEXT NOT NULL,
                 asker TEXT NOT NULL,
                 run TEXT,
                 idx INTEGER,
                 thread TEXT NOT NULL,
                 title TEXT NOT NULL,
                 body TEXT NOT NULL,
                 about TEXT NOT NULL DEFAULT '[]',
                 choices TEXT NOT NULL DEFAULT '[]',
                 comment TEXT NOT NULL DEFAULT 'none',
                 deadline_ms INTEGER,
                 default_choice TEXT,
                 state TEXT NOT NULL,
                 choice TEXT,
                 answer_comment TEXT,
                 answered_by TEXT,
                 answered_ms INTEGER,
                 created_ms INTEGER NOT NULL
             );
             INSERT INTO decisions (id, project, asker, thread, title, body, state, choice,
                 answered_by, answered_ms, created_ms)
             VALUES ('d1', 'p', '{\"type\":\"host\"}', 'ask:d1', 'Old', '', 'answered', 'yes',
                 'host', 2, 1);",
        )
        .expect("old schema");
    }
    drop(open(&path).expect("first open migrates"));
    let db = open(&path).expect("second open finds the columns");
    let (items, answer_items): (String, Option<String>) = db
        .query_row(
            "SELECT items, answer_items FROM decisions WHERE id='d1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the old row");
    assert_eq!(items, "[]");
    assert_eq!(answer_items, None);
    let added: i64 = db
        .query_row(
            "SELECT count(*) FROM pragma_table_info('decisions')
             WHERE name IN ('items', 'answer_items')",
            [],
            |row| row.get(0),
        )
        .expect("columns");
    assert_eq!(added, 2, "each column is added once");
}
