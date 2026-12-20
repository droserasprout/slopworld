use serde_json::{Value as Json, json};

use super::*;
use crate::flows::engine::evaluate::{Sources, Step, evaluate};

fn entry(
    idx: usize,
    name: &str,
    args: Json,
    state: JournalState,
    outcome: Option<Outcome>,
) -> JournalEntry {
    JournalEntry {
        idx,
        call: Call {
            name: name.to_owned(),
            args,
        },
        state,
        outcome,
        line: None,
        started_ms: 0,
        finished_ms: None,
    }
}

fn call(name: &str, args: Json) -> Call {
    Call {
        name: name.to_owned(),
        args,
    }
}

#[test]
fn finished_entries_answer_their_outcome_in_order() {
    let journal = [
        entry(
            0,
            "card.get",
            json!({"key": "SW-1"}),
            JournalState::Finished,
            Some(Outcome::Value(json!({"key": "SW-1"}))),
        ),
        entry(
            1,
            "host.run",
            json!({"command": "x"}),
            JournalState::Finished,
            Some(Outcome::Error("not allowed".into())),
        ),
    ];
    let replay = Replay::new(&journal);
    assert_eq!(
        replay.answer(&call("card.get", json!({"key": "SW-1"}))),
        Answer::Value(json!({"key": "SW-1"}))
    );
    assert_eq!(
        replay.answer(&call("host.run", json!({"command": "x"}))),
        Answer::Error("not allowed".into())
    );
    assert_eq!(replay.position(), 2);
    assert_eq!(replay.answer(&call("card.get", json!({}))), Answer::Pending);
    assert_eq!(replay.position(), 2, "a pending call is not consumed");
}

#[test]
fn skipped_entries_raise_skipped() {
    let journal = [entry(
        0,
        "worker.spawn",
        json!({}),
        JournalState::Skipped,
        None,
    )];
    let replay = Replay::new(&journal);
    assert_eq!(
        replay.answer(&call("worker.spawn", json!({}))),
        Answer::Error(SKIPPED.to_owned())
    );
}

#[test]
fn a_started_entry_suspends_without_being_consumed() {
    let journal = [entry(
        0,
        "worker.spawn",
        json!({"template": "t"}),
        JournalState::Started,
        None,
    )];
    let replay = Replay::new(&journal);
    assert_eq!(
        replay.answer(&call("worker.spawn", json!({"template": "t"}))),
        Answer::Pending
    );
    assert_eq!(
        replay.position(),
        0,
        "the engine sees the uncertain entry, not a new call"
    );
}

#[test]
fn mismatches_diverge_naming_position_and_both_calls() {
    let journal = [
        entry(
            0,
            "card.get",
            json!({"key": "SW-1"}),
            JournalState::Finished,
            Some(Outcome::Value(Json::Null)),
        ),
        entry(
            1,
            "card.get",
            json!({"key": "SW-2"}),
            JournalState::Finished,
            Some(Outcome::Value(Json::Null)),
        ),
    ];
    let replay = Replay::new(&journal);
    replay.answer(&call("card.get", json!({"key": "SW-1"})));
    let Answer::Diverged(message) = replay.answer(&call("card.get", json!({"key": "SW-3"}))) else {
        panic!("diverged")
    };
    assert!(message.contains("at call 1"), "{message}");
    assert!(message.contains(r#"card.get({"key":"SW-2"})"#), "{message}");
    assert!(message.contains(r#"card.get({"key":"SW-3"})"#), "{message}");

    let replay = Replay::new(&journal);
    let Answer::Diverged(message) = replay.answer(&call("task.get", json!({"key": "SW-1"}))) else {
        panic!("diverged")
    };
    assert!(
        message.contains("at call 0") && message.contains("task.get"),
        "{message}"
    );
}

#[test]
fn a_finished_entry_without_outcome_is_refused() {
    let journal = [entry(
        0,
        "card.get",
        json!({}),
        JournalState::Finished,
        None,
    )];
    assert!(matches!(
        Replay::new(&journal).answer(&call("card.get", json!({}))),
        Answer::Diverged(_)
    ));
}

#[test]
fn long_arguments_are_quoted_short() {
    let long = "x".repeat(5000);
    let journal = [entry(
        0,
        "notify.host",
        json!({"text": long}),
        JournalState::Finished,
        None,
    )];
    let Answer::Diverged(message) =
        Replay::new(&journal).answer(&call("notify.host", json!({"text": "y"})))
    else {
        panic!("diverged")
    };
    assert!(message.len() < 1000, "{}", message.len());
}

/// Drives a flow through the step function the way the engine loop will: evaluate, record the
/// next call's result, evaluate again from the top.
#[test]
fn replay_drives_a_flow_to_its_end() {
    let source = r#"
def main(n: int):
    total = 0
    for i in range(n):
        total += len(prompt("p", i=i))
    return total

flow(name="count", on=start(), main=main)
"#;
    let sources = Sources::from([("count.star".to_owned(), source.to_owned())]);
    let mut journal: Vec<JournalEntry> = Vec::new();
    loop {
        let replay = Replay::new(&journal);
        match evaluate(&sources, "count.star", &json!({"n": 3}), None, &replay) {
            Step::Next(next) => {
                assert_eq!(replay.position(), journal.len());
                let idx = journal.len();
                let text = "ab".repeat(idx + 1);
                journal.push(entry(
                    idx,
                    &next.name,
                    next.args,
                    JournalState::Finished,
                    Some(Outcome::Value(json!(text))),
                ));
            }
            Step::Done(value) => {
                assert_eq!(value, json!(2 + 4 + 6));
                break;
            }
            Step::Failed { message, .. } => panic!("{message}"),
        }
    }
    assert_eq!(journal.len(), 3);
    assert_eq!(journal[2].call.args, json!({"name": "p", "vars": {"i": 2}}));
}

// ── Replay cost (`cargo test --release -- --ignored --nocapture replay_cost`) ──

/// Deliver's results from a fake daemon: a rebase conflict in round 1, failing checks in
/// round 2, then the user asks for changes until `land_after` asks.
struct FakeDaemon {
    rebases: usize,
    checks: usize,
    asks: usize,
    land_after: usize,
}

impl FakeDaemon {
    fn execute(&mut self, call: &Call) -> Outcome {
        Outcome::Value(match call.name.as_str() {
            "worktree.rebase" => {
                self.rebases += 1;
                if self.rebases == 1 {
                    json!({"ok": false, "moved": false, "error": "conflict in web/src/a.ts"})
                } else {
                    json!({"ok": true, "moved": true})
                }
            }
            "checks.run" => {
                self.checks += 1;
                json!({"passed": self.checks != 1, "summary": "client-test: 2 failed"})
            }
            "prompt" => json!("Review SW-1"),
            "worker.spawn" => {
                json!({"agent": {"id": "r1", "name": "reviewer"}, "task": {"id": "t9"}})
            }
            "worker.result" => json!({"verdict": "approve", "notes": "looks fine"}),
            "card.update" => json!([]),
            "task.send" => json!({"id": "t1", "status": "done", "ok": true}),
            "ask.host" => {
                self.asks += 1;
                let choice = if self.asks >= self.land_after {
                    "land"
                } else {
                    "changes"
                };
                json!({"choice": choice, "comment": "rename the button"})
            }
            "host.run" => json!({"ok": true, "stdout": ""}),
            "worktree.land" => json!({"ok": true, "head": "def"}),
            other => panic!("unexpected call {other}"),
        })
    }
}

/// Runs a flow to its end (or `max_calls`), storing every step in a real `flows.sqlite3` and
/// reloading the journal before each evaluation, as the engine loop will.
fn drive(
    source: &str,
    mut daemon: FakeDaemon,
    max_calls: usize,
) -> (usize, usize, std::time::Duration, std::time::Duration, u64) {
    use crate::flows::engine::runs::{self, NewRun};
    use crate::flows::events::Actor;
    use crate::flows::store::{FlowMode, RunTrigger};
    let dir = tempfile::tempdir().unwrap();
    let mut db = crate::flows::store::open(&dir.path().join("flows.sqlite3")).unwrap();
    let entry = runs::put_source(&db, "p", "deliver.star", source, 0).unwrap();
    let run = NewRun {
        id: "r1".into(),
        project: "p".into(),
        flow: "deliver".into(),
        entry,
        loads: Default::default(),
        inputs: crate::flows::engine::fixtures::deliver_inputs(),
        trigger: RunTrigger::Start { by: Actor::Host },
        key: Some("w1".into()),
        subject: None,
        owner: Actor::Host,
        mode: FlowMode::On,
        parent: None,
        depth: 1,
        now_ms: 0,
    };
    runs::create_run(&mut db, &run).unwrap();
    let row = runs::load_run(&db, "r1").unwrap().unwrap();
    let started = std::time::Instant::now();
    let mut evaluating = std::time::Duration::ZERO;
    let mut evaluations = 0;
    let mut operations = 0;
    loop {
        let (entry, sources) = runs::run_sources(&db, &row).unwrap();
        let journal = runs::load_journal(&db, "r1").unwrap();
        if journal.len() >= max_calls {
            break;
        }
        let replay = Replay::new(&journal);
        let t = std::time::Instant::now();
        let evaluation = crate::flows::engine::evaluate::evaluate_with(
            &sources,
            &entry,
            &row.inputs,
            None,
            &replay,
            crate::flows::engine::evaluate::Limits::default(),
        );
        evaluating += t.elapsed();
        operations = operations.max(evaluation.operations);
        let step = evaluation.step;
        evaluations += 1;
        match step {
            Step::Next(call) => {
                let idx = journal.len();
                runs::record_started(&mut db, "r1", idx, &call, None, 0).unwrap();
                let outcome = daemon.execute(&call);
                runs::record_finished(&db, "r1", idx, &outcome, 0).unwrap();
            }
            Step::Done(_) => break,
            Step::Failed { message, .. } => panic!("{message}"),
        }
    }
    let calls = runs::load_journal(&db, "r1").unwrap().len();
    (
        calls,
        evaluations,
        evaluating,
        started.elapsed(),
        operations,
    )
}

#[test]
fn deliver_replays_to_its_end_through_the_store() {
    let source = crate::flows::engine::fixtures::DELIVER.clone();
    let (calls, evaluations, _, _, _) = drive(
        &source,
        FakeDaemon {
            rebases: 0,
            checks: 0,
            asks: 0,
            land_after: 2,
        },
        usize::MAX,
    );
    assert_eq!(calls, 23);
    assert_eq!(evaluations, 24);
}

#[test]
#[ignore = "measurement; run in release"]
fn replay_cost() {
    let deliver = crate::flows::engine::fixtures::DELIVER.clone();
    let realistic = drive(
        &deliver,
        FakeDaemon {
            rebases: 0,
            checks: 0,
            asks: 0,
            land_after: 2,
        },
        usize::MAX,
    );
    // Never landing: many rounds of requested changes, stopped at 500 calls.
    let long = deliver.replace("for round in range(6):", "for round in range(100):");
    let long = drive(
        &long,
        FakeDaemon {
            rebases: 0,
            checks: 0,
            asks: 0,
            land_after: usize::MAX,
        },
        500,
    );
    for (label, (calls, evaluations, evaluating, total, operations)) in
        [("realistic", realistic), ("long", long)]
    {
        println!(
            "replay {label}: calls={calls} evaluations={evaluations} evaluate={evaluating:?} ({:?}/step) with store={total:?} max operations={operations}",
            evaluating / u32::try_from(evaluations).unwrap()
        );
    }
}

#[test]
fn float_arguments_and_outcomes_replay_through_the_store() {
    use crate::flows::engine::runs;
    use crate::flows::events::Actor;
    use crate::flows::store::{FlowMode, RunTrigger};

    // Ratios like 1/11 do not survive a JSON text round trip without exact float parsing.
    let source = "def main():\n    ratios = [a / b for a in range(1, 300) for b in range(1, 60)]\n    first = prompt(\"p\", ratio=1 / 11, ratios=ratios)\n    second = prompt(\"q\", seen=first)\n    return [first, second]\n\nflow(name=\"f\", on=start(), main=main)\n";
    let sources = Sources::from([("f.star".to_owned(), source.to_owned())]);
    let dir = tempfile::tempdir().unwrap();
    let mut db = crate::flows::store::open(&dir.path().join("flows.sqlite3")).unwrap();
    let entry = runs::put_source(&db, "p", "f.star", source, 0).unwrap();
    let run = runs::NewRun {
        id: "r1".into(),
        project: "p".into(),
        flow: "f".into(),
        entry,
        loads: Default::default(),
        inputs: json!({}),
        trigger: RunTrigger::Start { by: Actor::Host },
        key: None,
        subject: None,
        owner: Actor::Host,
        mode: FlowMode::On,
        parent: None,
        depth: 1,
        now_ms: 0,
    };
    runs::create_run(&mut db, &run).unwrap();
    let outcome = json!("text");
    for idx in 0..2 {
        let journal = runs::load_journal(&db, "r1").unwrap();
        let step = evaluate(&sources, "f.star", &json!({}), None, &Replay::new(&journal));
        let Step::Next(call) = step else {
            panic!("call {idx}: {step:?}")
        };
        runs::record_started(&mut db, "r1", idx, &call, None, 1).unwrap();
        runs::record_finished(&db, "r1", idx, &Outcome::Value(outcome.clone()), 2).unwrap();
    }
    let journal = runs::load_journal(&db, "r1").unwrap();
    assert_eq!(journal[0].call.args["vars"]["ratio"], json!(1.0 / 11.0));
    let step = evaluate(&sources, "f.star", &json!({}), None, &Replay::new(&journal));
    assert_eq!(step, Step::Done(json!(["text", "text"])));
}
