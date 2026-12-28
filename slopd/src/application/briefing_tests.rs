use super::*;
use crate::shared::briefing::{
    ASKING, BOARD, CHECKS, DELEGATION, FINISHING, LANDING, TASK_CARD, WORKTREES,
};

fn project() -> ProjectCfg {
    ProjectCfg {
        checks: vec![crate::config::CheckCfg {
            name: "tests".into(),
            command: "true".into(),
            paths: Vec::new(),
            timeout_s: 60,
            network: false,
        }],
        id: "0000000000000001".into(),
        name: "repo".into(),
        instructions: "Speak plainly.\n".into(),
        ..Default::default()
    }
}

/// An agent allowed everything the rules mention.
fn allowed() -> AgentPermissions {
    AgentPermissions::default()
}

fn agent_briefing(
    settings: &InstructionsCfg,
    permissions: &AgentPermissions,
    project: Option<&ProjectCfg>,
) -> wire::BriefingReply {
    briefing(
        settings,
        &Reader::Agent {
            worker: true,
            attached: true,
            permissions,
            project,
        },
    )
}

/// The finishing rule of an agent that may land.
fn landing() -> String {
    format!("{}{LANDING}", FINISHING.text)
}

/// The delegation rule of an agent that may edit cards.
fn delegation() -> String {
    format!("{}{TASK_CARD}", DELEGATION.text)
}

fn texts(reply: &wire::BriefingReply) -> Vec<(&str, &str)> {
    reply
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule.text.as_str()))
        .collect()
}

/// What `id` prints for an agent with `access`, under settings that customize every rule.
fn custom_text(id: &str, access: &AgentPermissions) -> Option<String> {
    let block = || InstructionBlock {
        enabled: true,
        text: "Custom.".into(),
    };
    let settings = InstructionsCfg {
        worktrees: block(),
        delegation: block(),
        board: block(),
        finishing: block(),
        asking: block(),
    };
    agent_briefing(&settings, access, Some(&project()))
        .rules
        .into_iter()
        .find(|rule| rule.id == id)
        .map(|rule| rule.text)
}

#[test]
fn an_allowed_agent_gets_every_builtin_rule_in_order_and_its_projects_text() {
    let reply = agent_briefing(&InstructionsCfg::default(), &allowed(), Some(&project()));
    assert_eq!(
        texts(&reply),
        [
            (WORKTREES.id, WORKTREES.text),
            (DELEGATION.id, delegation().as_str()),
            (BOARD.id, BOARD.text),
            (FINISHING.id, landing().as_str()),
            (ASKING.id, ASKING.text),
        ]
    );
    assert_eq!(reply.rules[4].title, "Asking the user");
    assert_eq!(reply.project, "Speak plainly.");
    assert!(reply.worker);
    for rule in [WORKTREES, DELEGATION, BOARD, FINISHING, ASKING] {
        assert!(rule.text.chars().count() <= rule.limit, "{}", rule.id);
        assert!(!rule.text.contains("  "), "{}", rule.id);
    }
}

#[test]
fn missing_permissions_replace_even_custom_rules_with_the_fixed_line() {
    let without = |rule: &Rule| rule.without.map(str::to_owned);
    let custom = Some("Custom.".to_owned());

    let mut access = allowed();
    assert_eq!(custom_text(WORKTREES.id, &access), custom);
    access.worktrees = crate::config::ProjectScope::Deny;
    assert_eq!(custom_text(WORKTREES.id, &access), without(&WORKTREES));

    let mut access = allowed();
    assert_eq!(custom_text(DELEGATION.id, &access), custom);
    access.spawn = crate::config::ProjectScope::Deny;
    assert_eq!(custom_text(DELEGATION.id, &access), without(&DELEGATION));

    for (level, expected) in [
        (BoardAccess::Admin, custom.clone()),
        (BoardAccess::Write, custom),
        (BoardAccess::Read, without(&BOARD)),
        (BoardAccess::Off, None),
    ] {
        let mut access = allowed();
        access.board_access = level;
        assert_eq!(custom_text(BOARD.id, &access), expected, "{level:?}");
        access.boards = crate::config::BoardScope::All;
        assert_eq!(custom_text(BOARD.id, &access), expected, "{level:?}");
    }
}

#[test]
fn an_agent_without_a_project_gets_no_board_asking_or_project_text() {
    let reply = agent_briefing(&InstructionsCfg::default(), &allowed(), None);
    assert_eq!(
        texts(&reply),
        [
            (WORKTREES.id, WORKTREES.text),
            (DELEGATION.id, DELEGATION.text)
        ]
    );
    assert_eq!(reply.project, "");
}

#[test]
fn a_rule_switched_off_prints_nothing_and_a_blank_one_the_builtin_text() {
    let settings = InstructionsCfg {
        worktrees: InstructionBlock {
            enabled: false,
            text: "Custom.".into(),
        },
        delegation: InstructionBlock {
            enabled: false,
            text: String::new(),
        },
        board: InstructionBlock {
            enabled: true,
            text: " \n".into(),
        },
        ..Default::default()
    };
    // Neither the text nor, without the permission, the fixed line.
    for access in [allowed(), Default::default()] {
        let reply = agent_briefing(&settings, &access, Some(&project()));
        assert_eq!(
            texts(&reply),
            [
                (BOARD.id, BOARD.text),
                (FINISHING.id, landing().as_str()),
                (ASKING.id, ASKING.text)
            ]
        );
    }
}

#[test]
fn finishing_follows_the_board_and_check_permissions_and_names_landing_only_with_it() {
    use crate::config::ProjectScope;
    let text = |access: &AgentPermissions| {
        let reply = agent_briefing(&InstructionsCfg::default(), access, Some(&project()));
        let rule = reply.rules.into_iter().find(|rule| rule.id == FINISHING.id);
        rule.map(|rule| rule.text)
    };
    assert_eq!(text(&allowed()), Some(landing()));
    let no_land = AgentPermissions {
        land: ProjectScope::Deny,
        ..allowed()
    };
    assert_eq!(text(&no_land), Some(FINISHING.text.to_owned()));
    let no_board = AgentPermissions {
        board_access: BoardAccess::Read,
        ..allowed()
    };
    assert_eq!(text(&no_board).as_deref(), FINISHING.without);
    let no_checks = AgentPermissions {
        worktrees: ProjectScope::Deny,
        ..allowed()
    };
    assert_eq!(text(&no_checks), None);
    // The user's own text stays as written.
    assert_eq!(
        custom_text(FINISHING.id, &allowed()).as_deref(),
        Some("Custom.")
    );
}

#[test]
fn finishing_mentions_checks_only_to_an_agent_that_can_run_them() {
    let text = |worker, attached, project: &ProjectCfg, permissions: &AgentPermissions| {
        let reader = Reader::Agent {
            worker,
            attached,
            permissions,
            project: Some(project),
        };
        let rules = briefing(&InstructionsCfg::default(), &reader).rules;
        let rule = rules.into_iter().find(|rule| rule.id == FINISHING.id);
        rule.unwrap().text
    };
    let unchecked = ProjectCfg {
        checks: Vec::new(),
        ..project()
    };
    let start = "Commit your work in the worktree. If the work has a card, comment";
    // A worker checks only the worktree it is attached to; another agent any it may manage.
    for (worker, attached, project, checks) in [
        (true, true, project(), true),
        (true, false, project(), false),
        (false, false, project(), true),
        (false, true, unchecked.clone(), false),
    ] {
        let text = text(worker, attached, &project, &allowed());
        assert_eq!(text.contains("slopctl check run"), checks, "{text}");
        assert_eq!(text.starts_with(start), !checks, "{text}");
        assert!(text.ends_with(LANDING), "{text}");
    }
    let reader = AgentPermissions {
        board_access: BoardAccess::Read,
        ..allowed()
    };
    let text = text(true, true, &unchecked, &reader);
    assert!(
        text.starts_with("Commit your work in the worktree. Say in"),
        "{text}"
    );
    assert!(FINISHING.text.contains(CHECKS));
    assert!(FINISHING.without.unwrap().contains(CHECKS));
}

#[test]
fn delegation_offers_a_card_only_to_an_agent_that_may_edit_it() {
    for (board_access, expected) in [
        (BoardAccess::Write, delegation()),
        (BoardAccess::Read, DELEGATION.text.to_owned()),
        (BoardAccess::Off, DELEGATION.text.to_owned()),
    ] {
        let access = AgentPermissions {
            board_access,
            ..allowed()
        };
        let reply = agent_briefing(&InstructionsCfg::default(), &access, Some(&project()));
        assert_eq!(reply.rules[1].text, expected);
    }
}

#[test]
fn a_custom_text_gets_no_addition_even_when_it_repeats_a_builtin_one() {
    let mut settings = InstructionsCfg::default();
    settings.finishing.enabled = false;
    settings.asking.text = FINISHING.text.into();
    settings.delegation.text = DELEGATION.text.into();
    let reply = agent_briefing(&settings, &allowed(), Some(&project()));
    assert_eq!(
        texts(&reply),
        [
            (WORKTREES.id, WORKTREES.text),
            (DELEGATION.id, DELEGATION.text),
            (BOARD.id, BOARD.text),
            (ASKING.id, FINISHING.text)
        ]
    );
}

#[test]
fn the_host_gets_every_enabled_rule_and_no_project_text() {
    let mut settings = InstructionsCfg::default();
    settings.asking.enabled = false;
    let reply = briefing(&settings, &Reader::Host);
    assert_eq!(
        texts(&reply),
        [
            (WORKTREES.id, WORKTREES.text),
            (DELEGATION.id, delegation().as_str()),
            (BOARD.id, BOARD.text),
            (FINISHING.id, landing().as_str())
        ]
    );
    assert!(!reply.worker);
    assert_eq!(reply.project, "");
}
