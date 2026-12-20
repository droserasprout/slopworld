use super::*;
use crate::cli::{Command, parse_command};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::{Response, serve, serve_responses, serve_sequence};

const OPEN: &str = r#"{"id":"d1","project":"p-1","asker":"worker-1","title":"Land?","state":"open",
  "choices":[{"key":"land","label":"Land","comment":"none"},
             {"key":"changes","label":"Request changes","comment":"required"}]}"#;
const QUESTION: &str = r#"{"id":"d2","project":"p-1","asker":"worker-1","title":"Why?","state":"open","comment":"required"}"#;
const ANSWERED: &str = r#"{"id":"d1","project":"p-1","asker":"worker-1","title":"Land?","state":"answered",
  "answer":{"choice":"land","comment":"ship it","by":"host","at_ms":1}}"#;
const WITHDRAWN: &str =
    r#"{"id":"d1","project":"p-1","asker":"worker-1","title":"Land?","state":"withdrawn"}"#;

fn decision_command(words: &[&str]) -> DecisionArgs {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    match parse_command(&words).unwrap() {
        Command::Remote(RemoteCommand::Decision(args)) => args,
        other => panic!("expected a decision command, got {other:?}"),
    }
}

fn body_of(request: &str) -> Value {
    serde_json::from_str(request.rsplit_once("\r\n\r\n").unwrap().1).unwrap()
}

fn decision(text: &str) -> Decision {
    serde_json::from_str(text).unwrap()
}

#[test]
fn ask_parses_choices_links_deadline_and_default() {
    let args = decision_command(&[
        "decision",
        "ask",
        "Land feature x?\nThe checks passed.",
        "--choice",
        "land=Land it",
        "--choice",
        "changes",
        "--about",
        "worktree:wt-a",
        "--deadline",
        "24h",
        "--default",
        "land",
    ]);
    let DecisionArgs::Ask {
        text,
        choices,
        title,
        about,
        comment,
        deadline,
        default,
        project,
    } = args
    else {
        panic!("expected ask");
    };
    let body = ask_body(Ask {
        text,
        choices,
        title,
        about,
        comment,
        deadline,
        default,
        project,
    })
    .unwrap();
    assert_eq!(
        body,
        json!({
            "project": "",
            "title": "Land feature x?",
            "body": "Land feature x?\nThe checks passed.",
            "choices": [
                {"key": "land", "label": "Land it", "comment": "none"},
                {"key": "changes", "label": "changes", "comment": "none"},
            ],
            "comment": "none",
            "deadline": "24h",
            "default_choice": "land",
            "about": ["worktree:wt-a"],
        })
    );
    // A deadline without a default (and the reverse) is a usage error.
    let words: Vec<String> = ["decision", "ask", "Q", "--choice", "a", "--deadline", "1h"]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    parse_command(&words).unwrap_err();
}

fn ask(text: &str, choices: &[&str], comment: Option<&str>, default: Option<&str>) -> Ask {
    Ask {
        text: text.into(),
        choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
        title: None,
        about: Vec::new(),
        comment: comment.map(str::to_owned),
        deadline: default.map(|_| "1h".to_owned()),
        default: default.map(str::to_owned),
        project: Some("p".into()),
    }
}

#[test]
fn an_open_question_needs_a_comment_and_has_no_default() {
    let body = ask_body(ask("Which approach?", &[], None, None)).unwrap();
    assert_eq!(body["comment"], "required");
    assert_eq!(body["choices"], json!([]));
    assert_eq!(body["project"], "p");
    let body = ask_body(ask("Which?", &[], Some("optional"), None)).unwrap();
    assert_eq!(body["comment"], "optional");
    let body = ask_body(ask("Pick", &["a", "b"], Some("required"), None)).unwrap();
    assert_eq!(body["choices"][1]["comment"], "required");
    assert_eq!(body["comment"], "none");

    for (bad, expected) in [
        (ask("Q", &[], None, Some("a")), "need choices"),
        (
            ask("Q", &["a"], None, Some("b")),
            "not one of the choices: a",
        ),
        (ask("Q", &["a", "a"], None, None), "given twice"),
        (ask("Q", &["=x"], None, None), "has no key"),
        (ask("  ", &["a"], None, None), "needs the question text"),
    ] {
        let error = ask_body(bad).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn long_first_lines_become_cut_titles() {
    let text = "x".repeat(TITLE_LIMIT + 5);
    let body = ask_body(ask(&text, &["a"], None, None)).unwrap();
    assert_eq!(
        body["title"].as_str().unwrap().chars().count(),
        TITLE_LIMIT + 1
    );
}

#[test]
fn ask_posts_the_question_and_prints_the_id() {
    let (endpoint, server) = serve("200 OK", OPEN);
    run(
        &endpoint,
        "worker-1",
        false,
        decision_command(&["decision", "ask", "Land?", "--choice", "land"]),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(recorded.starts_with("POST /api/decisions "), "{recorded}");
    assert_eq!(body_of(&recorded)["title"], "Land?");
}

#[test]
fn answers_are_checked_against_the_choices_and_comment_rules_first() {
    let open = decision(OPEN);
    check_answer(&open, Some("land"), None).unwrap();
    assert_eq!(
        check_answer(&open, Some("changes"), Some("  ")).unwrap_err(),
        "Choice `changes` of decision d1 needs --comment TEXT."
    );
    check_answer(&open, Some("changes"), Some("fix it")).unwrap();
    assert!(
        check_answer(&open, Some("deploy"), None)
            .unwrap_err()
            .contains("choose one of land, changes")
    );
    assert!(
        check_answer(&open, None, None)
            .unwrap_err()
            .contains("needs a CHOICE")
    );
    let question = decision(QUESTION);
    assert_eq!(
        check_answer(&question, None, None).unwrap_err(),
        "Decision d2 needs --comment TEXT."
    );
    check_answer(&question, None, Some("Because.")).unwrap();
    assert!(
        check_answer(&question, Some("yes"), Some("x"))
            .unwrap_err()
            .contains("open question")
    );
}

#[test]
fn a_refused_answer_sends_nothing_and_an_accepted_one_posts_choice_and_comment() {
    let (endpoint, server) = serve("200 OK", OPEN);
    let error = run(
        &endpoint,
        HOST_FOR_TESTS,
        false,
        decision_command(&["decision", "answer", "d1", "changes"]),
    )
    .unwrap_err();
    assert!(error.message.contains("needs --comment"), "{error:?}");
    let recorded = server.join().unwrap().unwrap();
    assert!(!recorded.contains("POST"), "{recorded}");

    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", OPEN.to_owned()),
        ("200 OK", ANSWERED.to_owned()),
    ]);
    run(
        &endpoint,
        HOST_FOR_TESTS,
        false,
        decision_command(&["decision", "answer", "d1", "land", "--comment", "ship it"]),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(
        recorded.contains("POST /api/decisions/d1/answer "),
        "{recorded}"
    );
    assert_eq!(
        body_of(&recorded),
        json!({"choice": "land", "comment": "ship it"})
    );
}

const HOST_FOR_TESTS: &str = crate::HOST;

#[test]
fn list_hides_closed_decisions_unless_all() {
    let reply = format!(r#"{{"decisions":[{ANSWERED},{QUESTION}]}}"#).replace("\n", " ");
    let (endpoint, server) = serve("200 OK", &reply);
    run(
        &endpoint,
        "worker-1",
        false,
        decision_command(&["decision", "list"]),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(recorded.starts_with("GET /api/decisions "), "{recorded}");
    let line = list_line(&decision(ANSWERED));
    assert!(
        line.starts_with("d1  [answered]  worker-1  Land?  -> land  "),
        "{line}"
    );
}

#[test]
fn a_decision_shows_its_choices_answer_and_how_to_answer() {
    let text = render_decision(&decision(OPEN));
    assert!(
        text.contains("choices\n  land  Land\n  changes  Request changes  (comment required)\n"),
        "{text}"
    );
    assert!(
        text.ends_with("answer    slopctl decision answer d1 CHOICE [--comment TEXT]"),
        "{text}"
    );
    let text = render_decision(&decision(ANSWERED));
    assert!(text.contains("answer    land by host "), "{text}");
    assert!(text.contains("\n  ship it"), "{text}");
    assert!(render_decision(&decision(QUESTION)).contains("open question; comment required"));
}

#[test]
fn wait_polls_until_answered_and_exits_zero() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", OPEN.to_owned()),
        (
            "503 Service Unavailable",
            r#"{"error":"restarting"}"#.to_owned(),
        ),
        ("200 OK", ANSWERED.to_owned()),
    ]);
    let waited =
        wait_for_decision(&endpoint, "worker-1", "d1", Duration::from_millis(1), None).unwrap();
    let Waited::Closed(value) = waited else {
        panic!("expected an answer");
    };
    assert_eq!(value["state"], "answered");
    assert_eq!(report_wait(true, "d1", Waited::Closed(value), None), Ok(()));
    server.join().unwrap().unwrap();
}

#[test]
fn wait_exits_one_when_withdrawn_and_two_on_timeout() {
    assert_eq!(
        report_wait(
            true,
            "d1",
            Waited::Closed(serde_json::from_str(WITHDRAWN).unwrap()),
            None
        )
        .unwrap_err()
        .status,
        1
    );
    // One read, then the timeout passes during the pause: no second read is made.
    let (endpoint, server) = serve("200 OK", OPEN);
    let waited = wait_for_decision(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_secs(60),
        Some(Duration::from_millis(50)),
    )
    .unwrap();
    assert!(matches!(waited, Waited::TimedOut(Some(_))), "{waited:?}");
    let exit = report_wait(true, "d1", waited, Some(Duration::from_secs(60))).unwrap_err();
    assert_eq!(exit.status, 2);
    assert!(
        exit.message.contains("still open after 60 s"),
        "{}",
        exit.message
    );
    server.join().unwrap().unwrap();
}

#[test]
fn wait_fails_at_once_when_the_daemon_never_answered_and_on_refusals() {
    let (endpoint, server) = serve_responses(vec![("200 OK", Response::Close)]);
    wait_for_decision(&endpoint, "worker-1", "d1", Duration::from_millis(1), None).unwrap_err();
    server.join().unwrap().unwrap();
    let (endpoint, server) = serve("404 Not Found", r#"{"error":"decision not found"}"#);
    assert_eq!(
        wait_for_decision(&endpoint, "worker-1", "d1", Duration::from_millis(1), None).unwrap_err(),
        "decision not found"
    );
    server.join().unwrap().unwrap();
}

#[test]
fn durations_use_the_daemon_units() {
    assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
    assert_eq!(parse_duration("1h 30min"), Ok(Duration::from_secs(5400)));
    assert_eq!(parse_duration("2d"), Ok(Duration::from_secs(172_800)));
    assert_eq!(parse_duration("5m"), Ok(Duration::from_secs(300)));
    for bad in ["", "h", "10", "3w", "0s", "-1h"] {
        assert!(parse_duration(bad).is_err(), "{bad}");
    }
}

#[test]
fn withdraw_deletes_the_decision() {
    let (endpoint, server) = serve("200 OK", r#"{"ok":true}"#);
    run(
        &endpoint,
        "worker-1",
        false,
        decision_command(&["decision", "withdraw", "d1"]),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert!(
        recorded.starts_with("DELETE /api/decisions/d1 "),
        "{recorded}"
    );
}
