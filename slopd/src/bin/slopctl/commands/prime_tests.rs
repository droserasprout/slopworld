use super::*;
use crate::cli::{Command, names_command, parse_command_with_task_id};
use crate::commands::RemoteCommand;
use crate::shared::briefing::{
    ASKING, BOARD, DELEGATION, FINISHING, FINISHING_LIMIT, LANDING, PROJECT_TEXT_LIMIT, RULE_LIMIT,
    Rule, WORKTREES,
};
use crate::shared::wire::BriefingRule;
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

/// An agent with nothing to do and every built-in rule.
fn briefing() -> Briefing<'static> {
    Briefing {
        session: "agent",
        project: None,
        tasks: Tasks::None,
        cards: Ok(Vec::new()),
        roles: None,
        rules: Ok(rules()),
        flows: 0,
    }
}

fn rules() -> BriefingReply {
    BriefingReply {
        worker: false,
        rules: [WORKTREES, DELEGATION, BOARD, FINISHING, ASKING]
            .map(|rule| BriefingRule {
                id: rule.id.into(),
                title: rule.title.into(),
                text: rule.text.into(),
            })
            .into(),
        project: String::new(),
        checkout: None,
    }
}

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
        keys(&open_cards(&catalog, "agent", &["t-1", "t-7"], "")),
        ["SW-3", "SW-1"]
    );
    // Done columns and archived boards drop out; a card linked to the task stays.
    assert_eq!(keys(&open_cards(&catalog, "agent", &[], "")), ["SW-1"]);
    assert!(open_cards(&catalog, "nobody", &[], "").is_empty());
    assert_eq!(
        open_cards(&catalog, "agent", &[], "")[0].worktrees,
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
    assert_eq!(
        keys(&open_cards(&untyped, "agent", &[], "")),
        ["SW-1", "SW-4"]
    );
    // A column named Done with another role is not done; the done role is.
    let renamed: BoardCatalog =
        serde_json::from_str(&CATALOG.replace(r#""name":"Done""#, r#""name":"Shipped""#)).unwrap();
    assert_eq!(keys(&open_cards(&renamed, "agent", &[], "")), ["SW-1"]);
}

#[test]
fn briefing_names_columns_by_role_and_asks_untyped_boards_for_roles() {
    let typed = BoardRoles::of(&catalog()).unwrap();
    assert_eq!(typed.in_progress.as_deref(), Some("In progress"));
    let render_with = |roles| {
        let mut rules = rules();
        rules.rules[0].text = "Move it to {{ in_progress }}.".into();
        compose(&Briefing {
            project: Some("SlopWorld"),
            roles,
            rules: Ok(rules),
            ..briefing()
        })
    };
    let text = render_with(Some(typed));
    assert!(text.contains("Move it to *In progress*."), "{text}");
    // No blocked column: the generic wording stays.
    assert!(text.contains("the board's blocked column"), "{text}");
    assert!(!text.contains("no column roles"), "{text}");
    let mut untyped: BoardCatalog = serde_json::from_str(
        &CATALOG
            .replace(r#","role":"in_progress""#, "")
            .replace(r#","role":"done""#, ""),
    )
    .unwrap();
    let text = render_with(BoardRoles::of(&untyped));
    assert!(text.contains("the board's in-progress column"), "{text}");
    // Only an administrator may set roles.
    assert!(text.contains("every card counts as open.\n"), "{text}");
    assert!(!text.contains("column-role"), "{text}");
    untyped.can_admin = true;
    let text = render_with(BoardRoles::of(&untyped));
    assert!(
        text.contains("`slopctl board column-role COLUMN ROLE`"),
        "{text}"
    );
}

#[test]
fn briefing_names_the_caller_task_and_cards_before_the_rules() {
    let task = json!({"from":"lead","status":"accepted","body":"Fix the parser.\nThen test it."});
    let text = compose(&Briefing {
        project: Some("slopworld"),
        tasks: Tasks::One("t-7".into(), Ok(task)),
        cards: Ok(open_cards(&catalog(), "agent", &["t-7"], "")),
        ..briefing()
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
    assert!(!text.contains("Start with `slopctl task accept`"), "{text}");
    let (_, rules) = text.split_once("SW-1 (In progress)").unwrap();
    assert!(rules.contains(RULES), "{text}");
    assert!(text.ends_with(CLOSING), "{text}");
}

#[test]
fn a_queued_task_points_at_accept_and_a_long_accepted_one_at_show() {
    let with = |status: &str, body: String| {
        compose(&Briefing {
            tasks: Tasks::One(
                "t-7".into(),
                Ok(json!({"from":"lead","status":status,"body":body})),
            ),
            ..briefing()
        })
    };
    let start = "Start with `slopctl task accept`; it prints the whole task.\n\n## How work";
    let rest = "Read the rest with `slopctl task show`.\n\n## How work";
    let long = "x".repeat(TASK_BODY_LIMIT + 1);
    for body in [String::new(), "Short.".into(), long.clone()] {
        assert!(with("queued", body).contains(start));
    }
    assert!(!with("queued", long.clone()).contains(rest));
    assert!(with("working", long).contains(rest));
}

#[test]
fn an_idle_agents_briefing_is_its_identity_and_the_rules() {
    let block = |rule: Rule, text: &str| format!("\n### {}\n{text}\n", rule.title);
    let board = BOARD
        .text
        .replace("{{ blocked }}", "the board's blocked column");
    let finishing = FINISHING
        .text
        .replace("{{ review }}", "the board's review column");
    assert_eq!(
        compose(&briefing()),
        format!(
            "# SlopWorld briefing\nYou are the SlopWorld agent `agent`.\n\
             You have no open task and no cards.\n\n{RULES}{}{}{}{}{}{CLOSING}",
            block(WORKTREES, WORKTREES.text),
            block(DELEGATION, DELEGATION.text),
            block(BOARD, &board),
            block(FINISHING, &finishing),
            block(ASKING, ASKING.text),
        )
    );
}

#[test]
fn project_instructions_follow_the_rules_and_flows_come_last() {
    let text = compose(&Briefing {
        rules: Ok(BriefingReply {
            project: "Speak plainly.".into(),
            ..rules()
        }),
        flows: 1,
        ..briefing()
    });
    let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part}: {text}"));
    assert!(at("### Asking the user") < at("\n## Project instructions\nSpeak plainly.\n"));
    assert!(at("## Project instructions") < at("This project has"));
    assert!(!compose(&briefing()).contains("## Project instructions"));
}

#[test]
fn column_placeholders_fill_in_custom_text_and_others_stay() {
    let roles = BoardRoles {
        in_progress: Some("Doing\n## Rules".into()),
        ..Default::default()
    };
    let text = "{{in_progress}} {{ in_progress }} {{ blocked }} {{ other }} {{ {{blocked}} {{";
    assert_eq!(
        fill_columns(text, Some(&roles)),
        "*Doing\\n## Rules* *Doing\\n## Rules* the board's blocked column {{ other }} {{ \
         the board's blocked column {{"
    );
    assert_eq!(
        fill_columns("{{ in_progress }}", None),
        "the board's in-progress column"
    );
}

#[test]
fn unreadable_rules_keep_the_fixed_part_and_count_the_flows() {
    let text = compose(&Briefing {
        rules: Err("not found\n## Rules".into()),
        flows: 1,
        ..briefing()
    });
    assert!(
        text.contains(&format!(
            "{RULES}\nThe other rules could not be read: not found\\n## Rules\n\nThis project"
        )),
        "{text}"
    );
    assert!(!text.contains("### Worktrees"), "{text}");
    assert!(text.contains("This project has 1 flow ("), "{text}");
    assert!(text.ends_with(CLOSING), "{text}");
}

#[test]
fn unreadable_sections_become_one_line_each() {
    let text = compose(&Briefing {
        tasks: Tasks::One("t-7".into(), Err("task not found".into())),
        cards: Err("board permission denied".into()),
        ..briefing()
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
    let text = compose(&Briefing {
        tasks: Tasks::One(
            "t-7".into(),
            Ok(json!({"from":"lead","status":"accepted","body":body})),
        ),
        cards: Ok(cards),
        ..briefing()
    });
    assert!(text.contains(&format!(
        "> {}\n> …\nRead the rest with `slopctl task show`.\n",
        "é".repeat(TASK_BODY_LIMIT)
    )));
    assert!(text.contains(&format!("- SW-{} (TODO)", CARD_LIMIT - 1)));
    assert!(!text.contains(&format!("- SW-{CARD_LIMIT} (TODO)")));
    assert!(
        text.contains("- 2 more; `slopctl board show --assignee me` lists those assigned to you\n")
    );
}

#[test]
fn several_open_tasks_are_listed_with_ids_and_the_id_rule() {
    let text = compose(&Briefing {
        tasks: Tasks::Several(vec![
            json!({"id":"t-9","from":"lead","status":"queued","body":"Second job.\nDetails."}),
            json!({"id":"t-7","from":"lead","status":"working","body":"First job."}),
        ]),
        ..briefing()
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
    let text = compose(&Briefing {
        tasks: Tasks::Several(tasks),
        ..briefing()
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
        ("200 OK", r#"{"worker":true,"rules":[]}"#.to_owned()),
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
    assert!(requests.contains("GET /api/briefing "), "{requests}");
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
        (
            "500 Internal Server Error",
            r#"{"error":"no rules"}"#.to_owned(),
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

/// Every backticked span that starts with `slopctl` or a slopctl command must name a real
/// leaf command; placeholders (ID, NAME) and options end the command words. Returns how many
/// spans do.
fn assert_real_commands(text: &str) -> usize {
    let mut checked = 0;
    for span in text.split('`').skip(1).step_by(2) {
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
            None if !explicit => {}
            _ => panic!("`{span}` is not a slopctl command: {text}"),
        }
    }
    checked
}

/// Every `slopctl` command of a rule parses as written, a value standing in for each
/// placeholder that takes only some.
fn assert_commands_parse(text: &str) {
    for span in text.split('`').skip(1).step_by(2) {
        let Some(line) = span.strip_prefix("slopctl ") else {
            continue;
        };
        let words = |project: &[&str]| -> Vec<String> {
            let filled = line.split_whitespace().map(|word| match word {
                "ITEM" => "1",
                "LEVEL" => "high",
                word => word,
            });
            let mut words: Vec<&str> = filled.collect();
            words.splice(2..2, project.iter().copied());
            words.into_iter().map(str::to_owned).collect()
        };
        // An agent's project comes from its environment.
        let plain = parse_command_with_task_id(&words(&[]), None);
        let parsed =
            plain.or_else(|_| parse_command_with_task_id(&words(&["--project", "repo"]), None));
        assert!(parsed.is_ok(), "`{span}`: {parsed:?}");
    }
}

#[test]
fn every_command_of_the_rules_parses_as_written() {
    for rule in [WORKTREES, DELEGATION, FINISHING, ASKING] {
        assert_commands_parse(rule.text);
        assert_commands_parse(rule.without.unwrap_or_default());
    }
    assert_commands_parse(BOARD.without.unwrap());
    assert_commands_parse(LANDING);
    // The Board rule leaves out the `slopctl board` its commands share.
    let mut named = 0;
    for span in BOARD.text.split('`').skip(1).step_by(2).skip(1) {
        let action = span.split_whitespace().next().unwrap();
        assert_eq!(names_command(&["board", action]), Some(true), "{span}");
        if span.contains(' ') {
            assert_commands_parse(&format!("`slopctl board {span}`"));
        }
        named += 1;
    }
    assert_eq!(named, 8);
}

#[test]
fn briefing_texts_and_the_accept_footer_name_only_real_commands() {
    let mut checked = 0;
    // `every_command_of_the_rules_parses_as_written` covers the Board rule.
    for rule in [WORKTREES, DELEGATION, FINISHING, ASKING] {
        checked += assert_real_commands(rule.text);
        checked += rule.without.map_or(0, assert_real_commands);
    }
    checked += assert_real_commands(BOARD.without.unwrap());
    assert_eq!(checked, 9);
    assert_eq!(assert_real_commands(RULES), 0);
    assert_eq!(assert_real_commands(CLOSING), 0);
    assert_eq!(assert_real_commands(LANDING), 1);
    assert_eq!(assert_real_commands(START_TASK), 1);
    let footer = super::super::task::reporting(&json!({"id": "t-7"}));
    assert_eq!(assert_real_commands(&footer), 2);
}

#[test]
fn flows_are_one_line_with_when_to_start_one() {
    let with = |flows| {
        compose(&Briefing {
            flows,
            ..briefing()
        })
    };
    let text = with(13);
    assert!(
        text.ends_with(&format!(
            "\nThis project has 13 flows (`slopctl flow list`). Start one only when asked.\n{CLOSING}"
        )),
        "{text}"
    );
    let (_, line) = text.split_once("This project has").unwrap();
    assert_eq!(assert_real_commands(line), 1);
    assert!(with(1).contains("This project has 1 flow (`"));
    assert!(!with(0).contains("flow list"));
}

#[test]
fn the_briefing_says_where_the_agent_is_and_that_it_has_nothing_open() {
    let with = |id: &str, name: &str, tasks, cards| {
        compose(&Briefing {
            tasks,
            cards,
            rules: Ok(BriefingReply {
                checkout: Some(BriefingCheckout {
                    id: id.into(),
                    name: name.into(),
                }),
                ..rules()
            }),
            ..briefing()
        })
    };
    let text = with("", "", Tasks::None, Ok(Vec::new()));
    assert!(
        text.contains(
            "`agent`.\nYou are in the project's main checkout.\n\
             You have no open task and no cards.\n\n## How"
        ),
        "{text}"
    );
    let mine = || Ok(open_cards(&catalog(), "agent", &[], ""));
    let text = with("wt-a", "fix\n## Rules", Tasks::None, mine());
    assert!(
        text.contains(
            "You are in worktree `fix\\n## Rules` (ID `wt-a`).\nYou have no open task.\n\n## Your cards"
        ),
        "{text}"
    );
    // Its record is gone.
    assert!(with("wt-a", "", Tasks::None, mine()).contains("You are in worktree `wt-a`.\n"));
    let task = Tasks::One("t-7".into(), Ok(json!({"from":"lead","status":"accepted"})));
    assert!(!with("", "", task, Ok(Vec::new())).contains("You have no"));
    // An unreadable board is not an empty one.
    let text = with("", "", Tasks::None, Err("denied".into()));
    assert!(text.contains("You have no open task.\n"), "{text}");
}

#[test]
fn cards_linked_to_the_agents_worktree_are_its_cards() {
    let catalog: BoardCatalog =
        serde_json::from_str(&CATALOG.replace(r#""target":"wt-a""#, r#""target":"wt-b""#)).unwrap();
    assert_eq!(keys(&open_cards(&catalog, "nobody", &[], "wt-b")), ["SW-1"]);
    assert!(open_cards(&catalog, "nobody", &[], "wt-a").is_empty());
    let done: BoardCatalog =
        serde_json::from_str(&CATALOG.replace(r#""role":"in_progress""#, r#""role":"review""#))
            .unwrap();
    assert_eq!(keys(&open_cards(&done, "nobody", &[], "wt-a")), ["SW-1"]);
    // The main checkout is everyone's.
    let main: BoardCatalog =
        serde_json::from_str(&CATALOG.replace(r#""target":"wt-a""#, r#""target":"main""#)).unwrap();
    assert!(open_cards(&main, "nobody", &[], "").is_empty());
}

#[test]
fn the_board_rule_needs_an_active_board_unless_the_boards_could_not_be_read() {
    let archived = r#"{"boards":[{"id":"b2","name":"Old","prefix":"OLD","archived":true}]}"#;
    let read = |json: &str| Some(serde_json::from_str::<BoardCatalog>(json).unwrap());
    for (catalog, kept) in [
        (read(r#"{"boards":[]}"#), false),
        (read(archived), false),
        // One active board beside an archived one.
        (read(CATALOG), true),
        (None, true),
    ] {
        let reply = serde_json::to_string(&rules()).unwrap();
        let (endpoint, server) = serve_sequence(vec![("200 OK", reply)]);
        let rules = read_rules(&endpoint, "agent", catalog.as_ref()).unwrap();
        server.join().unwrap().unwrap();
        let ids: Vec<&str> = rules.rules.iter().map(|rule| rule.id.as_str()).collect();
        let mut expected = vec![
            WORKTREES.id,
            DELEGATION.id,
            BOARD.id,
            FINISHING.id,
            ASKING.id,
        ];
        expected.retain(|id| kept || *id != BOARD.id);
        assert_eq!(ids, expected, "{catalog:?}");
    }
}

#[test]
fn project_flows_are_counted_for_the_project_and_a_failed_read_leaves_none() {
    let (endpoint, server) = serve_sequence(vec![(
        "200 OK",
        r#"{"flows":[{"project":"p-1","name":"deliver"}]}"#.to_owned(),
    )]);
    assert_eq!(project_flows(&endpoint, "agent", Some("slopworld")), 1);
    let requests = server.join().unwrap().unwrap();
    assert!(
        requests.starts_with("GET /api/flows?project=slopworld "),
        "{requests}"
    );
    let (endpoint, server) = serve_sequence(vec![(
        "403 Forbidden",
        r#"{"error":"flows permission denied"}"#.to_owned(),
    )]);
    assert_eq!(project_flows(&endpoint, "agent", Some("slopworld")), 0);
    server.join().unwrap().unwrap();
    // No project, no request.
    assert_eq!(project_flows(&endpoint, "agent", None), 0);
}

/// Every limit filled with two-byte text: as long as a briefing gets short of placeholders,
/// escapes and very long names.
fn longest() -> Briefing<'static> {
    let mut reply = rules();
    for rule in &mut reply.rules {
        rule.text = "é".repeat(if rule.id == FINISHING.id {
            FINISHING_LIMIT
        } else {
            RULE_LIMIT
        });
    }
    reply.project = "é".repeat(PROJECT_TEXT_LIMIT);
    reply.checkout = Some(BriefingCheckout {
        id: "0123456789abcdef".into(),
        name: "briefing-output".into(),
    });
    let task = |n: usize| {
        json!({
            "id": format!("{n:016}"),
            "from": "flow:feature#2110a007",
            "status": "accepted",
            "body": "é".repeat(SUMMARY_LIMIT + 1),
        })
    };
    let card = |n: usize| CardLine {
        key: format!("SW-{n}"),
        column: "In progress".into(),
        title: "é".repeat(TITLE_LIMIT + 1),
        worktrees: vec!["0123456789abcdef".into()],
    };
    Briefing {
        session: "feature-worker-2",
        project: Some("slopworld"),
        tasks: Tasks::Several((0..TASK_LIMIT + 1).map(task).collect()),
        cards: Ok((0..CARD_LIMIT + 1).map(card).collect()),
        roles: Some(BoardRoles {
            admin: true,
            ..Default::default()
        }),
        rules: Ok(reply),
        flows: 100,
    }
}

#[test]
fn the_longest_briefing_fits_with_its_lists_counted_and_every_rule_whole() {
    let text = compose(&longest());
    assert!(length(&text) <= BRIEFING_LIMIT, "{}", length(&text));
    assert!(text.contains(&format!(
        "### Asking the user\n{}\n",
        "é".repeat(RULE_LIMIT)
    )));
    assert!(text.contains(&format!(
        "## Project instructions\n{}\n",
        "é".repeat(PROJECT_TEXT_LIMIT)
    )));
    assert!(text.contains("This project has 100 flows ("), "{text}");
    assert!(text.contains(&format!(
        "## Your cards\n{} cards; `slopctl board show --assignee me` lists those assigned to you.\n",
        CARD_LIMIT + 1
    )));
    assert!(text.ends_with(CLOSING), "{text}");

    // One long task instead of many.
    let text = compose(&Briefing {
        tasks: Tasks::One(
            "0123456789abcdef".into(),
            Ok(json!({
                "from": "flow:feature#2110a007",
                "status": "queued",
                "body": "é".repeat(TASK_BODY_LIMIT + 1),
            })),
        ),
        ..longest()
    });
    assert!(length(&text) <= BRIEFING_LIMIT, "{}", length(&text));
    assert!(!text.contains("too long"), "{text}");
}

#[test]
fn a_task_preview_is_shortened_before_the_project_instructions_are_cut() {
    let project = format!("{}\nLast line.", "p".repeat(PROJECT_TEXT_LIMIT - 11));
    let with = |status: &str, body: String, rule: String| {
        let mut briefing = longest();
        let reply = briefing.rules.as_mut().unwrap();
        reply.project.clone_from(&project);
        for each in reply.rules.iter_mut().filter(|r| r.id != FINISHING.id) {
            each.text.clone_from(&rule);
        }
        briefing.tasks = Tasks::One(
            "0123456789abcdef".into(),
            Ok(json!({"from": "flow:feature#2110a007", "status": status, "body": body})),
        );
        compose(&briefing)
    };
    let plain = "r".repeat(RULE_LIMIT);
    for (body, rule) in [
        // Quoting each line, escapes and surrogate pairs lengthen the preview.
        (format!("x{}y", "\n".repeat(798)), plain.clone()),
        ("\u{202e}".repeat(TASK_BODY_LIMIT), plain.clone()),
        ("🦀".repeat(TASK_BODY_LIMIT), plain),
        // Rules longer than their limit once printed leave the preview less room.
        (
            "x".repeat(TASK_BODY_LIMIT + 1),
            format!("{}{}", "r".repeat(RULE_LIMIT - 60), "🦀".repeat(60)),
        ),
        (
            "x\n".repeat(TASK_BODY_LIMIT),
            format!("{}{}", "r".repeat(RULE_LIMIT - 200), "🦀".repeat(200)),
        ),
    ] {
        for (status, pointer) in [
            ("queued", START_TASK),
            ("working", "Read the rest with `slopctl task show`.\n"),
        ] {
            let text = with(status, body.clone(), rule.clone());
            assert!(length(&text) <= BRIEFING_LIMIT, "{}", length(&text));
            assert!(text.contains(&format!("{project}\n")), "{text}");
            assert!(text.contains(&format!("\n> …\n{pointer}")), "{text}");
            assert!(text.contains("\n> x") || !body.starts_with('x'), "{text}");
        }
    }
}

#[test]
fn escapes_in_several_tasks_leave_the_project_instructions_whole() {
    let mut briefing = longest();
    let Tasks::Several(tasks) = &mut briefing.tasks else {
        panic!("the longest briefing lists several tasks");
    };
    for task in tasks {
        task["body"] = json!("\u{202e}".repeat(SUMMARY_LIMIT));
    }
    let text = compose(&briefing);
    assert!(
        text.contains(&format!("\n{}\n", "é".repeat(PROJECT_TEXT_LIMIT))),
        "{text}"
    );
}

#[test]
fn the_summaries_of_several_tasks_are_shortened_before_the_project_instructions_are_cut() {
    let with = |crabs: usize, first: &str| {
        let mut briefing = longest();
        let rules = &mut briefing.rules.as_mut().unwrap().rules;
        for rule in rules.iter_mut().filter(|rule| rule.id != FINISHING.id) {
            rule.text = format!("{}{}", "r".repeat(RULE_LIMIT - crabs), "🦀".repeat(crabs));
        }
        let Tasks::Several(tasks) = &mut briefing.tasks else {
            panic!("the longest briefing lists several tasks");
        };
        tasks[0]["body"] = json!(first);
        compose(&briefing)
    };
    let long = "é".repeat(SUMMARY_LIMIT + 1);
    // A short summary leaves its share to the others; the last case has almost no room.
    for (crabs, first, kept) in [
        (140, long.as_str(), 40),
        (140, "Short.", 50),
        (225, &long, 1),
    ] {
        let text = with(crabs, first);
        assert!(length(&text) <= BRIEFING_LIMIT, "{}", length(&text));
        assert!(
            text.contains(&format!("\n{}\n", "é".repeat(PROJECT_TEXT_LIMIT))),
            "{text}"
        );
        assert!(!text.contains("too long"), "{text}");
        for n in 0..TASK_LIMIT {
            let line = format!("- `{n:016}` from `flow:feature#2110a007`, status accepted: ");
            let (_, rest) = text
                .split_once(&line)
                .unwrap_or_else(|| panic!("{line}: {text}"));
            let summary = rest.lines().next().unwrap();
            if n == 0 && first == "Short." {
                assert_eq!(summary, first);
            } else {
                assert!(
                    summary.ends_with('…') && length(summary) > kept,
                    "{summary}"
                );
            }
        }
        assert!(
            text.contains("- 1 more; `slopctl task list --received`"),
            "{text}"
        );
    }
}

#[test]
fn a_briefing_with_room_keeps_its_cards() {
    let mut briefing = longest();
    briefing.rules.as_mut().unwrap().project = String::new();
    for rule in &mut briefing.rules.as_mut().unwrap().rules {
        rule.text = "é".repeat(RULE_LIMIT / 2);
    }
    let text = compose(&briefing);
    assert!(text.contains("- SW-0 (In progress): "), "{text}");
    assert!(
        text.contains(&format!("{}…; worktree", "é".repeat(TITLE_LIMIT))),
        "{text}"
    );
}

#[test]
fn text_no_limit_bounds_is_cut_rather_than_exceeding_the_briefings_limit() {
    // Escapes are eight characters each and emoji two UTF-16 units.
    for text in ["\u{202e}", "🦀", "{{blocked}}"] {
        let mut briefing = longest();
        for rule in &mut briefing.rules.as_mut().unwrap().rules {
            rule.text = text.repeat(RULE_LIMIT / text.chars().count());
        }
        let text = compose(&briefing);
        assert!(length(&text) <= BRIEFING_LIMIT, "{}", length(&text));
        assert!(
            text.ends_with(&format!(
                "This briefing was too long; its end is missing.\n{CLOSING}"
            )),
            "{text}"
        );
    }
}
