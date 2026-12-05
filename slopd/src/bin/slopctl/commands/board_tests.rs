use super::*;
use crate::cli::{Command, parse_command};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::{serve, serve_sequence};

const CATALOG: &str = r#"{"can_write":true,"boards":[
  {"id":"b1","name":"SlopWorld","prefix":"SW","columns":[
    {"id":"c-todo","name":"TODO","cards":[
      {"id":"u42","key":"SW-42","title":"Fix it","previous_keys":["OLD-7"]},
      {"id":"u43","key":"SW-43","title":"Then this"}]},
    {"id":"c-done","name":"Done","cards":[]}]},
  {"id":"b2","name":"Archive","prefix":"OLD","archived":true,"columns":[
    {"id":"c-a","name":"Done","cards":[{"id":"u7","key":"OLD-7","title":"Gone"}]}]}]}"#;

fn catalog() -> BoardCatalog {
    serde_json::from_str(CATALOG).unwrap()
}

fn command(line: &str) -> RemoteCommand {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    let Command::Remote(command) = parse_command(&words).unwrap() else {
        panic!("expected a remote command: {line}")
    };
    command
}

/// Runs a command against the catalog and returns the bodies it posted.
fn posted(line: &str, edits: usize) -> Vec<Value> {
    posted_replying(line, edits, CATALOG)
}

fn posted_replying(line: &str, edits: usize, reply: &str) -> Vec<Value> {
    let mut replies = vec![("200 OK", CATALOG.to_owned())];
    replies.extend(std::iter::repeat_n(("200 OK", reply.to_owned()), edits));
    let (endpoint, server) = serve_sequence(replies);
    command(line).run(&endpoint, "agent", true).unwrap();
    let requests = server.join().unwrap().unwrap();
    assert!(requests.starts_with("GET /api/boards "), "{requests}");
    requests
        .split("POST /api/boards ")
        .skip(1)
        .map(|request| {
            let body = request.split_once("\r\n\r\n").unwrap().1;
            serde_json::from_str(body).unwrap()
        })
        .collect()
}

#[test]
fn boards_resolve_by_id_name_or_prefix_and_default_to_the_only_active_one() {
    let catalog = catalog();
    for reference in ["b1", "slopworld", "sw"] {
        assert_eq!(
            find_board(&catalog, Some(reference), false).unwrap().id,
            "b1"
        );
    }
    assert_eq!(find_board(&catalog, None, false).unwrap().id, "b1");
    find_board(&catalog, Some("old"), false).unwrap_err();
    assert_eq!(find_board(&catalog, Some("old"), true).unwrap().id, "b2");
    let mut two = catalog;
    two.boards[1].archived = false;
    let error = find_board(&two, None, false).unwrap_err();
    assert!(
        error.contains("--board") && error.contains("Archive"),
        "{error}"
    );
}

#[test]
fn columns_resolve_by_name_and_name_the_alternatives_when_missing() {
    let catalog = catalog();
    let board = &catalog.boards[0];
    assert_eq!(find_column(board, "done").unwrap().id, "c-done");
    assert_eq!(find_column(board, "c-todo").unwrap().id, "c-todo");
    let error = find_column(board, "Review").unwrap_err();
    assert!(error.contains("TODO, Done"), "{error}");
}

#[test]
fn a_current_key_wins_over_an_earlier_key_of_another_card() {
    let catalog = catalog();
    assert_eq!(find_card(&catalog, "sw-42").unwrap().2.id, "u42");
    assert_eq!(find_card(&catalog, "OLD-7").unwrap().2.id, "u7");
    let mut renamed = catalog.clone();
    renamed.boards.pop();
    assert_eq!(find_card(&renamed, "OLD-7").unwrap().2.id, "u42");
    find_card(&catalog, "SW-99").unwrap_err();
}

#[test]
fn card_edits_post_stable_ids_resolved_from_keys_and_names() {
    let [body] = posted("board move-card SW-42 done --before SW-43", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (
            &body["board"],
            &body["column"],
            &body["card"],
            &body["before"]
        ),
        (&json!("b1"), &json!("c-done"), &json!("u42"), &json!("u43"))
    );
    let [body] = posted("board comment sw-42 Ready for review", 1)
        .try_into()
        .unwrap();
    assert_eq!(body["text"], "Ready for review");
    let [body] = posted("board assign SW-42", 1).try_into().unwrap();
    assert_eq!(body["text"], "agent");
    let [body] = posted_replying(
        "board add-card todo New card --before SW-43",
        1,
        &CATALOG.replace(
            r#"{"id":"u43""#,
            r#"{"id":"u44","key":"SW-44"},{"id":"u43""#,
        ),
    )
    .try_into()
    .unwrap();
    assert_eq!(
        (&body["column"], &body["text"], &body["before"]),
        (&json!("c-todo"), &json!("New card"), &json!("u43"))
    );
    let [body] = posted("board rename-column --board SW todo Next", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["column"], &body["text"]),
        (&json!("c-todo"), &json!("Next"))
    );
}

#[test]
fn metadata_commands_send_their_actions_and_labels_post_once_each() {
    for (line, action, text, entry) in [
        ("priority SW-42 high", "priority", "high", 0),
        ("priority SW-42", "priority", "", 0),
        (
            "check-add SW-42 write the schema",
            "add-check",
            "write the schema",
            0,
        ),
        ("check SW-42 7", "check", "", 7),
        ("uncheck SW-42 7", "uncheck", "", 7),
        ("check-edit SW-42 7 wire", "edit-check", "wire", 7),
        ("check-remove SW-42 7", "remove-check", "", 7),
    ] {
        let [body] = posted(&format!("board {line}"), 1).try_into().unwrap();
        assert_eq!(
            (&body["action"], &body["text"], &body["entry_id"]),
            (&json!(action), &json!(text), &json!(entry)),
            "{line}"
        );
    }
    let bodies = posted("board label SW-42 ui mobile", 2);
    assert_eq!(bodies.len(), 2);
    assert_eq!(
        (&bodies[0]["text"], &bodies[1]["text"]),
        (&json!("ui"), &json!("mobile"))
    );
    let words: Vec<String> = ["board", "priority", "SW-42", "someday"]
        .map(str::to_owned)
        .into();
    parse_command(&words).unwrap_err();
}

#[test]
fn removals_send_the_entry_id_and_archived_cards_refuse_edits() {
    for (action, entry) in [("remove-comment", "13"), ("remove-activity", "47")] {
        let [body] = posted(&format!("board {action} SW-42 {entry}"), 1)
            .try_into()
            .unwrap();
        assert_eq!(
            (&body["action"], &body["text"]),
            (&json!(action), &json!(entry))
        );
    }
    let (endpoint, _server) = serve("200 OK", CATALOG);
    let error = command("board title OLD-7 Again")
        .run(&endpoint, "agent", true)
        .unwrap_err();
    assert!(error.contains("archived"), "{error}");
    let words: Vec<String> = ["board", "delete-archive", "old"].map(str::to_owned).into();
    assert!(parse_command(&words).unwrap_err().contains("--confirm"));
}

#[test]
fn pictures_upload_by_extension_and_save_to_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("Shot.PNG");
    std::fs::write(&shot, [137, 80, 78, 71]).unwrap();
    let [body] = posted(&format!("board attach SW-42 {}", shot.display()), 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["kind"], &body["text"], &body["data"]),
        (
            &json!("image/png"),
            &json!("Shot.PNG"),
            &json!([137, 80, 78, 71])
        )
    );

    let text = dir.path().join("notes.txt");
    std::fs::write(&text, "x").unwrap();
    let (endpoint, _server) = serve("200 OK", CATALOG);
    let error = command(&format!("board attach SW-42 {}", text.display()))
        .run(&endpoint, "agent", true)
        .unwrap_err();
    assert!(error.contains(".png"), "{error}");

    let saved = dir.path().join("out.png");
    let (endpoint, server) = serve("200 OK", r#"{"mime":"image/png","data":[1,2,3]}"#);
    command(&format!("board attachment a/b {}", saved.display()))
        .run(&endpoint, "agent", true)
        .unwrap();
    let request = server.join().unwrap().unwrap();
    assert!(request.starts_with("GET /api/boards/attachments/a%2Fb "));
    assert_eq!(std::fs::read(&saved).unwrap(), [1, 2, 3]);
}

#[test]
fn text_output_lists_cards_by_column_with_their_traits() {
    let mut catalog = catalog();
    let card = &mut catalog.boards[0].columns[0].cards[0];
    card.labels = vec!["ui".into()];
    card.assignee = "slop-ol".into();
    card.priority = "high".into();
    card.checklist = vec![crate::shared::wire::BoardCheckItem {
        id: 3,
        text: "schema".into(),
        done: true,
    }];
    let board = &catalog.boards[0];
    let text = board_text::board_lines(board, false);
    assert!(
        text.contains(
            "TODO (2)\n  SW-42  Fix it  #ui  @slop-ol  !high  1/1 done\n  SW-43  Then this\n"
        ),
        "{text}"
    );
    assert!(text.contains("Done (0)"), "{text}");
    let detail =
        board_text::card_lines(board, &board.columns[0], &board.columns[0].cards[0], false);
    assert!(detail.contains("board     SlopWorld / TODO"), "{detail}");
    assert!(detail.contains("was       OLD-7"), "{detail}");
    assert!(detail.contains("Checklist\n  [x] 3  schema"), "{detail}");
}

#[test]
fn show_filters_by_assignee_and_label() {
    let mut board = catalog().boards.remove(0);
    board.columns[0].cards[0].assignee = "agent".into();
    board.columns[0].cards[1].labels = vec!["UI".into()];
    let mut mine = board.clone();
    filter_cards(&mut mine, Some("agent"), None);
    assert_eq!(mine.columns[0].cards.len(), 1);
    filter_cards(&mut board, None, Some("ui"));
    assert_eq!(board.columns[0].cards[0].key, "SW-43");
}
