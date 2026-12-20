use super::*;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn input(name: &str, kind: &str, default_json: Option<&str>) -> FlowInput {
    FlowInput {
        name: name.into(),
        kind: kind.into(),
        default_json: default_json.map(str::to_owned),
        ..FlowInput::default()
    }
}

fn deliver() -> Vec<FlowInput> {
    vec![
        input("worktree", "worktree", None),
        input("agent", "agent", Some("\"attached\"")),
        input("rounds", "int", Some("6")),
        input("land", "bool", Some("false")),
        FlowInput {
            choices: vec!["main".into(), "next".into()],
            ..input("onto", "choice", Some("\"main\""))
        },
    ]
}

fn parse(declared: &[FlowInput], text: &str, caller: Option<&str>) -> Result<Value, String> {
    let json = inputs_json(
        "deliver",
        declared,
        parse_flags(&words(text))?,
        caller,
        Required::All,
    )?;
    serde_json::from_str(&json).map_err(|error| error.to_string())
}

#[test]
fn flags_take_spaced_or_equals_values_and_bare_booleans() {
    assert_eq!(
        parse_flags(&words("--worktree wt-a --on-branch=x --land")).unwrap(),
        vec![
            ("worktree".to_owned(), Some("wt-a".to_owned())),
            ("on_branch".to_owned(), Some("x".to_owned())),
            ("land".to_owned(), None),
        ]
    );
    assert!(
        parse_flags(&words("wt-a"))
            .unwrap_err()
            .contains("Expected an input flag")
    );
    assert!(
        parse_flags(&words("--x 1 --x 2"))
            .unwrap_err()
            .contains("given twice")
    );
}

#[test]
fn values_follow_the_declared_kinds_and_an_agent_caller_fills_attached() {
    assert_eq!(
        parse(
            &deliver(),
            "--worktree wt-a --rounds 3 --land --onto next",
            Some("worker-1")
        )
        .unwrap(),
        serde_json::json!({
            "worktree": "wt-a", "agent": "worker-1", "rounds": 3, "land": true, "onto": "next"
        })
    );
    // The user leaves the attached agent to the daemon; explicit values win for agents too.
    assert_eq!(
        parse(&deliver(), "--worktree wt-a", None).unwrap(),
        serde_json::json!({"worktree": "wt-a"})
    );
    assert_eq!(
        parse(
            &deliver(),
            "--worktree wt-a --agent other",
            Some("worker-1")
        )
        .unwrap(),
        serde_json::json!({"worktree": "wt-a", "agent": "other"})
    );
}

#[test]
fn unknown_missing_and_malformed_inputs_are_refused_before_any_request() {
    let error = parse(&deliver(), "--worktree wt-a --json", None).unwrap_err();
    assert!(error.contains("has no input --json"), "{error}");
    assert!(error.contains("--worktree, --agent, --rounds"), "{error}");
    assert!(error.contains("go before the flow name"), "{error}");
    assert!(
        parse(&[], "--x 1", None)
            .unwrap_err()
            .contains("it declares no inputs")
    );
    assert_eq!(
        parse(&deliver(), "--rounds 2", None).unwrap_err(),
        "Flow deliver needs --worktree (worktree)."
    );
    assert!(
        parse(&deliver(), "--worktree w --rounds many", None)
            .unwrap_err()
            .contains("whole number")
    );
    assert!(
        parse(&deliver(), "--worktree w --land maybe", None)
            .unwrap_err()
            .contains("true or false")
    );
    assert!(
        parse(&deliver(), "--worktree w --onto side", None)
            .unwrap_err()
            .contains("one of main, next")
    );
    assert!(
        parse(&deliver(), "--worktree", None)
            .unwrap_err()
            .contains("needs a value")
    );
}

#[test]
fn a_dry_run_from_an_event_leaves_missing_inputs_to_the_event() {
    let json = inputs_json("deliver", &deliver(), Vec::new(), None, Required::None).unwrap();
    assert_eq!(json, "{}");
}

#[test]
fn kinds_and_defaults_read_as_help() {
    let inputs = deliver();
    assert_eq!(describe_kind(&inputs[4]), "choice: main, next");
    assert_eq!(describe_default(&inputs[0]), "required");
    assert!(describe_default(&inputs[1]).contains("calling agent"));
    assert_eq!(describe_default(&inputs[2]), "default: 6");
}
