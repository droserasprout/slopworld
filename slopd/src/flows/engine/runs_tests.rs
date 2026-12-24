use std::path::Path;

use serde_json::json;

use super::*;
use crate::flows::store::{FILE_NAME, open};

fn new_run(db: &Connection, id: &str, key: Option<&str>) -> NewRun {
    let entry = put_source(db, "p", "deliver.star", "flow text", 10).expect("source");
    let lib = put_source(db, "p", "lib.star", "lib text", 10).expect("lib");
    NewRun {
        id: id.to_owned(),
        project: "p".to_owned(),
        flow: "deliver".to_owned(),
        entry,
        loads: BTreeMap::from([("lib.star".to_owned(), lib)]),
        inputs: json!({"worktree": {"$type": "Worktree", "id": "w1"}}),
        trigger: RunTrigger::Start {
            by: crate::flows::events::Actor::Host,
        },
        key: key.map(str::to_owned),
        subject: Some(json!({"$ref": "worktree", "id": "w1"})),
        mode: FlowMode::On,
        parent: None,
        depth: 1,
        now_ms: 100,
    }
}

fn create(db: &mut Connection, id: &str, key: Option<&str>) -> Result<Created> {
    let run = new_run(db, id, key);
    create_run(db, &run)
}

fn database(dir: &Path) -> Connection {
    open(&dir.join(FILE_NAME)).expect("open")
}

fn call(name: &str) -> Call {
    Call {
        name: name.to_owned(),
        args: json!({"n": 1}),
    }
}

#[test]
fn sources_are_stored_once_by_hash() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(dir.path());
    let a = put_source(&db, "p", "a.star", "text", 1).unwrap();
    let b = put_source(&db, "p", "b.star", "text", 2).unwrap();
    assert_eq!(a, b);
    assert_eq!(a, sha256_hex("text"));
    assert_eq!(load_source(&db, &a).unwrap().as_deref(), Some("text"));
    assert_eq!(load_source(&db, "missing").unwrap(), None);
}

#[test]
fn a_created_run_reads_back_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let run = new_run(&db, "r1", Some("w1"));
    assert_eq!(create_run(&mut db, &run).unwrap(), Created::Run);
    let row = load_run(&db, "r1").unwrap().expect("row");
    assert_eq!(row.id, "r1");
    assert_eq!(row.entry, run.entry);
    assert_eq!(row.loads, run.loads);
    assert_eq!(row.inputs, run.inputs);
    assert_eq!(row.trigger, run.trigger);
    assert_eq!(row.key.as_deref(), Some("w1"));
    assert_eq!(row.subject, run.subject);
    assert_eq!(row.mode, FlowMode::On);
    assert_eq!(row.status, RunStatus::Running);
    assert_eq!(
        (row.started_ms, row.updated_ms, row.finished_ms),
        (100, 100, None)
    );
    assert_eq!(load_run(&db, "nope").unwrap(), None);

    let (entry, sources) = run_sources(&db, &row).unwrap();
    assert_eq!(entry, "deliver.star");
    assert_eq!(
        sources.get("deliver.star").map(String::as_str),
        Some("flow text")
    );
    assert_eq!(
        sources.get("lib.star").map(String::as_str),
        Some("lib text")
    );
}

#[test]
fn a_live_key_is_refused_naming_its_holder_until_the_run_ends() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let first = new_run(&db, "r1", Some("w1"));
    create_run(&mut db, &first).unwrap();
    assert_eq!(
        create(&mut db, "r2", Some("w1")).unwrap(),
        Created::KeyHeld {
            run: "r1".to_owned()
        }
    );
    assert_eq!(create(&mut db, "r3", Some("w2")).unwrap(), Created::Run);
    assert_eq!(create(&mut db, "r4", None).unwrap(), Created::Run);
    assert_eq!(create(&mut db, "r5", None).unwrap(), Created::Run);
    finish_run(
        &mut db,
        "r1",
        &Finish::Done(json!(1)),
        Settle::Lane { unexecuted: None },
        200,
    )
    .unwrap();
    assert_eq!(create(&mut db, "r2", Some("w1")).unwrap(), Created::Run);
    // A duplicate id is its own outcome, not a key conflict.
    assert_eq!(create(&mut db, "r2", Some("w9")).unwrap(), Created::IdTaken);
}

#[test]
fn a_held_key_is_refused_before_the_caps_with_its_holder() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let caps = Caps {
        live_runs: 1,
        runs_per_minute: 1,
    };
    let first = new_run(&db, "r1", Some("w1"));
    assert_eq!(
        admit_run(&mut db, &first, caps).unwrap(),
        Admitted::Created(Created::Run)
    );
    // Both caps are full; the same key still names its holder rather than a limit.
    let second = new_run(&db, "r2", Some("w1"));
    assert_eq!(
        admit_run(&mut db, &second, caps).unwrap(),
        Admitted::Created(Created::KeyHeld {
            run: "r1".to_owned()
        })
    );
    // Another key meets the live cap.
    let other = new_run(&db, "r3", Some("w2"));
    assert_eq!(
        admit_run(&mut db, &other, caps).unwrap(),
        Admitted::LiveCap { live: 1 }
    );
}

#[test]
fn the_journal_keeps_one_call_in_flight_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    assert!(
        record_started(&mut db, "r1", 1, &call("a"), None, 1).is_err(),
        "gap"
    );
    let place = Place {
        path: "lib.star".to_owned(),
        line: 3,
    };
    record_started(&mut db, "r1", 0, &call("a"), Some(&place), 1).unwrap();
    assert!(
        record_started(&mut db, "r1", 1, &call("b"), None, 1).is_err(),
        "in flight"
    );
    record_finished(&db, "r1", 0, &Outcome::Value(json!({"ok": true})), 2).unwrap();
    assert!(
        record_finished(&db, "r1", 0, &Outcome::Value(json!(1)), 2).is_err(),
        "twice"
    );
    record_started(&mut db, "r1", 1, &call("b"), None, 3).unwrap();
    record_skipped(&db, "r1", 1, 4).unwrap();
    record_started(&mut db, "r1", 2, &call("c"), None, 5).unwrap();
    record_finished(&db, "r1", 2, &Outcome::Error("no".to_owned()), 6).unwrap();

    let journal = load_journal(&db, "r1").unwrap();
    assert_eq!(journal.len(), 3);
    assert_eq!(journal[0].call, call("a"));
    assert_eq!(journal[0].state, JournalState::Finished);
    assert_eq!(
        journal[0].outcome,
        Some(Outcome::Value(json!({"ok": true})))
    );
    assert_eq!(journal[0].place, Some(place));
    assert_eq!(journal[1].place, None);
    assert_eq!(
        (journal[0].started_ms, journal[0].finished_ms),
        (1, Some(2))
    );
    assert_eq!(journal[1].state, JournalState::Skipped);
    assert_eq!(journal[1].outcome, None);
    assert_eq!(journal[2].outcome, Some(Outcome::Error("no".to_owned())));
    assert!(record_skipped(&db, "r1", 5, 7).is_err());
}

#[test]
fn a_restart_sees_live_runs_waits_and_an_uncertain_call() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut db = database(dir.path());
        create(&mut db, "r1", Some("w1")).unwrap();
        create(&mut db, "r2", None).unwrap();
        create(&mut db, "r3", None).unwrap();
        finish_run(
            &mut db,
            "r3",
            &Finish::Failed("boom".to_owned()),
            Settle::Lane { unexecuted: None },
            150,
        )
        .unwrap();
        record_started(&mut db, "r1", 0, &call("worker.spawn"), None, 1).unwrap();
        record_started(&mut db, "r2", 0, &call("task.send"), None, 1).unwrap();
        record_finished(&db, "r2", 0, &Outcome::Value(json!({})), 2).unwrap();
        set_status(&db, "r2", RunStatus::Waiting, 3).unwrap();
        park_wait(
            &db,
            "r2",
            &Wait {
                idx: 1,
                spec: WaitSpec::Task {
                    task: "t1".to_owned(),
                    gated: true,
                },
                effect: json!({"task": "t1"}),
                deadline_ms: Some(1000),
                since_ms: 3,
            },
        )
        .unwrap();
        save_position(&mut db, Outbox::Board, 42).unwrap();
        // Dropped without any shutdown step: a crash.
    }
    let db = database(dir.path());
    let live: Vec<String> = list_live_runs(&db)
        .unwrap()
        .runs
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(live, vec!["r1".to_owned(), "r2".to_owned()]);
    let journal = load_journal(&db, "r1").unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].state, JournalState::Started);
    assert_eq!(
        journal[0].outcome, None,
        "uncertain: started without an outcome"
    );
    let wait = load_wait(&db, "r2").unwrap().expect("wait survives");
    assert_eq!(wait.idx, 1);
    assert_eq!(wait.effect, json!({"task": "t1"}));
    assert_eq!(read_position(&db, Outbox::Board).unwrap(), 42);
    assert_eq!(
        load_run(&db, "r3").unwrap().unwrap().error.as_deref(),
        Some("boom")
    );
}

#[test]
fn waits_park_replace_list_and_clear() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    for id in ["r1", "r2", "r3"] {
        create(&mut db, id, None).unwrap();
    }
    let wait = |idx, deadline_ms| Wait {
        idx,
        spec: WaitSpec::Sleep,
        effect: Json::Null,
        deadline_ms,
        since_ms: 5,
    };
    park_wait(&db, "r1", &wait(0, None)).unwrap();
    park_wait(&db, "r2", &wait(0, Some(50))).unwrap();
    park_wait(&db, "r3", &wait(0, Some(10))).unwrap();
    park_wait(&db, "r1", &wait(4, Some(70))).unwrap();
    let order: Vec<(String, usize)> = list_waits(&db)
        .unwrap()
        .into_iter()
        .map(|(run, wait)| (run, wait.idx))
        .collect();
    assert_eq!(
        order,
        vec![
            ("r3".to_owned(), 0),
            ("r2".to_owned(), 0),
            ("r1".to_owned(), 4)
        ]
    );
    assert!(clear_wait(&db, "r1").unwrap());
    assert!(
        !clear_wait(&db, "r1").unwrap(),
        "clearing twice is harmless"
    );
    assert_eq!(load_wait(&db, "r1").unwrap(), None);
    // Finishing a run drops its wait.
    finish_run(
        &mut db,
        "r2",
        &Finish::Cancelled("by host".to_owned()),
        Settle::Lane { unexecuted: None },
        9,
    )
    .unwrap();
    assert_eq!(load_wait(&db, "r2").unwrap(), None);
}

#[test]
fn statuses_move_between_live_states_and_finished_runs_stay_finished() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    set_status(&db, "r1", RunStatus::NeedsYou, 5).unwrap();
    assert_eq!(
        load_run(&db, "r1").unwrap().unwrap().status,
        RunStatus::NeedsYou
    );
    assert!(
        set_status(&db, "r1", RunStatus::Done, 6).is_err(),
        "final statuses finish"
    );
    count_evaluation(&db, "r1", 6).unwrap();
    count_evaluation(&db, "r1", 7).unwrap();
    finish_run(
        &mut db,
        "r1",
        &Finish::Done(json!({"ok": true})),
        Settle::Lane { unexecuted: None },
        8,
    )
    .unwrap();
    let row = load_run(&db, "r1").unwrap().unwrap();
    assert_eq!(row.status, RunStatus::Done);
    assert_eq!(row.result, Some(json!({"ok": true})));
    assert_eq!(row.evaluations, 2);
    assert_eq!((row.updated_ms, row.finished_ms), (8, Some(8)));
    assert!(set_status(&db, "r1", RunStatus::Running, 9).is_err());
    assert!(
        finish_run(
            &mut db,
            "r1",
            &Finish::Failed("late".to_owned()),
            Settle::Lane { unexecuted: None },
            9
        )
        .is_err()
    );
    assert!(count_evaluation(&db, "missing", 9).is_err());
}

#[test]
fn log_lines_append_in_order_across_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    append_log(&mut db, "r1", &["a".to_owned(), "b".to_owned()], 1).unwrap();
    append_log(&mut db, "r1", &[], 2).unwrap();
    append_log(&mut db, "r1", &["c".to_owned()], 3).unwrap();
    let log = read_log(&db, "r1").unwrap();
    let lines: Vec<(u64, &str)> = log.iter().map(|l| (l.seq, l.line.as_str())).collect();
    assert_eq!(lines, vec![(0, "a"), (1, "b"), (2, "c")]);
    assert_eq!(log[2].at_ms, 3);
}

#[test]
fn positions_default_to_zero_and_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    assert_eq!(read_position(&db, Outbox::Workspace).unwrap(), 0);
    save_position(&mut db, Outbox::Workspace, 7).unwrap();
    save_position(&mut db, Outbox::Workspace, 9).unwrap();
    assert_eq!(read_position(&db, Outbox::Workspace).unwrap(), 9);
    assert_eq!(read_position(&db, Outbox::Board).unwrap(), 0);
}

#[test]
fn starts_count_within_a_window_and_prune() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(dir.path());
    for at in [10, 20, 30] {
        record_start(&db, "p", "deliver", Counter::Run, at).unwrap();
    }
    record_start(&db, "p", "deliver", Counter::Worker, 25).unwrap();
    record_start(&db, "p", "other", Counter::Run, 25).unwrap();
    assert_eq!(
        count_starts(&db, "p", "deliver", Counter::Run, 20).unwrap(),
        2
    );
    assert_eq!(
        count_starts(&db, "p", "deliver", Counter::Worker, 0).unwrap(),
        1
    );
    assert_eq!(prune_counters(&db, 25).unwrap(), 2);
    assert_eq!(
        count_starts(&db, "p", "deliver", Counter::Run, 0).unwrap(),
        1
    );
}

#[test]
fn missing_pinned_sources_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    let mut row = load_run(&db, "r1").unwrap().unwrap();
    row.loads.insert("gone.star".to_owned(), "0".repeat(64));
    let error = run_sources(&db, &row).unwrap_err();
    assert!(error.to_string().contains("gone.star"), "{error}");
}

#[test]
fn run_ids_are_short_hex() {
    let id = new_run_id();
    assert_eq!(id.len(), 8);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn late_writes_after_cancellation_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    record_started(&mut db, "r1", 0, &call("a"), None, 1).unwrap();
    park_wait(
        &db,
        "r1",
        &Wait {
            idx: 0,
            spec: WaitSpec::Sleep,
            effect: Json::Null,
            deadline_ms: None,
            since_ms: 1,
        },
    )
    .unwrap();
    append_log(&mut db, "r1", &["before".to_owned()], 1).unwrap();
    count_evaluation(&db, "r1", 1).unwrap();
    // The user cancels while call 0 executes; the delayed step then tries to go on.
    finish_run(
        &mut db,
        "r1",
        &Finish::Cancelled("by host".to_owned()),
        Settle::Lane { unexecuted: None },
        2,
    )
    .unwrap();

    let late = Wait {
        idx: 0,
        spec: WaitSpec::Sleep,
        effect: Json::Null,
        deadline_ms: None,
        since_ms: 3,
    };
    let refusals = [
        record_finished(&db, "r1", 0, &Outcome::Value(json!(1)), 3).unwrap_err(),
        record_skipped(&db, "r1", 0, 3).unwrap_err(),
        record_started(&mut db, "r1", 1, &call("b"), None, 3).unwrap_err(),
        park_wait(&db, "r1", &late).unwrap_err(),
        append_log(&mut db, "r1", &["after".to_owned()], 3).unwrap_err(),
        count_evaluation(&db, "r1", 3).unwrap_err(),
        record_started(&mut db, "missing", 0, &call("a"), None, 3).unwrap_err(),
    ];
    for error in refusals {
        assert!(error.to_string().ends_with("is not live"), "{error:#}");
    }

    let journal = load_journal(&db, "r1").unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(
        (journal[0].state, journal[0].outcome.clone()),
        (JournalState::Started, None)
    );
    assert_eq!(load_wait(&db, "r1").unwrap(), None);
    let log: Vec<String> = read_log(&db, "r1")
        .unwrap()
        .into_iter()
        .map(|l| l.line)
        .collect();
    assert_eq!(log, vec!["before".to_owned()]);
    let row = load_run(&db, "r1").unwrap().unwrap();
    assert_eq!(
        (row.status, row.evaluations, row.updated_ms),
        (RunStatus::Cancelled, 1, 2)
    );
}

#[test]
fn float_arguments_and_outcomes_read_back_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    let ratios: Vec<f64> = (1..300)
        .flat_map(|a| (1..60).map(move |b| f64::from(a) / f64::from(b)))
        .collect();
    let value = json!({"ratio": 1.0 / 11.0, "ratios": ratios});
    let call = Call {
        name: "prompt".to_owned(),
        args: value.clone(),
    };
    record_started(&mut db, "r1", 0, &call, None, 1).unwrap();
    record_finished(&db, "r1", 0, &Outcome::Value(value.clone()), 2).unwrap();
    let journal = load_journal(&db, "r1").unwrap();
    assert_eq!(journal[0].call.args, value);
    assert_eq!(journal[0].outcome, Some(Outcome::Value(value)));
    let read: Vec<f64> = journal[0].call.args["ratios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect();
    assert_eq!(read, ratios, "bit-exact f64s");
}

#[test]
fn a_taken_run_id_is_a_distinct_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    assert_eq!(create(&mut db, "r1", Some("w1")).unwrap(), Created::Run);
    // Same id, other key: the primary key refuses it, not the live-key index.
    assert_eq!(create(&mut db, "r1", Some("w2")).unwrap(), Created::IdTaken);
    finish_run(
        &mut db,
        "r1",
        &Finish::Done(json!(1)),
        Settle::Lane { unexecuted: None },
        5,
    )
    .unwrap();
    assert_eq!(
        create(&mut db, "r1", None).unwrap(),
        Created::IdTaken,
        "finished too"
    );
    // The caller retries with a fresh id.
    assert_eq!(
        create(&mut db, &new_run_id(), Some("w2")).unwrap(),
        Created::Run
    );
    assert_eq!(
        load_run(&db, "r1").unwrap().unwrap().key.as_deref(),
        Some("w1")
    );
}

#[test]
fn a_malformed_live_run_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    for id in ["r1", "r2", "r3"] {
        create(&mut db, id, None).unwrap();
    }
    db.execute("UPDATE runs SET inputs = '{not json' WHERE id = 'r2'", [])
        .unwrap();
    db.execute("UPDATE runs SET depth = 'deep' WHERE id = 'r3'", [])
        .unwrap();
    let live = list_live_runs(&db).unwrap();
    let ids: Vec<&str> = live.runs.iter().map(|run| run.id.as_str()).collect();
    assert_eq!(ids, vec!["r1"]);
    let broken: Vec<&str> = live.broken.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(broken, vec!["r2", "r3"]);
    assert!(
        live.broken[0].1.contains("malformed inputs"),
        "{}",
        live.broken[0].1
    );
    // The engine can still fail the broken run.
    finish_run(
        &mut db,
        "r2",
        &Finish::Failed("unreadable run".to_owned()),
        Settle::Lane { unexecuted: None },
        9,
    )
    .unwrap();
    assert_eq!(list_live_runs(&db).unwrap().broken.len(), 1);
}

#[test]
fn oversized_arguments_are_refused_and_oversized_results_recorded_as_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    let big = Call {
        name: "prompt".to_owned(),
        args: json!({"text": "x".repeat(MAX_VALUE_BYTES)}),
    };
    let refused = record_started(&mut db, "r1", 0, &big, None, 1).unwrap_err();
    assert!(
        refused.to_string().ends_with("arguments larger than 1 MiB"),
        "{refused}"
    );
    assert!(load_journal(&db, "r1").unwrap().is_empty());

    record_started(&mut db, "r1", 0, &call("a"), None, 1).unwrap();
    let huge = Outcome::Value(json!("x".repeat(MAX_VALUE_BYTES)));
    record_finished(&db, "r1", 0, &huge, 2).unwrap();
    let journal = load_journal(&db, "r1").unwrap();
    assert_eq!(
        journal[0].outcome,
        Some(Outcome::Error("the result larger than 1 MiB".to_owned()))
    );
}

#[test]
fn a_step_write_that_fails_midway_leaves_nothing_behind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "r1", None).expect("create");
    record_started(&mut db, "r1", 0, &call("ask.host"), None, 200).expect("started");
    db.execute_batch(
        "CREATE TEMP TRIGGER crash BEFORE UPDATE OF status ON runs
         BEGIN SELECT RAISE(ABORT, 'crashed'); END;",
    )
    .expect("trigger");
    let wait = Wait {
        idx: 0,
        spec: WaitSpec::Decision {
            decision: "d1".to_owned(),
        },
        effect: json!(null),
        deadline_ms: None,
        since_ms: 200,
    };
    assert!(park(&mut db, "r1", &wait, RunStatus::NeedsYou, false, 200).is_err());
    assert_eq!(
        load_wait(&db, "r1").expect("wait"),
        None,
        "no wait without its status"
    );

    db.execute_batch("DROP TRIGGER crash").expect("drop");
    park(&mut db, "r1", &wait, RunStatus::NeedsYou, false, 200).expect("park");
    db.execute_batch(
        "CREATE TEMP TRIGGER crash BEFORE UPDATE OF status ON runs
         BEGIN SELECT RAISE(ABORT, 'crashed'); END;",
    )
    .expect("trigger");
    assert!(end_wait(&mut db, "r1", 0, &Outcome::Value(json!(1)), 300).is_err());
    assert_eq!(
        load_journal(&db, "r1").expect("journal")[0].state,
        JournalState::Started
    );
    assert!(load_wait(&db, "r1").expect("wait").is_some());
    assert!(skip_call(&mut db, "r1", 0, &[], 300).is_err());
    assert!(reopen(&mut db, "r1", 300).is_err());
    assert!(
        load_wait(&db, "r1").expect("wait").is_some(),
        "the wait stays with its status"
    );
}

#[test]
fn cancelling_marks_the_run_s_cleanup_pending_in_the_same_transaction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "r1", None).expect("create");
    create(&mut db, "r2", None).expect("create");
    finish_run(
        &mut db,
        "r1",
        &Finish::Failed("no".to_owned()),
        Settle::Lane { unexecuted: None },
        300,
    )
    .expect("fail");
    finish_run(
        &mut db,
        "r2",
        &Finish::Cancelled("cancelled by host".to_owned()),
        Settle::Lane { unexecuted: None },
        300,
    )
    .expect("cancel");
    assert_eq!(
        crate::flows::store::pending_cleanups(&db).expect("list"),
        ["r2"]
    );
}

// ── Removing ended runs ──

/// Ends `id` from its lane, with nothing of it open.
fn end(db: &mut Connection, id: &str, finish: &Finish) {
    finish_run(db, id, finish, Settle::Lane { unexecuted: None }, 300).expect("finish");
}

fn done() -> Finish {
    Finish::Done(json!(null))
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|id| (*id).to_owned()).collect()
}

/// Rows of `table` whose `column` names `run`.
fn rows_of(db: &Connection, table: &str, column: &str, run: &str) -> i64 {
    db.query_row(
        &format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1"),
        [run],
        |row| row.get(0),
    )
    .expect("count")
}

#[test]
fn ended_runs_of_every_status_are_removed_with_all_they_stored() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let endings = [
        ("done", done()),
        ("failed", Finish::Failed("no".to_owned())),
        (
            "cancelled",
            Finish::Cancelled("cancelled by host".to_owned()),
        ),
        ("other", done()),
    ];
    for (id, finish) in &endings {
        create(&mut db, id, None).unwrap();
        record_started(&mut db, id, 0, &call("task.get"), None, 110).unwrap();
        append_log(&mut db, id, &["a line".to_owned()], 120).unwrap();
        db.execute(
            "INSERT INTO reservations (run_id, idx, attempt, project, flow, state, created_ms)
             VALUES (?1, 0, 0, 'p', 'deliver', 'bound', 120)",
            [id],
        )
        .unwrap();
        end(&mut db, id, finish);
        // The lane finished a cancelled run's cleanup.
        db.execute("DELETE FROM cleanups WHERE run_id = ?1", [id])
            .unwrap();
    }

    let asked = ids(&["done", "failed", "cancelled", "unknown", "done"]);
    let removal = remove_runs(&mut db, &asked).unwrap();
    assert_eq!(removal.removed, ["done", "failed", "cancelled"]);
    assert!(removal.kept.is_empty(), "{:?}", removal.kept);
    for id in ["done", "failed", "cancelled"] {
        assert_eq!(load_run(&db, id).unwrap(), None);
        for (table, column) in [
            ("journal", "run"),
            ("run_log", "run"),
            ("reservations", "run_id"),
        ] {
            assert_eq!(rows_of(&db, table, column, id), 0, "{table} of {id}");
        }
    }
    assert!(load_run(&db, "other").unwrap().is_some());
    assert_eq!(load_journal(&db, "other").unwrap().len(), 1);
    assert_eq!(read_log(&db, "other").unwrap().len(), 1);

    let again = remove_runs(&mut db, &asked).unwrap();
    assert_eq!(again, Removal::default(), "a repeated request does nothing");
}

#[test]
fn runs_still_needed_are_kept_with_a_reason_while_the_rest_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    for id in ["live", "cleaning", "plain"] {
        create(&mut db, id, None).unwrap();
    }
    let mut child = new_run(&db, "child", None);
    child.parent = Some("live".to_owned());
    create_run(&mut db, &child).unwrap();
    park_wait(
        &db,
        "live",
        &Wait {
            idx: 0,
            spec: WaitSpec::Run {
                run: "child".to_owned(),
            },
            effect: Json::Null,
            deadline_ms: None,
            since_ms: 150,
        },
    )
    .unwrap();
    end(
        &mut db,
        "cleaning",
        &Finish::Cancelled("cancelled by host".to_owned()),
    );
    end(&mut db, "child", &done());
    end(&mut db, "plain", &done());

    let removal = remove_runs(
        &mut db,
        &ids(&["live", "cleaning", "child", "plain", "live"]),
    )
    .unwrap();
    assert_eq!(removal.removed, ["plain"]);
    let kept: Vec<_> = removal
        .kept
        .iter()
        .map(|(id, kept)| (id.as_str(), kept.to_string()))
        .collect();
    assert_eq!(
        kept,
        [
            ("live", "is still running".to_owned()),
            ("cleaning", "is still cleaning up".to_owned()),
            (
                "child",
                "is still needed: run live may still read its result".to_owned()
            ),
        ]
    );
    for id in ["live", "cleaning", "child"] {
        assert!(load_run(&db, id).unwrap().is_some(), "{id}");
    }
    assert!(load_wait(&db, "live").unwrap().is_some());
    assert_eq!(
        crate::flows::store::pending_cleanups(&db).unwrap(),
        ["cleaning"]
    );
}

#[test]
fn a_parent_and_its_child_are_removed_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    for order in [["parent", "child"], ["child", "parent"]] {
        create(&mut db, "parent", None).unwrap();
        let mut child = new_run(&db, "child", None);
        child.parent = Some("parent".to_owned());
        create_run(&mut db, &child).unwrap();
        end(&mut db, "child", &done());
        end(&mut db, "parent", &done());
        let removal = remove_runs(&mut db, &ids(&order)).unwrap();
        assert_eq!(removal.removed, order);
        assert!(removal.detached.is_empty(), "the child went too");
    }
}

#[test]
fn a_child_outlives_its_removed_parent_even_while_live() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "parent", None).unwrap();
    let mut child = new_run(&db, "child", None);
    child.parent = Some("parent".to_owned());
    create_run(&mut db, &child).unwrap();
    end(&mut db, "parent", &done());
    let removal = remove_runs(&mut db, &ids(&["parent"])).unwrap();
    assert_eq!(removal.removed, ["parent"]);
    assert_eq!(removal.detached, ["child"], "its row changed");
    let row = load_run(&db, "child").unwrap().expect("child");
    assert_eq!((row.parent, row.status), (None, RunStatus::Running));
}

#[test]
fn a_decision_outlives_the_run_that_asked_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    db.execute(
        "INSERT INTO decisions (id, project, asker, run, idx, thread, title, body, state, created_ms)
         VALUES ('d1', 'p', '{}', 'r1', 0, 't', 'Land?', '', 'answered', 120)",
        [],
    )
    .unwrap();
    end(&mut db, "r1", &done());
    remove_runs(&mut db, &ids(&["r1"])).unwrap();
    let kept: (String, Option<String>) = db
        .query_row(
            "SELECT title, run FROM decisions WHERE id = 'd1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(kept, ("Land?".to_owned(), None));
}

#[test]
fn an_unreadable_ended_run_can_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    create(&mut db, "r1", None).unwrap();
    end(&mut db, "r1", &Finish::Failed("unreadable".to_owned()));
    db.execute("UPDATE runs SET inputs = '{' WHERE id = 'r1'", [])
        .unwrap();
    load_run(&db, "r1").unwrap_err();
    assert_eq!(remove_runs(&mut db, &ids(&["r1"])).unwrap().removed, ["r1"]);
}

#[test]
fn removing_runs_frees_no_start_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let caps = Caps {
        live_runs: 5,
        runs_per_minute: 1,
    };
    let first = new_run(&db, "r1", None);
    assert_eq!(
        admit_run(&mut db, &first, caps).unwrap(),
        Admitted::Created(Created::Run)
    );
    end(&mut db, "r1", &done());
    remove_runs(&mut db, &ids(&["r1"])).unwrap();
    let second = new_run(&db, "r2", None);
    assert_eq!(
        admit_run(&mut db, &second, caps).unwrap(),
        Admitted::RateLimited { started: 1 }
    );
}

#[test]
fn a_removed_runs_trigger_is_kept_only_until_nothing_reads_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database(dir.path());
    let event = |seq| RunTrigger::Event {
        outbox: Outbox::Board,
        seq,
        kind: "card.moved".to_owned(),
    };
    let firing = |at_ms| RunTrigger::Schedule { at_ms };
    save_position(&mut db, Outbox::Board, 4).unwrap();
    // The other outbox and another flow's schedule are behind, and decide nothing here.
    save_position(&mut db, Outbox::Workspace, 0).unwrap();
    save_schedule_mark(&mut db, "p/deliver_late#x", 0).unwrap();
    save_schedule_mark(&mut db, "p/deliver#hourly", 4).unwrap();
    save_schedule_mark(&mut db, "p/deliver#daily", 9).unwrap();
    let triggers = [event(4), event(5), firing(4), firing(5)];
    for (n, trigger) in triggers.iter().enumerate() {
        let id = format!("r{n}");
        let mut run = new_run(&db, &id, None);
        run.trigger = trigger.clone();
        create_run(&mut db, &run).unwrap();
        end(&mut db, &id, &done());
    }
    remove_runs(&mut db, &ids(&["r0", "r1", "r2", "r3"])).unwrap();

    let caps = Caps {
        live_runs: 5,
        runs_per_minute: 50,
    };
    let again = |db: &mut Connection, id: &str, trigger: RunTrigger| {
        let mut run = new_run(db, id, None);
        run.trigger = trigger;
        admit_run(db, &run, caps).unwrap()
    };
    assert_eq!(again(&mut db, "e", event(5)), Admitted::DuplicateRemoved);
    assert_eq!(again(&mut db, "s", firing(5)), Admitted::DuplicateRemoved);
    let kept = |db: &Connection| -> i64 {
        db.query_row("SELECT COUNT(*) FROM fired", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(kept(&db), 2, "those passed already are not kept");

    save_position(&mut db, Outbox::Board, 5).unwrap();
    assert_eq!(kept(&db), 1, "the event passed");
    drop_schedule_mark(&mut db, "p/deliver#hourly").unwrap();
    assert_eq!(kept(&db), 0, "no schedule of the flow is before the firing");
}
