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
