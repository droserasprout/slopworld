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
            "INSERT INTO runs (id, project, flow, entry, inputs, trigger, key, mode, status, started_ms, updated_ms)
             VALUES (?1, 'p', 'deliver', 'h', '{}', '{}', 'wt1', 'on', ?2, 0, 0)",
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
        "INSERT INTO runs (id, project, flow, entry, inputs, trigger, mode, status, started_ms, updated_ms)
         VALUES ('r1', 'p', 'deliver', 'h', '{}', '{}', 'on', 'cancelled', 0, 0)",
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

#[test]
fn a_journal_from_before_paths_gains_the_column_once_and_keeps_its_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(FILE_NAME);
    let db = open(&path).expect("open");
    db.execute_batch(
        "ALTER TABLE journal DROP COLUMN path;
         INSERT INTO sources VALUES ('h', 'p', 'd.star', '', 0);
         INSERT INTO runs (id, project, flow, entry, inputs, trigger, mode, status, started_ms, updated_ms)
         VALUES ('r1', 'p', 'd', 'h', '{}', '{}', 'on', 'running', 0, 0);
         INSERT INTO journal (run, idx, name, args, state, line, started_ms)
         VALUES ('r1', 0, 'notify.host', '{}', 'started', 20, 0);",
    )
    .expect("an older journal");
    drop(db);
    for _ in 0..2 {
        let db = open(&path).expect("open again");
        let row: (Option<String>, i64) = db
            .query_row("SELECT path, line FROM journal", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("the row");
        assert_eq!(row, (None, 20));
    }
}
