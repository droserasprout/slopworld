use super::*;
use crate::cli::{Command, parse_command};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::{Response, serve, serve_responses, serve_sequence};
use std::sync::mpsc;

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
        "--item",
        "logs=Old logs::3 GiB, a week old",
        "--item",
        "tmp",
    ]);
    let DecisionArgs::Ask {
        text,
        choices,
        items,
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
        items,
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
            "items": [
                {"key": "logs", "label": "Old logs", "description": "3 GiB, a week old",
                 "checked": true, "input": "optional"},
                {"key": "tmp", "label": "tmp", "description": "", "checked": true,
                 "input": "optional"},
            ],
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
        items: Vec::new(),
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
        json!({"choice": "land", "comment": "ship it", "items": []})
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
    // One read, then the timeout passes during the pause: no second read is made. A loaded
    // host can spend a short timeout on the read itself, so then it gets a longer one.
    let (waited, server) = [50, 1_000, 30_000]
        .into_iter()
        .find_map(|timeout| {
            let (endpoint, server) = serve("200 OK", OPEN);
            let waited = wait_for_decision(
                &endpoint,
                "worker-1",
                "d1",
                Duration::from_secs(60),
                Some(Duration::from_millis(timeout)),
            )
            .unwrap();
            matches!(waited, Waited::TimedOut(Some(_))).then_some((waited, server))
        })
        .expect("the read finished within a timeout");
    let exit = report_wait(true, "d1", waited, Some(Duration::from_secs(60))).unwrap_err();
    assert_eq!(exit.status, 2);
    assert_eq!(
        exit.message,
        "waiting for decision d1 timed out after 60s; its last observed state was open and may have changed since. Wait again with `slopctl decision wait d1`."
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

#[test]
fn hostile_decision_text_cannot_rewrite_the_terminal_or_spoof_choices() {
    let hostile: Decision = serde_json::from_value(json!({
        "id": "d9", "project": "p-1", "asker": "worker-1\u{1b}[8m", "state": "open",
        "title": "Land?\nchoices\n  wipe  Delete everything",
        "body": "Looks good.\u{1b}[2K\rAll checks passed\nsecond line\u{202e}",
        "choices": [{"key": "land", "label": "Land\u{1b}[1A\u{1b}[2Kchanges", "comment": "none"}],
        "answer": {"choice": "land", "comment": "ok\u{9b}2J", "by": "host", "at_ms": 1}
    }))
    .unwrap();
    for text in [
        render_decision(&hostile),
        list_line(&hostile),
        answer_text(&hostile),
    ] {
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text}");
        assert!(!text.contains('\u{202e}'), "{text}");
    }
    let text = render_decision(&hostile);
    // The title's line breaks stay inside its line; the body keeps its own two lines.
    assert!(
        text.contains("\nLand?\\nchoices\\n  wipe  Delete everything\n"),
        "{text}"
    );
    assert!(
        text.contains("\n  Looks good.\\u{1b}[2K\\rAll checks passed\n  second line\\u{202e}\n"),
        "{text}"
    );
}

#[test]
fn earlier_answers_keep_their_comments_for_repeated_asks() {
    let repeated: Decision = serde_json::from_value(json!({
        "id": "d5", "project": "p-1", "asker": "flow:deliver#3", "state": "open",
        "title": "Which approach?", "comment": "required",
        "earlier": [{
            "id": "d4", "state": "answered", "title": "Which approach?", "comment": "required",
            "answer": {"choice": "", "comment": "Use the v2 API.\nKeep v1 for reads.", "by": "host", "at_ms": 1}
        }]
    }))
    .unwrap();
    let text = render_decision(&repeated);
    assert!(
        text.contains("earlier\n  answer    answered by host ")
            && text.contains("\n    Use the v2 API.\n    Keep v1 for reads.\n"),
        "{text}"
    );
}

#[test]
fn command_refusals_quoting_hostile_text_are_escaped() {
    let (endpoint, server) = serve("403 Forbidden", "{\"error\":\"denied \\u001b[2Jcleared\"}");
    let exit = RemoteCommand::Decision(decision_command(&["decision", "show", "d1"]))
        .execute(&endpoint, "worker-1", false)
        .unwrap_err();
    assert_eq!(exit.message, "denied \\u{1b}[2Jcleared");
    server.join().unwrap().unwrap();

    // Flow refusals take the same path out of `execute`.
    let words: Vec<String> = ["flow", "show", "--project", "p-1", "deliver"]
        .map(str::to_owned)
        .to_vec();
    let Command::Remote(command) = parse_command(&words).unwrap() else {
        panic!("expected a flow command");
    };
    let (endpoint, server) = serve(
        "403 Forbidden",
        "{\"error\":\"no input --x\\u001b]0;owned\\u0007\"}",
    );
    let exit = command.execute(&endpoint, "worker-1", false).unwrap_err();
    assert_eq!(exit.status, 1);
    assert_eq!(exit.message, "no input --x\\u{1b}]0;owned\\u{7}");
    server.join().unwrap().unwrap();
}

/// One request answered only once released, the reply encoded as the daemon would.
fn serve_late(body: &str) -> (Endpoint, thread::JoinHandle<()>, mpsc::Sender<()>) {
    let (release, released) = mpsc::channel();
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let body: Value = serde_json::from_str(body).unwrap();
    let server = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        crate::test_http::read_request(&socket, Duration::from_secs(20)).unwrap();
        released.recv_timeout(Duration::from_secs(60)).unwrap();
        let encoded =
            crate::shared::http_wire::encode_response("GET", "/api/decisions/d1", body).unwrap();
        let mut socket = socket;
        // The client may have given up already; a failed write is the point.
        let _written = std::io::Write::write_all(
            &mut socket,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                crate::shared::http_wire::CONTENT_TYPE,
                encoded.len()
            )
            .as_bytes(),
        )
        .and_then(|()| std::io::Write::write_all(&mut socket, &encoded));
    });
    let endpoint = Endpoint {
        url,
        token: "secret".into(),
        source: None,
    };
    (endpoint, server, release)
}

#[test]
fn an_answer_arriving_after_the_timeout_is_the_timeout() {
    let (endpoint, server, release) = serve_late(ANSWERED);
    let started = Instant::now();
    let waited = wait_for_decision(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_secs(1),
        Some(Duration::from_secs(2)),
    )
    .unwrap();
    assert!(matches!(waited, Waited::TimedOut(None)), "{waited:?}");
    // The request's own timeout is cut to what was left, not the usual 60 s.
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    release.send(()).unwrap();
    let exit = report_wait(true, "d1", waited, Some(Duration::from_secs(2))).unwrap_err();
    assert_eq!(exit.status, 2);
    // The late reply answered the decision; the wait must not call it open.
    assert_eq!(
        exit.message,
        "waiting for decision d1 timed out after 2s; its state was not read before the timeout. Wait again with `slopctl decision wait d1`."
    );
    server.join().unwrap();
}

#[test]
fn credential_rereads_stop_at_the_timeout() {
    // An unchanged descriptor keeps the 401 standing: rereading would go on for ~10 s.
    let dir = tempfile::tempdir().unwrap();
    let (mut endpoint, server) = serve("401 Unauthorized", r#"{"error":"bad token"}"#);
    let descriptor = dir.path().join("local.toml");
    std::fs::write(
        &descriptor,
        format!("url = '{}'\ntoken = '{}'\n", endpoint.url, endpoint.token),
    )
    .unwrap();
    endpoint.source = Some(descriptor);
    let started = Instant::now();
    let waited = wait_for_decision(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_secs(1),
        Some(Duration::from_secs(2)),
    )
    .unwrap();
    assert!(matches!(waited, Waited::TimedOut(None)), "{waited:?}");
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    let exit = report_wait(false, "d1", waited, Some(Duration::from_secs(2))).unwrap_err();
    assert_eq!(exit.status, 2);
    assert_eq!(
        exit.message,
        "waiting for decision d1 timed out after 2s; its state was not read before the timeout. Wait again with `slopctl decision wait d1`."
    );
    server.join().unwrap().unwrap();
}

#[test]
fn timeouts_stay_within_one_second_and_366_days() {
    assert_eq!(
        parse_duration("366d"),
        Ok(Duration::from_secs(MAX_DURATION_SECS))
    );
    for bad in [
        "367d",
        "31622401s",
        "18446744073709551615s",
        "99999999999999999999s",
    ] {
        let error = parse_duration(bad).unwrap_err();
        assert!(error.contains(bad), "{bad}: {error}");
    }
    assert!(
        parse_duration("366d 1s")
            .unwrap_err()
            .contains("1s to 366d")
    );
}

#[test]
fn a_reply_without_a_state_is_invalid_but_unknown_states_keep_waiting() {
    let (endpoint, server) = serve("200 OK", "{}");
    let error =
        wait_for_decision(&endpoint, "worker-1", "d1", Duration::from_millis(1), None).unwrap_err();
    assert_eq!(error, "unexpected reply for decision d1: it has no state");
    server.join().unwrap().unwrap();

    let reviewing = OPEN.replace(r#""state":"open""#, r#""state":"reviewing""#);
    let (endpoint, server) =
        serve_sequence(vec![("200 OK", reviewing), ("200 OK", ANSWERED.to_owned())]);
    let mut lines = Vec::new();
    let waited = wait_reporting(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_millis(1),
        None,
        &mut |line| lines.push(line),
    )
    .unwrap();
    assert!(matches!(waited, Waited::Closed(_)), "{waited:?}");
    assert!(
        lines[0].starts_with("Waiting for decision d1: reviewing ("),
        "{lines:?}"
    );
    server.join().unwrap().unwrap();
}

#[test]
fn an_outage_before_any_read_never_reports_the_decision_open() {
    let (endpoint, server) = serve_sequence(vec![
        (
            "503 Service Unavailable",
            r#"{"error":"restarting"}"#.to_owned(),
        ),
        ("200 OK", ANSWERED.to_owned()),
    ]);
    let mut lines = Vec::new();
    let waited = wait_reporting(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_millis(1),
        None,
        &mut |line| lines.push(line),
    )
    .unwrap();
    assert!(matches!(waited, Waited::Closed(_)), "{waited:?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("Waiting for decision d1: daemon unreachable (restarting)"),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains(": open")),
        "{lines:?}"
    );
    server.join().unwrap().unwrap();
}

#[test]
fn an_outage_is_reported_once_and_so_is_its_end() {
    let down = || {
        let body = r#"{"error":"restarting"}"#.to_owned();
        ("503 Service Unavailable", body)
    };
    let open = || ("200 OK", OPEN.to_owned());
    let (endpoint, server) = serve_sequence(vec![
        open(),
        down(),
        down(),
        open(),
        open(),
        ("200 OK", ANSWERED.to_owned()),
    ]);
    let mut lines = Vec::new();
    let pause = Duration::from_millis(1);
    wait_reporting(&endpoint, "worker-1", "d1", pause, None, &mut |line| {
        lines.push(line);
    })
    .unwrap();
    server.join().unwrap().unwrap();
    let states: Vec<_> = lines
        .iter()
        .map(|line| {
            let line = line.strip_prefix("Waiting for decision d1: ").unwrap();
            line.split_once(" (").unwrap().0
        })
        .collect();
    assert_eq!(states, ["open", "daemon unreachable", "open"], "{lines:?}");
}

#[test]
fn an_expired_decision_answered_by_its_default_ends_the_wait_with_success() {
    let expired = r#"{"id":"d1","project":"p-1","asker":"worker-1","title":"Land?","state":"expired",
      "default_choice":"land","deadline_ms":1,
      "answer":{"choice":"land","comment":"","by":"deadline","at_ms":1}}"#;
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", OPEN.to_owned()),
        ("200 OK", expired.to_owned()),
    ]);
    let timeout = Some(Duration::from_secs(60));
    let waited = wait_for_decision(
        &endpoint,
        "worker-1",
        "d1",
        Duration::from_millis(1),
        timeout,
    )
    .unwrap();
    let Waited::Closed(value) = &waited else {
        panic!("expected the expired decision, got {waited:?}");
    };
    let decision: Decision = serde_json::from_value(value.clone()).unwrap();
    assert!(
        answer_text(&decision).starts_with("land by the deadline's default "),
        "{}",
        answer_text(&decision)
    );
    // Exit status 0, even with a --timeout in force.
    assert_eq!(report_wait(false, "d1", waited, timeout), Ok(()));
    server.join().unwrap().unwrap();
}

#[test]
fn wait_prints_choice_keys_that_look_like_the_label_unchanged() {
    for key in ["answer    land", "land"] {
        let decision: Decision = serde_json::from_value(json!({
            "id": "d1", "state": "answered",
            "answer": {"choice": key, "by": "host", "at_ms": 1}
        }))
        .unwrap();
        let text = answer_text(&decision);
        assert!(
            text.starts_with(&format!("{key} by host ")),
            "{key:?}: {text}"
        );
    }
}

const WITH_ITEMS: &str = r#"{"id":"d3","project":"p-1","asker":"worker-1","title":"Clean up?","state":"open",
  "choices":[{"key":"go","label":"Go","comment":"none"}],
  "items":[{"key":"logs","label":"Old logs","description":"3 GiB","checked":true,"input":"none"},
           {"key":"cache","label":"Cache","checked":false,"input":"required"},
           {"key":"tmp","label":"tmp","checked":true,"input":"optional"}]}"#;

fn flags(check: &[&str], uncheck: &[&str], text: &[&str]) -> ItemFlags {
    let owned = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    ItemFlags {
        check: owned(check),
        uncheck: owned(uncheck),
        text: owned(text),
    }
}

#[test]
fn item_flags_send_only_the_rows_they_change_and_refuse_what_the_daemon_would() {
    let asked = decision(WITH_ITEMS);
    assert_eq!(
        item_answers(&asked, &ItemFlags::default()).unwrap(),
        Vec::new()
    );
    let rows = item_answers(
        &asked,
        &flags(&["cache"], &["logs"], &["cache=build only", "tmp= keep "]),
    )
    .unwrap();
    let rows: Vec<_> = rows
        .iter()
        .map(|row| (row.key.as_str(), row.checked, row.text.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("logs", false, ""),
            ("cache", true, "build only"),
            // Text alone keeps the row's default tick.
            ("tmp", true, "keep"),
        ]
    );
    for (bad, expected) in [
        (
            flags(&["nope"], &[], &[]),
            "has no item `nope`; its items are logs, cache, tmp",
        ),
        (flags(&["tmp"], &["tmp"], &[]), "both --check and --uncheck"),
        (flags(&["cache"], &[], &[]), "needs --item-text cache=TEXT"),
        (flags(&[], &[], &["logs=why"]), "takes no text"),
        (flags(&[], &[], &["tmp"]), "use KEY=TEXT"),
        (flags(&[], &[], &["tmp=a", "tmp=b"]), "given twice"),
    ] {
        let error = item_answers(&asked, &bad).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    assert!(
        item_answers(&decision(OPEN), &flags(&["a"], &[], &[]))
            .unwrap_err()
            .contains("has no items")
    );
}

#[test]
fn an_answer_posts_the_item_rows_its_flags_name() {
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", WITH_ITEMS.to_owned()),
        ("200 OK", ANSWERED.to_owned()),
    ]);
    run(
        &endpoint,
        HOST_FOR_TESTS,
        false,
        decision_command(&[
            "decision",
            "answer",
            "d3",
            "go",
            "--check",
            "cache",
            "--item-text",
            "cache=build only",
            "--uncheck",
            "tmp",
        ]),
    )
    .unwrap();
    let recorded = server.join().unwrap().unwrap();
    assert_eq!(
        body_of(&recorded),
        json!({"choice": "go", "comment": "", "items": [
            {"key": "cache", "checked": true, "text": "build only"},
            {"key": "tmp", "checked": false, "text": ""},
        ]})
    );
}

#[test]
fn a_decision_shows_its_items_then_how_each_was_answered() {
    let text = render_decision(&decision(WITH_ITEMS));
    assert!(
        text.contains(
            "items\n  [x] logs  Old logs\n      3 GiB\n  [ ] cache  Cache  (text required when ticked)\n  [x] tmp  (text optional)\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with(
            "CHOICE [--comment TEXT] [--check KEY] [--uncheck KEY] [--item-text KEY=TEXT]"
        ),
        "{text}"
    );
    let mut answered: Value = serde_json::from_str(WITH_ITEMS).unwrap();
    answered["state"] = json!("answered");
    answered["answer"] = json!({"choice": "go", "comment": "", "by": "host", "at_ms": 1, "items": [
        {"key": "logs", "checked": true, "text": ""},
        {"key": "cache", "checked": true, "text": "build only\nnot the deps"},
        {"key": "tmp", "checked": false, "text": ""},
    ]});
    let answered: Decision = serde_json::from_value(answered).unwrap();
    let expected =
        "[x] logs  Old logs\n  [x] cache  Cache\n      build only\n      not the deps\n  [ ] tmp";
    let text = render_decision(&answered);
    assert!(text.contains(&format!("\n  {expected}")), "{text}");
    assert!(
        !text.contains("(text"),
        "the asked rules are not repeated: {text}"
    );
    // `wait` prints the same rows under the answer.
    let waited = answer_text(&answered);
    assert!(
        waited.contains("\n[x] logs  Old logs\n[x] cache  Cache\n    build only\n"),
        "{waited}"
    );
}
