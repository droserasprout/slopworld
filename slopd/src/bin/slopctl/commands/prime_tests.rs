use super::*;
use crate::cli::{Command, names_command, parse_command_with_task_id};
use crate::commands::RemoteCommand;
use crate::tests::http_fixture::serve_sequence;

const CATALOG: &str = r#"{"boards":[
  {"id":"b1","name":"SlopWorld","prefix":"SW","columns":[
    {"id":"c1","name":"In progress","role":"in_progress","cards":[
      {"id":"u1","key":"SW-1","title":"Mine","assignee":"agent",
       "links":[{"kind":"worktree","target":"wt-a"},{"kind":"card","target":"SW-9"}]},
      {"id":"u2","key":"SW-2","title":"Someone else's","assignee":"other"},
      {"id":"u3","key":"SW-3","title":"Linked to the task","assignee":"other",
       "links":[{"kind":"task","target":"t-7"}]}]},
    {"id":"c2","name":"Done","role":"done","cards":[
      {"id":"u4","key":"SW-4","title":"Finished","assignee":"agent"}]}]},
  {"id":"b2","name":"Old","prefix":"OLD","archived":true,"columns":[
    {"id":"c3","name":"TODO","cards":[
      {"id":"u5","key":"OLD-5","title":"Archived","assignee":"agent"}]}]}]}"#;

fn catalog() -> BoardCatalog {
    serde_json::from_str(CATALOG).unwrap()
}

fn keys(cards: &[CardLine]) -> Vec<&str> {
    cards.iter().map(|card| card.key.as_str()).collect()
}

#[test]
fn cards_list_task_links_first_then_open_assignments_on_active_boards() {
    let catalog = catalog();
    assert_eq!(
        keys(&open_cards(&catalog, "agent", &["t-1", "t-7"])),
        ["SW-3", "SW-1"]
    );
    // Done columns and archived boards drop out; a card linked to the task stays.
    assert_eq!(keys(&open_cards(&catalog, "agent", &[])), ["SW-1"]);
    assert!(open_cards(&catalog, "nobody", &[]).is_empty());
    assert_eq!(
        open_cards(&catalog, "agent", &[])[0].worktrees,
        ["wt-a".to_string()]
    );
}

#[test]
fn done_is_the_done_role_column_and_an_untyped_board_keeps_every_card_open() {
    let untyped: BoardCatalog = serde_json::from_str(
        &CATALOG
            .replace(r#","role":"done""#, "")
            .replace(r#","role":"in_progress""#, ""),
    )
    .unwrap();
    assert_eq!(keys(&open_cards(&untyped, "agent", &[])), ["SW-1", "SW-4"]);
    // A column named Done with another role is not done; the done role is.
    let renamed: BoardCatalog =
        serde_json::from_str(&CATALOG.replace(r#""name":"Done""#, r#""name":"Shipped""#)).unwrap();
    assert_eq!(keys(&open_cards(&renamed, "agent", &[])), ["SW-1"]);
}

#[test]
fn briefing_names_columns_by_role_and_asks_untyped_boards_for_roles() {
    let typed = BoardRoles::of(&catalog(), Some("SlopWorld")).unwrap();
    assert_eq!(typed.in_progress.as_deref(), Some("In progress"));
    let render_with = |roles| {
        render(&Briefing {
            session: "agent",
            project: Some("SlopWorld"),
            tasks: Tasks::None,
            roles,
            cards: Ok(Vec::new()),
        })
    };
    let text = render_with(Some(typed));
    assert!(text.contains("move it to *In progress*"), "{text}");
    // No blocked column: the generic wording stays.
    assert!(text.contains("the board's blocked column"), "{text}");
    assert!(!text.contains("Set column roles"), "{text}");
    let untyped: BoardCatalog = serde_json::from_str(
        &CATALOG
            .replace(r#","role":"in_progress""#, "")
            .replace(r#","role":"done""#, ""),
    )
    .unwrap();
    let text = render_with(BoardRoles::of(&untyped, None));
    assert!(text.contains("the board's in-progress column"), "{text}");
    assert!(
        text.contains("`slopctl board column-role COLUMN ROLE`"),
        "{text}"
    );
}

#[test]
fn briefing_names_the_caller_task_cards_and_flow() {
    let task = json!({"from":"lead","status":"accepted","body":"Fix the parser.\nThen test it."});
    let text = render(&Briefing {
        session: "agent",
        project: Some("slopworld"),
        tasks: Tasks::One("t-7".into(), Ok(task)),
        roles: None,
        cards: Ok(open_cards(&catalog(), "agent", &["t-7"])),
    });
    assert!(text.starts_with(
        "# SlopWorld briefing\nYou are the SlopWorld agent `agent` in project `slopworld`.\n"
    ));
    assert!(
        text.contains("`t-7` from `lead`, status accepted.\n> Fix the parser.\n> Then test it.\n")
    );
    assert!(text.contains(
        "- SW-3 (In progress): Linked to the task\n- SW-1 (In progress): Mine; worktree wt-a\n"
    ));
    assert!(text.ends_with(FLOW));
}

#[test]
fn briefing_without_task_or_cards_keeps_identity_and_flow_only() {
    let text = render(&Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::None,
        roles: None,
        cards: Ok(Vec::new()),
    });
    assert_eq!(
        text,
        format!("# SlopWorld briefing\nYou are the SlopWorld agent `agent`.\n\n{FLOW}")
    );
}

#[test]
fn unreadable_sections_become_one_line_each() {
    let text = render(&Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::One("t-7".into(), Err("task not found".into())),
        roles: None,
        cards: Err("board permission denied".into()),
    });
    assert!(text.contains("## Your task\nTask `t-7` could not be read: task not found\n"));
    assert!(text.contains("## Your cards\nThe board could not be read: board permission denied\n"));
}

#[test]
fn long_task_bodies_and_card_lists_are_cut_with_a_pointer() {
    let body = "é".repeat(TASK_BODY_LIMIT + 5);
    let cards = (0..CARD_LIMIT + 2)
        .map(|n| CardLine {
            key: format!("SW-{n}"),
            column: "TODO".into(),
            title: "Card".into(),
            worktrees: Vec::new(),
        })
        .collect();
    let text = render(&Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::One(
            "t-7".into(),
            Ok(json!({"from":"lead","status":"queued","body":body})),
        ),
        roles: None,
        cards: Ok(cards),
    });
    assert!(text.contains(&format!(
        "> {}\n> …\nRead the rest with `slopctl task show`.\n",
        "é".repeat(TASK_BODY_LIMIT)
    )));
    assert!(text.contains(&format!("- SW-{} (TODO)", CARD_LIMIT - 1)));
    assert!(!text.contains(&format!("- SW-{CARD_LIMIT} (TODO)")));
    assert!(text.contains("- 2 more; `slopctl board show --assignee me` lists all yours\n"));
}

#[test]
fn several_open_tasks_are_listed_with_ids_and_the_id_rule() {
    let text = render(&Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::Several(vec![
            json!({"id":"t-9","from":"lead","status":"queued","body":"Second job.\nDetails."}),
            json!({"id":"t-7","from":"lead","status":"working","body":"First job."}),
        ]),
        roles: None,
        cards: Ok(Vec::new()),
    });
    assert!(text.contains(
        "## Your tasks\n2 tasks are open; pass `--id ID` to `slopctl task show`, `accept`, \
         `progress`, `finish` and `fail`.\n\
         - `t-9` from `lead`, status queued: Second job.\n\
         - `t-7` from `lead`, status working: First job.\n"
    ));
    assert!(!text.contains("## Your task\n"));
}

#[test]
fn long_open_task_lists_are_cut_with_a_pointer() {
    let tasks = (0..TASK_LIMIT + 3)
        .map(|n| json!({"id":format!("t-{n}"),"from":"lead","status":"queued","body":"Job."}))
        .collect();
    let text = render(&Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::Several(tasks),
        roles: None,
        cards: Ok(Vec::new()),
    });
    assert!(text.contains(&format!("- `t-{}` from", TASK_LIMIT - 1)));
    assert!(!text.contains(&format!("- `t-{TASK_LIMIT}` from")));
    assert!(text.contains("- 3 more; `slopctl task list --received` lists all yours\n"));
}

#[test]
fn prime_shows_a_task_received_after_launch_instead_of_the_finished_launch_task() {
    let (endpoint, server) = serve_sequence(vec![
        (
            "200 OK",
            r#"{"tasks":[
              {"id":"t-7","from":"lead","to":"agent","status":"done","body":"Old."},
              {"id":"t-9","from":"lead","to":"agent","status":"queued","body":"New."}]}"#
                .to_owned(),
        ),
        ("200 OK", CATALOG.to_owned()),
    ]);
    RemoteCommand::Prime {
        task: Some("t-7".into()),
    }
    .run(&endpoint, "agent", true)
    .unwrap();
    let requests = server.join().unwrap().unwrap();
    assert!(
        requests.starts_with("GET /api/tasks?direction=received "),
        "{requests}"
    );
    assert!(!requests.contains("GET /api/tasks/t-7"), "{requests}");
}

#[test]
fn prime_reads_the_injected_task_and_boards_and_survives_refusals() {
    let words = ["prime".to_string()];
    let Command::Remote(command) = parse_command_with_task_id(&words, Some("t-7")).unwrap() else {
        panic!("prime is a remote command");
    };
    assert_eq!(
        command,
        RemoteCommand::Prime {
            task: Some("t-7".into())
        }
    );
    let (endpoint, server) = serve_sequence(vec![
        ("200 OK", r#"{"tasks":[]}"#.to_owned()),
        ("404 Not Found", r#"{"error":"task not found"}"#.to_owned()),
        (
            "403 Forbidden",
            r#"{"error":"board permission denied"}"#.to_owned(),
        ),
    ]);
    command.run(&endpoint, "agent", true).unwrap();
    let requests = server.join().unwrap().unwrap();
    // With nothing open, the launch task from SLOPWORLD_TASK_ID is read.
    assert!(
        requests.starts_with("GET /api/tasks?direction=received "),
        "{requests}"
    );
    assert!(requests.contains("GET /api/tasks/t-7 "), "{requests}");
    // Open cards need no discussion.
    assert!(
        requests.contains("GET /api/boards?summary=true "),
        "{requests}"
    );
}

#[test]
fn flow_names_only_real_commands() {
    // Every backticked span that starts with `slopctl` or a slopctl command must name a
    // real leaf command; placeholders (ID, NAME) and options end the command words.
    let spans = FLOW.split('`').skip(1).step_by(2);
    let mut checked = 0;
    for span in spans {
        let mut words: Vec<&str> = span.split_whitespace().collect();
        let explicit = words.first() == Some(&"slopctl");
        if explicit {
            words.remove(0);
        }
        let path: Vec<&str> = words
            .into_iter()
            .take_while(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
            .take_while(|word| !word.starts_with('-'))
            .collect();
        if path.is_empty() {
            continue;
        }
        match names_command(&path) {
            Some(true) => checked += 1,
            Some(false) => panic!("FLOW names `{span}`, which is not a slopctl command"),
            None if explicit => panic!("FLOW names `{span}`, which is not a slopctl command"),
            None => {}
        }
    }
    assert!(checked >= 10, "only {checked} commands checked");
}
