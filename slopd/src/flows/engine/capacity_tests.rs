use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::flows::events::Actor;
use crate::flows::store::{FILE_NAME, FlowMode, RunTrigger, open};

use super::super::runs::{Created, Finish, NewRun, Settle, create_run, finish_run, put_source};

fn database(dir: &std::path::Path) -> Connection {
    open(&dir.join(FILE_NAME)).expect("open")
}

fn create(db: &mut Connection, id: &str) {
    let entry = put_source(db, "p", "deliver.star", "flow text", 10).expect("source");
    let run = NewRun {
        id: id.to_owned(),
        project: "p".to_owned(),
        flow: "deliver".to_owned(),
        entry,
        loads: BTreeMap::new(),
        inputs: json!({}),
        trigger: RunTrigger::Start { by: Actor::Host },
        key: None,
        subject: None,
        mode: FlowMode::On,
        parent: None,
        depth: 1,
        now_ms: 100,
    };
    assert_eq!(create_run(db, &run).expect("create"), Created::Run);
}

fn spawn() -> Call {
    Call {
        name: "worker.spawn".to_owned(),
        args: json!({"template": "t"}),
    }
}

fn worker(agent: &str) -> Outcome {
    Outcome::Value(json!({"$type": "Worker", "agent": {"$type": "Agent", "id": agent}}))
}

fn live(run: &str, agent: &str) -> LiveWorker {
    LiveWorker {
        run: run.to_owned(),
        agent: agent.to_owned(),
    }
}

const ONE_LIVE: WorkerCaps = WorkerCaps {
    per_day: None,
    live: Some(1),
};

/// A decision over `seen`, as `step` makes it after reading the reservations and live workers.
fn decide(db: &mut Connection, run: &str, seen: &Snapshot, caps: WorkerCaps) -> Decision {
    decide_new(db, run, 0, &spawn(), None, caps, seen, 200).expect("decide")
}

/// A decision over a snapshot read right before it.
fn decide_now(db: &mut Connection, run: &str, live: Vec<LiveWorker>, caps: WorkerCaps) -> Decision {
    let seen = snapshot(db, live);
    decide(db, run, &seen, caps)
}

fn snapshot(db: &Connection, live: Vec<LiveWorker>) -> Snapshot {
    Snapshot {
        before: open_keys(db, "p", "deliver").expect("keys"),
        live,
    }
}

fn states(db: &Connection) -> Vec<(String, i64, String, Option<String>)> {
    let mut statement = db
        .prepare("SELECT run_id, attempt, state, agent FROM reservations ORDER BY run_id, attempt")
        .expect("prepare");
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("query")
        .collect::<rusqlite::Result<_>>()
        .expect("rows")
}

fn charged(db: &Connection) -> u64 {
    runs::count_starts(db, "p", "deliver", Counter::Worker, 0).expect("count")
}

// Finding 1: a reservation read before the live workers and bound before the decision is a
// live worker, even when the snapshot missed it.
#[test]
fn a_reservation_bound_after_the_live_snapshot_still_counts_as_live() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    create(&mut db, "b");
    assert_eq!(decide_now(&mut db, "a", vec![], ONE_LIVE), Decision::Go);

    // B reads A's reservation and a live snapshot without A's worker; A then records it.
    let seen = snapshot(&db, vec![]);
    runs::record_outcome(&mut db, "a", 0, &worker("id-a"), true, 210).expect("a spawned");
    let decision = decide(&mut db, "b", &seen, ONE_LIVE);
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("1 live workers")),
        "{decision:?}"
    );
}

// Finding 1, deduplicated: a worker visible live while its reservation is still open counts
// once (the decision binds it).
#[test]
fn a_live_worker_whose_spawn_is_still_open_counts_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    create(&mut db, "b");
    let two = WorkerCaps {
        per_day: None,
        live: Some(2),
    };
    assert_eq!(decide_now(&mut db, "a", vec![], two), Decision::Go);
    let seen = snapshot(&db, vec![live("a", "id-a")]);
    assert_eq!(decide(&mut db, "b", &seen, two), Decision::Go);
    assert_eq!(
        states(&db),
        [
            (
                "a".to_owned(),
                0,
                "bound".to_owned(),
                Some("id-a".to_owned())
            ),
            ("b".to_owned(), 0, "open".to_owned(), None),
        ]
    );
    assert_eq!(charged(&db), 1, "charged when bound");
    // A's own outcome later changes nothing more.
    runs::record_outcome(&mut db, "a", 0, &worker("id-a"), true, 220).expect("a spawned");
    assert_eq!(charged(&db), 1);
}

// Finding 3: after a crash, a retry whose original worker is live binds that worker and opens
// its next attempt; a concurrent spawn sees both.
#[test]
fn a_retried_spawn_whose_original_worker_lives_holds_a_new_attempt_beside_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    create(&mut db, "b");
    let two = WorkerCaps {
        per_day: None,
        live: Some(2),
    };
    assert_eq!(decide_now(&mut db, "a", vec![], two), Decision::Go);
    // The daemon crashed after A's worker started: no outcome. The user retries.
    let original = vec![live("a", "id-a")];
    let seen = snapshot(&db, original.clone());
    assert_eq!(
        decide_retry(&mut db, "a", 0, two, &seen, 300).expect("retry"),
        Decision::Go
    );
    assert_eq!(
        states(&db),
        [
            (
                "a".to_owned(),
                0,
                "bound".to_owned(),
                Some("id-a".to_owned())
            ),
            ("a".to_owned(), 1, "open".to_owned(), None),
        ]
    );
    // B: the original worker and A's retry fill live_workers=2.
    let seen = snapshot(&db, original);
    let decision = decide(&mut db, "b", &seen, two);
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("1 live workers and is spawning 1")),
        "{decision:?}"
    );
}

// Finding 4: a refused retry whose original worker exists binds and charges it.
#[test]
fn a_refused_retry_binds_and_charges_its_visible_original_worker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    let caps = WorkerCaps {
        per_day: Some(1),
        live: Some(1),
    };
    assert_eq!(decide_now(&mut db, "a", vec![], caps), Decision::Go);
    runs::set_status(&db, "a", RunStatus::Uncertain, 250).expect("uncertain");
    let seen = snapshot(&db, vec![live("a", "id-a")]);
    let decision = decide_retry(&mut db, "a", 0, caps, &seen, 300).expect("retry");
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("live_workers=1")),
        "{decision:?}"
    );
    assert_eq!(
        states(&db),
        [(
            "a".to_owned(),
            0,
            "bound".to_owned(),
            Some("id-a".to_owned())
        )]
    );
    assert_eq!(charged(&db), 1, "the worker that exists is charged");
    let journal = runs::load_journal(&db, "a").expect("journal");
    assert!(matches!(&journal[0].outcome, Some(Outcome::Error(_))));
    assert_eq!(
        runs::load_run(&db, "a").expect("run").expect("row").status,
        RunStatus::Running
    );

    // Once that worker is gone, the day is still spent.
    create(&mut db, "b");
    let decision = decide_now(&mut db, "b", vec![], caps);
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("workers_per_day=1")),
        "{decision:?}"
    );
}

// A refused retry with no visible original worker releases its attempt: nothing is charged.
#[test]
fn a_refused_retry_without_a_visible_worker_releases_its_attempt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    create(&mut db, "b");
    assert_eq!(decide_now(&mut db, "a", vec![], ONE_LIVE), Decision::Go);
    let seen = snapshot(&db, vec![live("b", "id-b")]);
    let decision = decide_retry(&mut db, "a", 0, ONE_LIVE, &seen, 300).expect("retry");
    assert!(matches!(decision, Decision::Refused(_)), "{decision:?}");
    assert_eq!(
        states(&db),
        [("a".to_owned(), 0, "released".to_owned(), None)]
    );
    assert_eq!(charged(&db), 0);
}

// Finding 5: open rows of ended runs without a pending cleanup hold nothing; with one, they
// hold until the cleanup settles them.
#[test]
fn only_live_runs_and_ended_runs_pending_cleanup_hold_reservations() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "old");
    create(&mut db, "b");
    db.execute_batch(
        "UPDATE runs SET status = 'cancelled', finished_ms = 150 WHERE id = 'old';
         INSERT INTO reservations (run_id, idx, attempt, project, flow, state, created_ms)
         VALUES ('old', 0, 0, 'p', 'deliver', 'open', 120);",
    )
    .expect("an old cancelled spawn");
    assert!(open_keys(&db, "p", "deliver").expect("keys").is_empty());
    assert_eq!(decide_now(&mut db, "b", vec![], ONE_LIVE), Decision::Go);

    // An ended run whose cleanup is pending still holds its open reservation.
    create(&mut db, "c");
    create(&mut db, "d");
    let three = WorkerCaps {
        per_day: None,
        live: Some(2),
    };
    assert_eq!(decide_now(&mut db, "c", vec![], three), Decision::Go);
    finish_run(
        &mut db,
        "c",
        &Finish::Cancelled("cancelled by host".to_owned()),
        Settle::Outside,
        300,
    )
    .expect("cancel");
    let decision = decide_now(&mut db, "d", vec![], three);
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("is spawning 2")),
        "{decision:?}"
    );
    // Its cleanup releases it: no worker of it is live.
    reconcile(&mut db, "c", &[], 310).expect("reconcile");
    create(&mut db, "e");
    assert_eq!(decide_now(&mut db, "e", vec![], three), Decision::Go);
}

// A run that ends from its lane with a spawn still open marks its cleanup pending; one that
// ends with every reservation settled does not.
#[test]
fn an_ended_run_with_open_reservations_needs_a_cleanup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    create(&mut db, "b");
    assert_eq!(decide_now(&mut db, "a", vec![], ONE_LIVE), Decision::Go);
    finish_run(
        &mut db,
        "a",
        &Finish::Failed("wall time".to_owned()),
        Settle::Lane { unexecuted: None },
        300,
    )
    .expect("fail");
    let two = WorkerCaps {
        per_day: None,
        live: Some(2),
    };
    assert_eq!(decide_now(&mut db, "b", vec![], two), Decision::Go);
    finish_run(
        &mut db,
        "b",
        &Finish::Failed("wall time".to_owned()),
        Settle::Lane {
            unexecuted: Some(0),
        },
        300,
    )
    .expect("fail before the call");
    assert_eq!(
        crate::flows::store::pending_cleanups(&db).expect("pending"),
        ["a"],
        "b's unexecuted spawn was released as it ended"
    );
    // The cleanup binds A's worker, started before a crash, and charges it once.
    reconcile(&mut db, "a", &[live("a", "id-a")], 310).expect("reconcile");
    reconcile(&mut db, "a", &[live("a", "id-a")], 320).expect("again");
    assert_eq!(charged(&db), 1);
}

// Taking back an unexecuted call drops its reservation with it.
#[test]
fn an_unstarted_spawn_drops_its_reservation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    create(&mut db, "a");
    assert_eq!(decide_now(&mut db, "a", vec![], ONE_LIVE), Decision::Go);
    runs::unstart(&mut db, "a", 0).expect("unstart");
    assert!(states(&db).is_empty());
    assert!(runs::load_journal(&db, "a").expect("journal").is_empty());
}

// Removing a run drops its reservations; the day's count is its own record.
#[test]
fn a_removed_run_s_worker_still_counts_against_the_day() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut db = database(dir.path());
    let daily = WorkerCaps {
        per_day: Some(1),
        live: None,
    };
    create(&mut db, "a");
    create(&mut db, "b");
    assert_eq!(decide_now(&mut db, "a", vec![], daily), Decision::Go);
    runs::record_outcome(&mut db, "a", 0, &worker("id-a"), true, 210).expect("spawned");
    finish_run(
        &mut db,
        "a",
        &Finish::Done(json!(null)),
        Settle::Lane { unexecuted: None },
        220,
    )
    .expect("finish");
    let removal = runs::remove_runs(&mut db, &["a".to_owned()]).expect("remove");
    assert_eq!(removal.removed, ["a"]);
    assert!(states(&db).is_empty());

    let decision = decide_now(&mut db, "b", vec![live("a", "id-a")], daily);
    assert!(
        matches!(&decision, Decision::Refused(why) if why.contains("workers_per_day=1")),
        "{decision:?}"
    );
}
