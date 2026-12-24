use std::cell::{Cell, RefCell};
use std::time::Instant;

use serde_json::json;

use super::*;
use crate::flows::api::call::{Answer, Call, CallHandler};

/// Answers from a list in order; past its end every call is pending. Records the calls.
struct Answers {
    answers: Vec<Answer>,
    calls: RefCell<Vec<Call>>,
}

impl Answers {
    fn new(answers: Vec<Answer>) -> Self {
        Self {
            answers,
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl CallHandler for Answers {
    fn answer(&self, call: &Call) -> Answer {
        let mut calls = self.calls.borrow_mut();
        let position = calls.len();
        calls.push(call.clone());
        self.answers
            .get(position)
            .cloned()
            .unwrap_or(Answer::Pending)
    }
}

/// Answers every call with None.
struct Always(Cell<usize>);

impl CallHandler for Always {
    fn answer(&self, _call: &Call) -> Answer {
        self.0.set(self.0.get() + 1);
        Answer::Value(Json::Null)
    }
}

fn one(entry: &str) -> Sources {
    Sources::from([("f.star".to_owned(), entry.to_owned())])
}

fn eval(sources: &Sources, inputs: &Json, handler: &dyn CallHandler) -> Evaluation {
    evaluate_with(sources, "f.star", inputs, None, handler, Limits::default())
}

const DECLARE: &str = "flow(name=\"t\", on=start(), main=main)\n";

#[test]
fn main_runs_with_inputs_by_name_and_returns_its_value() {
    let source = format!("def main(a, b):\n    return {{\"sum\": a + b}}\n{DECLARE}");
    let step = evaluate(
        &one(&source),
        "f.star",
        &json!({"a": 1, "b": 2}),
        None,
        &Always(Cell::new(0)),
    );
    assert_eq!(step, Step::Done(json!({"sum": 3})));
}

#[test]
fn first_unanswered_call_is_the_next_step() {
    let source = format!(
        "def main():\n    notify.host(\"one\")\n    notify.host(\"two\")\n    return 1\n{DECLARE}"
    );
    let handler = Answers::new(vec![Answer::Value(Json::Null)]);
    let result = eval(&one(&source), &json!({}), &handler);
    let Step::Next(call) = result.step else {
        panic!("{:?}", result.step)
    };
    assert_eq!(call.name, "notify.host");
    assert_eq!(call.args["text"], json!("two"));
    assert_eq!(result.calls, 2);
    assert!(!result.diverged);
}

#[test]
fn deliver_suspends_at_its_first_rebase() {
    let sources = one(&super::super::fixtures::DELIVER);
    let handler = Answers::new(Vec::new());
    let result = eval(
        &sources,
        &super::super::fixtures::deliver_inputs(),
        &handler,
    );
    let Step::Next(call) = result.step else {
        panic!("{:?}", result.step)
    };
    assert_eq!(call.name, "worktree.rebase");
    assert_eq!(
        result.declaration.map(|d| d.name),
        Some("Deliver".to_owned())
    );
}

#[test]
fn a_module_without_flow_fails_clearly() {
    let step = evaluate(
        &one("def main():\n    return 1\n"),
        "f.star",
        &json!({}),
        None,
        &Always(Cell::new(0)),
    );
    let Step::Failed { message, line } = step else {
        panic!("{step:?}")
    };
    assert!(message.contains("does not declare itself"), "{message}");
    assert_eq!(line, None);
}

#[test]
fn a_second_flow_call_fails_at_its_line() {
    let source = format!("def main():\n    return 1\n{DECLARE}{DECLARE}");
    let step = evaluate(
        &one(&source),
        "f.star",
        &json!({}),
        None,
        &Always(Cell::new(0)),
    );
    let Step::Failed { message, line } = step else {
        panic!("{step:?}")
    };
    assert!(message.contains("more than once"), "{message}");
    assert_eq!(line, Some(4));
}

#[test]
fn script_errors_carry_the_message_and_line() {
    let source = format!("def main():\n    x = 1\n    fail(\"boom %d\" % x)\n{DECLARE}");
    let step = evaluate(
        &one(&source),
        "f.star",
        &json!({}),
        None,
        &Always(Cell::new(0)),
    );
    assert_eq!(
        step,
        Step::Failed {
            message: "boom 1".to_owned(),
            line: Some(3)
        }
    );
}

#[test]
fn syntax_errors_fail_with_their_line() {
    let step = evaluate(
        &one("def main(:\n"),
        "f.star",
        &json!({}),
        None,
        &Always(Cell::new(0)),
    );
    let Step::Failed { line, .. } = step else {
        panic!("{step:?}")
    };
    assert_eq!(line, Some(1));
}

#[test]
fn a_recorded_error_raises_again_at_the_call() {
    let source = format!("def main():\n    notify.host(\"x\")\n    return 1\n{DECLARE}");
    let handler = Answers::new(vec![Answer::Error("no route to host".to_owned())]);
    let result = eval(&one(&source), &json!({}), &handler);
    let Step::Failed { message, line } = result.step else {
        panic!("{:?}", result.step)
    };
    assert_eq!(message, "notify.host: no route to host");
    assert_eq!(line, Some(2));
}

#[test]
fn divergence_fails_and_is_marked() {
    let source = format!("def main():\n    return notify.host(\"x\")\n{DECLARE}");
    let handler = Answers::new(vec![Answer::Diverged("recorded card.get".to_owned())]);
    let result = eval(&one(&source), &json!({}), &handler);
    assert!(result.diverged);
    assert_eq!(
        result.step,
        Step::Failed {
            message: "recorded card.get".to_owned(),
            line: Some(2)
        }
    );
}

#[test]
fn event_is_passed_only_when_main_declares_it() {
    let with = format!("def main(a, event):\n    return [a, event]\n{DECLARE}");
    let without = format!("def main(a):\n    return a\n{DECLARE}");
    let event = json!({"kind": "card.moved"});
    let handler = Always(Cell::new(0));
    let inputs = json!({"a": 1});
    assert_eq!(
        evaluate(&one(&with), "f.star", &inputs, Some(&event), &handler),
        Step::Done(json!([1, {"kind": "card.moved"}]))
    );
    assert_eq!(
        evaluate(&one(&with), "f.star", &inputs, None, &handler),
        Step::Done(json!([1, null]))
    );
    assert_eq!(
        evaluate(&one(&without), "f.star", &inputs, Some(&event), &handler),
        Step::Done(json!(1))
    );
}

#[test]
fn print_goes_to_the_log() {
    let source = format!(
        "print(\"top\")\ndef main():\n    print(\"in main\", 2)\n    notify.host(\"x\")\n{DECLARE}"
    );
    let result = eval(&one(&source), &json!({}), &Answers::new(Vec::new()));
    assert!(matches!(result.step, Step::Next(_)));
    assert_eq!(result.log, vec!["top".to_owned(), "in main 2".to_owned()]);
}

#[test]
fn non_object_inputs_fail() {
    let source = format!("def main():\n    return 1\n{DECLARE}");
    let step = evaluate(
        &one(&source),
        "f.star",
        &json!([1]),
        None,
        &Always(Cell::new(0)),
    );
    assert!(matches!(step, Step::Failed { .. }), "{step:?}");
}

// ── load() ─────────────────────────────────────────────────────────────

#[test]
fn load_resolves_through_the_sources_and_pins_hashes() {
    let lib = "def tell(text):\n    notify.host(text)\n    return len(text)\n";
    let sources = Sources::from([
        (
            "f.star".to_owned(),
            format!(
                "load(\"lib/util.star\", \"tell\")\ndef main():\n    return tell(\"hi\")\n{DECLARE}"
            ),
        ),
        ("lib/util.star".to_owned(), lib.to_owned()),
    ]);
    let handler = Answers::new(vec![Answer::Value(Json::Null)]);
    let result = eval(&sources, &json!({}), &handler);
    assert_eq!(result.step, Step::Done(json!(2)));
    assert_eq!(
        result.loads,
        BTreeMap::from([("lib/util.star".to_owned(), sha256_hex(lib))])
    );
    assert_eq!(handler.calls.borrow()[0].name, "notify.host");
}

#[test]
fn load_refuses_paths_outside_the_project() {
    for path in [
        "../other/x.star",
        "/etc/x.star",
        "a/../b.star",
        "//pkg:x.star",
        "./x.star",
        "x.py",
    ] {
        let source = format!("load(\"{path}\", \"x\")\ndef main():\n    return x\n{DECLARE}");
        let mut sources = one(&source);
        sources.insert(path.to_owned(), "x = 1\n".to_owned());
        let step = evaluate(&sources, "f.star", &json!({}), None, &Always(Cell::new(0)));
        let Step::Failed { message, line } = step else {
            panic!("{path}: {step:?}")
        };
        assert!(message.contains("load:"), "{path}: {message}");
        assert_eq!(line, Some(1), "{path}");
    }
}

#[test]
fn load_reports_missing_files_cycles_and_declarations() {
    let missing = format!("load(\"nope.star\", \"x\")\ndef main():\n    return x\n{DECLARE}");
    let step = evaluate(
        &one(&missing),
        "f.star",
        &json!({}),
        None,
        &Always(Cell::new(0)),
    );
    assert!(format!("{step:?}").contains("does not exist"), "{step:?}");

    let cycle = Sources::from([
        (
            "f.star".to_owned(),
            format!("load(\"a.star\", \"x\")\ndef main():\n    return x\n{DECLARE}"),
        ),
        (
            "a.star".to_owned(),
            "load(\"b.star\", \"y\")\nx = y\n".to_owned(),
        ),
        (
            "b.star".to_owned(),
            "load(\"a.star\", \"x\")\ny = x\n".to_owned(),
        ),
    ]);
    let step = evaluate(&cycle, "f.star", &json!({}), None, &Always(Cell::new(0)));
    assert!(
        format!("{step:?}").contains("load cycle: a.star -> b.star -> a.star"),
        "{step:?}"
    );

    let declares = Sources::from([
        (
            "f.star".to_owned(),
            "load(\"a.star\", \"main\")\n".to_owned(),
        ),
        (
            "a.star".to_owned(),
            format!("def main():\n    return 1\n{DECLARE}"),
        ),
    ]);
    let step = evaluate(&declares, "f.star", &json!({}), None, &Always(Cell::new(0)));
    assert!(format!("{step:?}").contains("calls flow()"), "{step:?}");
}

#[test]
fn a_loaded_file_cannot_call_the_api_at_its_top_level() {
    let sources = Sources::from([
        (
            "f.star".to_owned(),
            format!("load(\"a.star\", \"x\")\ndef main():\n    return x\n{DECLARE}"),
        ),
        (
            "a.star".to_owned(),
            "x = notify.host(\"at load\")\n".to_owned(),
        ),
    ]);
    let handler = Always(Cell::new(0));
    let step = evaluate(&sources, "f.star", &json!({}), None, &handler);
    assert!(
        format!("{step:?}").contains("loaded file's top level"),
        "{step:?}"
    );
    assert_eq!(handler.0.get(), 0, "the run's handler never saw the call");
}

// ── Limits ─────────────────────────────────────────────────────────────

#[test]
fn operation_limit_stops_a_huge_loop_quickly() {
    let source = format!(
        "def main():\n    for i in range(10000000):\n        pass\n    return 1\n{DECLARE}"
    );
    let started = Instant::now();
    let result = eval(&one(&source), &json!({}), &Always(Cell::new(0)));
    let Step::Failed { message, line } = result.step else {
        panic!("{:?}", result.step)
    };
    assert!(message.contains("operation limit"), "{message}");
    assert!(message.contains(&MAX_OPERATIONS.to_string()), "{message}");
    assert!(line.is_some());
    assert!(
        started.elapsed().as_secs() < 10,
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn operation_limit_counts_statements_in_loaded_files_and_the_top_level() {
    let sources = Sources::from([
        (
            "f.star".to_owned(),
            format!("load(\"a.star\", \"spin\")\ndef main():\n    return spin(1000)\n{DECLARE}"),
        ),
        (
            "a.star".to_owned(),
            "def spin(n):\n    t = 0\n    for i in range(n):\n        t += i\n    return t\n"
                .to_owned(),
        ),
    ]);
    let limits = |operations| Limits {
        operations,
        journal: MAX_JOURNAL,
        deadline: None,
    };
    let handler = Always(Cell::new(0));
    let enough = evaluate_with(&sources, "f.star", &json!({}), None, &handler, limits(5000));
    assert_eq!(enough.step, Step::Done(json!(499500)));
    assert!(enough.operations > 1000, "{}", enough.operations);
    let short = evaluate_with(&sources, "f.star", &json!({}), None, &handler, limits(500));
    let Step::Failed { message, line } = short.step else {
        panic!("{:?}", short.step)
    };
    assert!(message.contains("operation limit"), "{message}");
    assert_eq!(line, Some(3), "the entry's call into the helper");

    let top = format!("for i in range(10000):\n    pass\ndef main():\n    return 1\n{DECLARE}");
    let step = evaluate_with(
        &one(&top),
        "f.star",
        &json!({}),
        None,
        &handler,
        limits(500),
    )
    .step;
    assert!(format!("{step:?}").contains("operation limit"), "{step:?}");
}

#[test]
fn journal_cap_fails_the_call_past_it() {
    let source = format!(
        "def main():\n    for i in range(2000):\n        notify.host(\"n%d\" % i)\n    return 1\n{DECLARE}"
    );
    let handler = Always(Cell::new(0));
    let result = eval(&one(&source), &json!({}), &handler);
    let Step::Failed { message, line } = result.step else {
        panic!("{:?}", result.step)
    };
    assert!(message.contains("journal cap"), "{message}");
    assert!(message.contains("1000"), "{message}");
    assert_eq!(line, Some(3));
    assert_eq!(
        handler.0.get(),
        MAX_JOURNAL,
        "the call past the cap never reached the handler"
    );
}

#[test]
fn load_paths_are_checked() {
    check_load_path("lib.star").unwrap();
    check_load_path("shared/lib.star").unwrap();
    for bad in [
        "",
        "/a.star",
        "../a.star",
        "a//b.star",
        "a/./b.star",
        "@r//a.star",
        "a\\b.star",
        "a",
    ] {
        assert!(check_load_path(bad).is_err(), "{bad}");
    }
}

#[test]
fn range_still_behaves_and_comprehensions_are_bounded() {
    let handler = Always(Cell::new(0));
    let ok = format!(
        "def main():\n    return [list(range(1, 10, 3)), len(range(5)), [i * 2 for i in range(3)]]\n{DECLARE}"
    );
    assert_eq!(
        evaluate(&one(&ok), "f.star", &json!({}), None, &handler),
        Step::Done(json!([[1, 4, 7], 5, [0, 2, 4]]))
    );
    let huge = format!("def main():\n    return len([i for i in range(10000000)])\n{DECLARE}");
    let step = evaluate(&one(&huge), "f.star", &json!({}), None, &handler);
    assert!(format!("{step:?}").contains("operation limit"), "{step:?}");
}

#[test]
fn statements_alone_spend_the_budget() {
    // No range(): a list literal iterated with real statements in the body.
    let source = format!(
        "ITEMS = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]\ndef main():\n    t = 0\n    for a in ITEMS:\n        for b in ITEMS:\n            t += a * b\n    return t\n{DECLARE}"
    );
    let limits = |operations| Limits {
        operations,
        journal: MAX_JOURNAL,
        deadline: None,
    };
    let handler = Always(Cell::new(0));
    let enough = evaluate_with(
        &one(&source),
        "f.star",
        &json!({}),
        None,
        &handler,
        limits(1000),
    );
    assert_eq!(enough.step, Step::Done(json!(3025)));
    let short = evaluate_with(
        &one(&source),
        "f.star",
        &json!({}),
        None,
        &handler,
        limits(50),
    );
    let Step::Failed { line, .. } = short.step else {
        panic!("{:?}", short.step)
    };
    assert_eq!(line, Some(6));
}

#[test]
fn the_stop_line_is_the_suspending_call() {
    let source =
        format!("def main():\n    notify.host(\"one\")\n\n    notify.host(\"two\")\n{DECLARE}");
    let handler = Answers::new(vec![Answer::Value(Json::Null)]);
    let result = eval(&one(&source), &json!({}), &handler);
    assert!(matches!(result.step, Step::Next(_)));
    assert_eq!(result.line, Some(4));
}

#[test]
fn a_reused_range_cannot_hide_quadratic_work() {
    // One range of 1,000 spends 1,000; iterating it twice nested with a false filter runs a
    // million iterations and no statement.
    let limits = Limits {
        operations: 50_000,
        journal: MAX_JOURNAL,
        deadline: None,
    };
    let handler = Always(Cell::new(0));
    let in_main = format!(
        "def main():\n    r = range(1000)\n    return len([0 for a in r for b in r if False])\n{DECLARE}"
    );
    for source in [in_main, top_level_spin()] {
        let started = Instant::now();
        let result = evaluate_with(&one(&source), "f.star", &json!({}), None, &handler, limits);
        let Step::Failed { message, .. } = &result.step else {
            panic!("{:?}", result.step)
        };
        assert!(message.starts_with("operation limit"), "{message}");
        assert!(started.elapsed().as_secs() < 5);
    }
    // The declaration check runs the top level under the same budget.
    let declared = declare(&one(&top_level_spin()), "f.star", limits);
    // Starlark's tick-limit error has no position, so this stop has no line.
    let (message, _) = declared.failure.expect("stopped");
    assert!(message.starts_with("operation limit"), "{message}");
    // A small reused range still fits.
    let small = format!(
        "def main():\n    r = range(10)\n    return len([0 for a in r for b in r if a < b])\n{DECLARE}"
    );
    let result = evaluate_with(&one(&small), "f.star", &json!({}), None, &handler, limits);
    assert_eq!(result.step, Step::Done(json!(45)));
}

#[test]
fn api_calls_at_the_entrys_top_level_never_reach_the_handler() {
    for source in [
        "notify.host(\"x\")\n".to_owned(),
        format!("notify.host(\"x\")\ndef main():\n    return 1\n{DECLARE}"),
        format!("def main():\n    return 1\n{DECLARE}X = notify.host(\"x\")\n"),
    ] {
        let handler = Answers::new(Vec::new());
        let result = eval(&one(&source), &json!({}), &handler);
        let Step::Failed { message, .. } = &result.step else {
            panic!("{source}: {:?}", result.step)
        };
        assert!(message.contains("flow's top level"), "{message}");
        assert!(handler.calls.borrow().is_empty(), "{source}");
        assert_eq!(result.calls, 0);
    }
}

#[test]
fn a_start_flow_whose_main_takes_event_gets_none() {
    let source = "def main(event):\n    return event\nflow(name=\"t\", on=start(), main=main)\n";
    let result = eval(&one(source), &json!({}), &Always(Cell::new(0)));
    assert_eq!(result.step, Step::Done(Json::Null));
    let declared = declare(&one(source), "f.star", Limits::default());
    assert_eq!(declared.main_accepts_inputs, Some(true));
}

fn top_level_spin() -> String {
    format!(
        "R = range(1000)\nX = [0 for a in R for b in R if False]\ndef main():\n    return 1\n{DECLARE}"
    )
}

#[test]
fn values_nest_at_most_max_value_depth() {
    let nested = |levels: usize| (0..levels).fold(json!(1), |inner, _| json!([inner]));
    assert!(!too_deep(&json!(1)));
    assert!(!too_deep(&nested(MAX_VALUE_DEPTH)));
    assert!(too_deep(&nested(MAX_VALUE_DEPTH + 1)));
    assert!(too_deep(
        &json!({"a": [1, {"b": nested(MAX_VALUE_DEPTH - 1)}]})
    ));
    // Arguments are an object of values; each value has the whole depth.
    let call = |value| Call {
        name: "prompt".to_owned(),
        args: json!({"name": "p", "vars": value}),
    };
    assert!(!call_too_deep(&call(nested(MAX_VALUE_DEPTH))));
    assert!(call_too_deep(&call(nested(MAX_VALUE_DEPTH + 1))));
    // Far deeper than the limit: checked without recursion.
    assert!(too_deep(&nested(1_000)));
}

#[test]
fn call_arguments_and_results_are_at_most_max_value_bytes() {
    let big = |size: usize| {
        format!(
            "def main():\n    prompt(\"p\", text=\"x\" * {size})\n    return \"x\" * {size}\n{DECLARE}"
        )
    };
    // The call fits; the result too.
    let handler = Answers::new(vec![Answer::Value(json!("t"))]);
    let fits = eval(&one(&big(1000)), &json!({}), &handler);
    assert!(matches!(fits.step, Step::Done(_)), "{:?}", fits.step);

    // An argument past the cap raises at its call; the handler never sees it.
    let handler = Answers::new(Vec::new());
    let result = eval(&one(&big(MAX_VALUE_BYTES)), &json!({}), &handler);
    assert_eq!(
        result.step,
        Step::Failed {
            message: "prompt: arguments larger than 1 MiB".to_owned(),
            line: Some(2)
        }
    );
    assert!(handler.calls.borrow().is_empty());

    let result_only = format!("def main():\n    return \"x\" * {MAX_VALUE_BYTES}\n{DECLARE}");
    let result = eval(&one(&result_only), &json!({}), &Always(Cell::new(0)));
    assert_eq!(
        result.step,
        Step::Failed {
            message: "main returned a value larger than 1 MiB".to_owned(),
            line: None
        }
    );
    assert!(larger_than(&json!("x".repeat(10)), 11));
    assert!(!larger_than(&json!("x".repeat(10)), 12));
}

#[test]
fn a_suspended_call_is_placed_in_the_file_it_is_in() {
    let sources = Sources::from([
        (
            "f.star".to_owned(),
            format!(
                "load(\"lib.star\", \"tell\")\ndef main():\n    notify.host(\"here\")\n    tell()\n{DECLARE}"
            ),
        ),
        (
            "lib.star".to_owned(),
            "def tell():\n    x = 1\n    notify.host(\"there\")\n".to_owned(),
        ),
    ]);
    let own = eval(&sources, &json!({}), &Answers::new(Vec::new()));
    let place = own.place.expect("placed");
    assert_eq!((place.path.as_str(), place.line), ("", 3));
    assert_eq!(place.to_string(), "line 3");
    let answered = Answers::new(vec![Answer::Value(Json::Null)]);
    let loaded = eval(&sources, &json!({}), &answered);
    let place = loaded.place.expect("placed");
    assert_eq!((place.path.as_str(), place.line), ("lib.star", 3));
    assert_eq!(place.to_string(), "lib.star line 3");
    // Messages and `run_flow` keep the entry's line.
    assert_eq!(loaded.line, Some(4));
}
