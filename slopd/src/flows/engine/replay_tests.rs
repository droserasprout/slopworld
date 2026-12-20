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
