use super::board_text::{BoardView, CardView};
use super::*;
use crate::cli::{Command, parse_command};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::{serve, serve_sequence};

const CATALOG: &str = r#"{"can_write":true,"boards":[
  {"id":"b1","name":"SlopWorld","prefix":"SW","columns":[
    {"id":"c-todo","name":"TODO","role":"backlog","cards":[
      {"id":"u42","key":"SW-42","title":"Fix it","previous_keys":["OLD-7"],
       "created_ms":1690000000000,"updated_ms":1700000000000},
      {"id":"u43","key":"SW-43","title":"Then this"}]},
    {"id":"c-done","name":"Done","cards":[],"archived_cards":[
      {"id":"u41","key":"SW-41","title":"Newer","archived_ms":1764547200000},
      {"id":"u40","key":"SW-40","title":"Old work","archived_ms":1700000000000,
       "comments":[{"id":1,"author":"agent","text":"Found the LEAK"}]}]}]},
  {"id":"b2","name":"Archive","prefix":"OLD","archived":true,"columns":[
    {"id":"c-a","name":"Done","cards":[{"id":"u7","key":"OLD-7","title":"Gone"}]}]}]}"#;

const VIEW: CardView = CardView {
    activity: false,
    comments: 3,
};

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
    assert!(requests.starts_with("GET /api/boards"), "{requests}");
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
    assert_eq!(
        error,
        "several boards are active; name one of: SlopWorld, Archive"
    );
}

#[test]
fn an_agent_defaults_to_its_projects_board_while_that_board_is_active() {
    let mut catalog = catalog();
    catalog.own_board = "b2".into();
    // Its own board is archived: the only active one serves.
    assert_eq!(find_board(&catalog, None, true).unwrap().id, "b1");
    catalog.boards[1].archived = false;
    assert_eq!(find_board(&catalog, None, false).unwrap().id, "b2");
    assert_eq!(find_board(&catalog, Some("sw"), false).unwrap().id, "b1");
    // Its own board is disabled or hidden, and several others are active.
    catalog.own_board = "b3".into();
    find_board(&catalog, None, false).unwrap_err();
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
fn roles_name_columns_for_moves_and_column_role_sets_or_clears_them() {
    let [body] = posted("board move-card SW-42 --role backlog", 1)
        .try_into()
        .unwrap();
    assert_eq!(body["column"], "c-todo");
    let (endpoint, _server) = serve("200 OK", CATALOG);
    let error = command("board move-card SW-42 --role done")
        .run(&endpoint, "agent", true)
        .unwrap_err();
    assert!(error.contains("SlopWorld has no done column"), "{error}");
    let [body] = posted("board column-role Done done", 1).try_into().unwrap();
    assert_eq!(
        (&body["action"], &body["column"], &body["text"]),
        (&json!("set-column-role"), &json!("c-done"), &json!("done"))
    );
    let [body] = posted("board column-role todo none", 1).try_into().unwrap();
    assert_eq!(body["text"], "");
    assert!(
        parse_command(&["board", "move-card", "SW-42"].map(String::from)).is_err(),
        "a move needs a column or a role"
    );
    let text = board_text::board_lines(&catalog().boards[0], &BoardView::default());
    assert!(text.contains("TODO (2)  [backlog]"), "{text}");
}

#[test]
fn title_and_describe_send_the_expected_title_for_the_daemon_to_check() {
    let [body] = posted("board describe SW-42 --if-title Expected New body", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (
            &body["action"],
            &body["card"],
            &body["text"],
            &body["if_title"]
        ),
        (
            &json!("describe"),
            &json!("u42"),
            &json!("New body"),
            &json!("Expected")
        )
    );
    let [body] = posted("board title SW-42 --if-title Expected Renamed", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["action"], &body["text"], &body["if_title"]),
        (&json!("title"), &json!("Renamed"), &json!("Expected"))
    );
    // Without the flag the edit carries no expectation.
    let [body] = posted("board describe SW-42 Body", 1).try_into().unwrap();
    assert!(body.get("if_title").is_none_or(|title| title == ""));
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
    let text = board_text::board_lines(board, &BoardView::default());
    assert!(
        text.contains(
            "TODO (2)  [backlog]\n  SW-42  Fix it  #ui  @slop-ol  !high  1/1 done\n  SW-43  Then this\n"
        ),
        "{text}"
    );
    assert!(text.contains("Done (0)"), "{text}");
    let detail = board_text::card_lines(
        &catalog,
        (board, &board.columns[0], &board.columns[0].cards[0]),
        VIEW,
    );
    assert!(detail.contains("board     SlopWorld / TODO"), "{detail}");
    assert!(detail.contains("was       OLD-7"), "{detail}");
    assert!(detail.contains("Checklist\n  [x] 3  schema"), "{detail}");
}

#[test]
fn long_columns_end_with_a_count_unless_named_filtered_or_shown_whole() {
    let mut board = catalog().boards.remove(0);
    let card = board.columns[0].cards[1].clone();
    board.columns[0].cards = vec![card; 32];
    let lines = |view: &BoardView<'_>| board_text::board_lines(&board, view);
    let text = lines(&BoardView::default());
    assert_eq!(text.matches("  SW-43  Then this\n").count(), 30, "{text}");
    assert!(
        text.contains("TODO (32)  [backlog]\n")
            && text.contains("\n  2 more; `board show --column 'TODO'` lists all\n"),
        "{text}"
    );
    for (filtered, whole) in [(true, false), (false, true)] {
        let text = lines(&BoardView {
            filtered,
            whole,
            ..Default::default()
        });
        assert_eq!(text.matches("SW-43").count(), 32, "{text}");
        assert!(!text.contains(" more; "), "{text}");
    }
}

#[test]
fn a_filter_that_matches_nothing_says_so_and_a_search_quotes_hidden_matches() {
    let mut board = catalog().boards.remove(0);
    board.columns[0].cards[0].description = format!("{}\nthe LEAK is\there", "é".repeat(60));
    board.columns[0].cards[1].comments = vec![crate::shared::wire::BoardComment {
        id: 9,
        text: "A leak.".into(),
        ..Default::default()
    }];
    let find = |board: &ProjectBoard, needle: &'static str| {
        let mut found = board.clone();
        let filter = CardFilter {
            search: Some(needle.into()),
            ..Default::default()
        };
        filter.apply(&mut found);
        board_text::board_lines(
            &found,
            &BoardView {
                filtered: true,
                search: Some(needle),
                ..Default::default()
            },
        )
    };
    assert_eq!(find(&board, "nothing"), "SlopWorld  SW\nNo cards match.\n");
    let text = find(&board, "leak");
    assert!(
        text.contains(&format!(
            "  SW-42  Fix it\n           description: …{} the LEAK is here\n",
            "é".repeat(35)
        )),
        "{text}"
    );
    assert!(
        text.contains("  SW-43  Then this\n           comment 9: A leak.\n"),
        "{text}"
    );
    assert!(find(&board, "old-7").contains("           was OLD-7\n"));
    // The lowercase of this letter is longer than the letter.
    board.columns[0].cards[0].description = format!("{}hit", "İ".repeat(50));
    let quote = format!("description: …{}hit\n", "İ".repeat(40));
    assert!(
        find(&board, "hit").contains(&quote),
        "{}",
        find(&board, "hit")
    );
    board.columns[0].cards[0].description.clear();
    // The title shows the match itself.
    assert!(find(&board, "then").ends_with("  SW-43  Then this\n"));
}

#[test]
fn board_json_leaves_the_long_fields_to_full() {
    let mut board = catalog().boards.remove(0);
    // A search reads cards in full, so the discussion can be there.
    let column = &mut board.columns[0];
    column.archived_cards = vec![column.cards[0].clone()];
    // The newest, so the archive lists it first.
    column.archived_cards[0].archived_ms = i64::MAX;
    for card in column.cards.iter_mut().chain(&mut column.archived_cards) {
        card.description = "Long.".into();
        card.comments = vec![Default::default()];
        card.activity = vec![Default::default()];
    }
    let listed = |full| board_text::board_json(&board, full)["columns"][0]["cards"][0].clone();
    let archived = |full| {
        let cards = archived_cards(&board, &CardFilter::default(), None);
        board_text::archived_json(&board, &cards, full)[0].clone()
    };
    for (short, whole) in [
        (listed(false), listed(true)),
        (archived(false), archived(true)),
    ] {
        assert_eq!(short["key"], "SW-42");
        for field in ["description", "checklist"] {
            assert!(short.get(field).is_none(), "{field}: {short}");
        }
        assert_eq!(whole["description"], "Long.");
        for field in ["attachments", "comments", "activity"] {
            assert!(short.get(field).is_none(), "{field}: {short}");
            assert!(whole.get(field).is_none(), "{field}: {whole}");
        }
    }
    assert_eq!(archived(false)["column"], "TODO");
}

#[test]
fn older_comments_are_cut_to_a_line_unless_asked_for() {
    let mut catalog = catalog();
    let comment = |id, text: &str| crate::shared::wire::BoardComment {
        id,
        text: text.into(),
        ..Default::default()
    };
    catalog.boards[0].columns[0].cards[0].comments = vec![
        comment(1, "First.\nDetails."),
        comment(2, "Short."),
        comment(3, "Newest.\nMore."),
    ];
    let board = &catalog.boards[0];
    let lines = |comments| {
        board_text::card_lines(
            &catalog,
            (board, &board.columns[0], &board.columns[0].cards[0]),
            CardView {
                activity: false,
                comments,
            },
        )
    };
    let text = lines(1);
    assert!(
        text.contains("\nComments (1 cut to a line; `--comments all` prints them whole)\n"),
        "{text}"
    );
    assert!(text.contains("    First.…\n"), "{text}");
    assert!(!text.contains("Details."), "{text}");
    assert!(text.contains("    Short.\n"), "{text}");
    assert!(text.contains("    Newest.\n    More.\n"), "{text}");
    for whole in [3, usize::MAX] {
        let text = lines(whole);
        assert!(text.contains("\nComments\n"), "{text}");
        assert!(text.contains("    First.\n    Details.\n"), "{text}");
    }
    assert_eq!(board_text::whole_comments("all"), Ok(usize::MAX));
    assert_eq!(board_text::whole_comments("0"), Ok(0));
    board_text::whole_comments("-1").unwrap_err();
}

#[test]
fn card_links_read_as_the_linked_cards_key_and_title() {
    let mut catalog = catalog();
    catalog.boards[0].columns[0].cards[0].links = ["u43", "u41", "gone", "t-1"]
        .into_iter()
        .zip(["card", "card", "card", "task"])
        .map(|(target, kind)| crate::shared::wire::BoardLink {
            kind: kind.into(),
            target: target.into(),
            ..Default::default()
        })
        .collect();
    let board = &catalog.boards[0];
    let detail = board_text::card_lines(
        &catalog,
        (board, &board.columns[0], &board.columns[0].cards[0]),
        VIEW,
    );
    assert!(
        detail.contains(
            "Links\n  card  SW-43  Then this\n  card  SW-41  Newer  (archived)\n  card  gone\n  task  t-1\n"
        ),
        "{detail}"
    );
}

#[test]
fn show_filters_by_assignee_label_and_search() {
    let mut board = catalog().boards.remove(0);
    board.columns[0].cards[0].assignee = "agent".into();
    board.columns[0].cards[1].labels = vec!["UI".into()];
    let mut mine = board.clone();
    let by_assignee = CardFilter {
        assignee: Some("agent".into()),
        ..Default::default()
    };
    by_assignee.apply(&mut mine);
    assert_eq!(mine.columns[0].cards.len(), 1);
    let mut found = board.clone();
    let by_search = CardFilter {
        search: Some("old-7".into()),
        ..Default::default()
    };
    by_search.apply(&mut found);
    assert_eq!(found.columns[0].cards[0].key, "SW-42");
    let by_label = CardFilter {
        label: Some("ui".into()),
        ..Default::default()
    };
    by_label.apply(&mut board);
    assert_eq!(board.columns[0].cards[0].key, "SW-43");
}

#[test]
fn archived_cards_list_newest_first_and_search_their_comments() {
    let catalog = catalog();
    let board = &catalog.boards[0];
    let keys = |filter: &CardFilter, limit| -> Vec<String> {
        archived_cards(board, filter, limit)
            .iter()
            .map(|(_, card)| card.key.clone())
            .collect()
    };
    assert_eq!(keys(&CardFilter::default(), None), ["SW-41", "SW-40"]);
    assert_eq!(keys(&CardFilter::default(), Some(1)), ["SW-41"]);
    let leak = CardFilter {
        search: Some("leak".into()),
        ..Default::default()
    };
    assert_eq!(keys(&leak, None), ["SW-40"]);
    let recent = CardFilter {
        since_ms: Some(1_750_000_000_000),
        ..Default::default()
    };
    assert_eq!(keys(&recent, None), ["SW-41"]);

    let cards = archived_cards(board, &CardFilter::default(), None);
    let text = board_text::archived_lines(board, &cards, None);
    assert!(text.starts_with("SlopWorld  SW  archived (2)\n"), "{text}");
    assert!(text.contains("  SW-41  Done  20"), "{text}");
    let (column, card) = cards[1];
    let detail = board_text::card_lines(&catalog, (board, column, card), VIEW);
    assert!(detail.contains("board     SlopWorld / Done"), "{detail}");
    assert!(detail.contains("archived  2023-11-1"), "{detail}");
    assert!(!detail.contains("created"), "{detail}");
    let (todo, fix) = (&board.columns[0], &board.columns[0].cards[0]);
    let detail = board_text::card_lines(&catalog, (board, todo, fix), VIEW);
    assert!(detail.contains("created   2023-07-2"), "{detail}");
    assert!(detail.contains("updated   2023-11-1"), "{detail}");
}

#[test]
fn since_takes_a_date_or_a_span() {
    let now = jiff::Timestamp::now().as_millisecond();
    let week = cutoff_ms("--since", "7d").unwrap();
    assert!((now - week - 7 * 86_400_000).abs() < 60_000);
    assert_eq!(cutoff_ms("--since", "1w").unwrap() / 60_000, week / 60_000);
    let day = cutoff_ms("--since", "2026-11-30").unwrap();
    // Local midnight is within a day of UTC midnight.
    assert!((day - 1_795_996_800_000).abs() <= 86_400_000);
    for wrong in [
        "yesterday",
        "7",
        "d",
        "-7d",
        "99999999999999d",
        "2026-13-01",
    ] {
        cutoff_ms("--since", wrong).unwrap_err();
    }
}

#[test]
fn archive_posts_cards_or_a_column_and_restore_finds_archived_cards() {
    let bodies = posted("board archive SW-42 SW-43", 2);
    assert_eq!(
        bodies
            .iter()
            .map(|body| (body["action"].clone(), body["card"].clone()))
            .collect::<Vec<_>>(),
        [
            (json!("archive-card"), json!("u42")),
            (json!("archive-card"), json!("u43"))
        ]
    );
    // SW-43 has no known update time, so it is never stale.
    let [body] = posted("board archive --older-than 2024-01-01", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["action"], &body["card"]),
        (&json!("archive-card"), &json!("u42"))
    );
    assert!(posted("board archive --older-than 2023-01-01 --column todo", 0).is_empty());
    let [body] = posted("board archive --column todo --board SW", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["action"], &body["column"]),
        (&json!("archive-column"), &json!("c-todo"))
    );
    let [body] = posted("board restore sw-40 --column todo", 1)
        .try_into()
        .unwrap();
    assert_eq!(
        (&body["action"], &body["card"], &body["column"]),
        (&json!("restore-card"), &json!("u40"), &json!("c-todo"))
    );
    let [body] = posted("board remove-card SW-40", 1).try_into().unwrap();
    assert_eq!(body["action"], "remove-card");

    for (line, expected) in [
        ("board comment SW-40 again", "board restore SW-40"),
        ("board archive SW-42 SW-40", "board restore SW-40"),
        ("board restore SW-42", "not archived"),
    ] {
        let (endpoint, server) = serve("200 OK", CATALOG);
        let error = command(line).run(&endpoint, "agent", true).unwrap_err();
        assert!(error.contains(expected), "{line}: {error}");
        // Reads name their cards, and archived ones may be among them.
        let request = server.join().unwrap().unwrap();
        let line = request.lines().next().unwrap();
        assert!(
            line.starts_with("GET /api/boards?card=SW-") && line.contains("&archived=true "),
            "{request}"
        );
    }
    let words: Vec<String> = ["board", "archive"].map(str::to_owned).into();
    parse_command(&words).unwrap_err();
    let words: Vec<String> = ["board", "show", "--since", "7d"].map(str::to_owned).into();
    parse_command(&words).unwrap_err();
}

/// Column TODO before the edit holds SW-42 and SW-43; after it, another writer's SW-44
/// landed before ours, SW-45.
fn concurrent_add(created: &str) -> BoardCatalog {
    let mut after = catalog();
    let cards = &mut after.boards[0].columns[0].cards;
    for (id, key) in [("u44", "SW-44"), ("u45", "SW-45")] {
        cards.push(BoardCard {
            id: id.into(),
            key: key.into(),
            ..Default::default()
        });
    }
    after.created = created.into();
    after
}

#[test]
fn add_card_reports_the_card_the_daemon_created_not_a_concurrent_one() {
    let before = catalog();
    let after = concurrent_add("u45");
    let (_, column, card) = new_card(&before, &after, "b1", "c-todo", true).unwrap();
    assert_eq!((column.id.as_str(), card.key.as_str()), ("c-todo", "SW-45"));
    // A daemon that names no card leaves a guess; two unknown cards make it ambiguous.
    let error = new_card(&before, &concurrent_add(""), "b1", "c-todo", false).unwrap_err();
    assert!(
        error.contains("SW-44, SW-45") && error.contains("board show"),
        "{error}"
    );
    let mut alone = concurrent_add("");
    alone.boards[0].columns[0].cards.remove(2);
    let (_, _, card) = new_card(&before, &alone, "b1", "c-todo", false).unwrap();
    assert_eq!(card.key, "SW-45");
    // It also dropped any details, which must not pass silently.
    let error = new_card(&before, &alone, "b1", "c-todo", true).unwrap_err();
    assert!(
        error.contains("SW-45") && error.contains("too old"),
        "{error}"
    );
}

#[test]
fn add_card_sends_its_details_in_the_same_edit() {
    let reply = serde_json::to_string(&concurrent_add("u45")).unwrap();
    let [body] = posted_replying(
        "board add-card todo New card --description Steps --label bug --label cli \
         --priority high --assign me --link card:SW-42 --link task:t1",
        1,
        &reply,
    )
    .try_into()
    .unwrap();
    assert_eq!(
        (
            &body["text"],
            &body["description"],
            &body["labels"],
            &body["priority"],
            &body["assignee"],
        ),
        (
            &json!("New card"),
            &json!("Steps"),
            &json!(["bug", "cli"]),
            &json!("high"),
            &json!("agent")
        )
    );
    assert_eq!(
        body["links"],
        json!([{"kind":"card","target":"SW-42","reviewed_head":""},
            {"kind":"task","target":"t1","reviewed_head":""}])
    );
    let RemoteCommand::Board(BoardArgs::Layout(LayoutArgs::AddCard { details, .. })) =
        command("board add-card todo X --link nocolon")
    else {
        panic!("expected add-card")
    };
    assert!(details.fields("agent").unwrap_err().contains("KIND:TARGET"));
}

#[test]
fn each_command_reads_only_the_cards_it_needs() {
    let fetch = |line: &str| match command(line) {
        RemoteCommand::Board(args) => Fetch::for_command(&args),
        _ => panic!("expected a board command: {line}"),
    };
    for line in [
        "board list",
        "board show",
        "board show --archived",
        "board add-card Todo x",
    ] {
        let read = fetch(line);
        assert!(read.summary && read.cards.is_empty(), "{line}: {read:?}");
    }
    // A search matches comments, so it reads them.
    assert!(!fetch("board show --search slow").summary);
    for (line, cards) in [
        ("board card SW-1", &["SW-1"][..]),
        ("board comment SW-1 hi", &["SW-1"]),
        ("board check SW-1 3", &["SW-1"]),
        ("board move-card SW-1 Done --before SW-2", &["SW-1", "SW-2"]),
        ("board archive SW-1 SW-2", &["SW-1", "SW-2"]),
        ("board restore SW-1", &["SW-1"]),
    ] {
        let read = fetch(line);
        assert_eq!(read.cards, cards, "{line}");
        assert!(read.archived && !read.summary, "{line}");
    }
    assert_eq!(
        Fetch::cards([&"SW-1".to_owned(), &"a b".to_owned()]).query(),
        "card=SW-1,a%20b&archived=true"
    );
}

#[test]
fn a_line_break_in_stored_text_cannot_start_a_line_of_its_own() {
    let mut catalog = catalog();
    let card = &mut catalog.boards[0].columns[0].cards[0];
    card.title = "Fix it\n  SW-99  Forged".into();
    card.labels = vec!["a\nb".into()];
    let board = &catalog.boards[0];
    let text = board_text::board_lines(board, &BoardView::default());
    assert!(
        text.contains("Fix it\\n  SW-99  Forged  #a\\nb\n"),
        "{text}"
    );
    let detail = board_text::card_lines(
        &catalog,
        (board, &board.columns[0], &board.columns[0].cards[0]),
        VIEW,
    );
    assert!(!detail.contains("\n  SW-99"), "{detail}");
}
