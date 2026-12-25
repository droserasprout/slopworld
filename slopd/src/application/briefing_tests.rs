use super::*;
use crate::shared::briefing::{ASKING, BOARD, DELEGATION, RULE_LIMIT, WORKTREES};

fn project() -> ProjectCfg {
    ProjectCfg {
        id: "0000000000000001".into(),
        name: "repo".into(),
        instructions: "Speak plainly.\n".into(),
        ..Default::default()
    }
}

/// An agent allowed everything the rules mention.
fn allowed() -> (AgentPermissions, WorkerPolicy) {
    (
        AgentPermissions {
            worktrees: crate::config::ProjectScope::Project,
            ..Default::default()
        },
        WorkerPolicy {
            enabled: true,
            ..Default::default()
        },
    )
}

fn agent_briefing(
    settings: &InstructionsCfg,
    (permissions, workers): &(AgentPermissions, WorkerPolicy),
    project: Option<&ProjectCfg>,
) -> wire::BriefingReply {
    briefing(
        settings,
        &Reader::Agent {
            worker: true,
            permissions,
            workers,
            project,
        },
    )
}

fn texts(reply: &wire::BriefingReply) -> Vec<(&str, &str)> {
    reply
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule.text.as_str()))
        .collect()
}

/// What `id` prints for an agent with `access`, under settings that customize every rule.
fn custom_text(id: &str, access: &(AgentPermissions, WorkerPolicy)) -> Option<String> {
    let block = || InstructionBlock {
        enabled: true,
        text: "Custom.".into(),
    };
    let settings = InstructionsCfg {
        worktrees: block(),
        delegation: block(),
        board: block(),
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
            (DELEGATION.id, DELEGATION.text),
            (BOARD.id, BOARD.text),
            (ASKING.id, ASKING.text),
        ]
    );
    assert_eq!(reply.rules[3].title, "Asking the user");
    assert_eq!(reply.project, "Speak plainly.");
    assert!(reply.worker);
    for rule in [WORKTREES, DELEGATION, BOARD, ASKING] {
        assert!(rule.text.chars().count() <= RULE_LIMIT, "{}", rule.id);
        assert!(!rule.text.contains("  "), "{}", rule.id);
    }
}

#[test]
fn missing_permissions_replace_even_custom_rules_with_the_fixed_line() {
    let without = |rule: &Rule| rule.without.map(str::to_owned);
    let custom = Some("Custom.".to_owned());

    let mut access = allowed();
    assert_eq!(custom_text(WORKTREES.id, &access), custom);
    access.0.worktrees = crate::config::ProjectScope::Deny;
    assert_eq!(custom_text(WORKTREES.id, &access), without(&WORKTREES));

    let mut access = allowed();
    assert_eq!(custom_text(DELEGATION.id, &access), custom);
    access.1.all_templates = false;
    assert_eq!(custom_text(DELEGATION.id, &access), without(&DELEGATION));
    access.1.templates.insert("reviewer".into());
    assert_eq!(custom_text(DELEGATION.id, &access), custom);
    access.1.enabled = false;
    assert_eq!(custom_text(DELEGATION.id, &access), without(&DELEGATION));

    for (level, expected) in [
        (BoardAccess::Admin, custom.clone()),
        (BoardAccess::Write, custom),
        (BoardAccess::Read, without(&BOARD)),
        (BoardAccess::Off, None),
    ] {
        let mut access = allowed();
        access.0.board_access = level;
        assert_eq!(custom_text(BOARD.id, &access), expected, "{level:?}");
        access.0.own_project_board = false;
        assert_eq!(custom_text(BOARD.id, &access), None, "{level:?}");
        access.0.visible_boards.insert("0000000000000002".into());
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
            [(BOARD.id, BOARD.text), (ASKING.id, ASKING.text)]
        );
    }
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
            (DELEGATION.id, DELEGATION.text),
            (BOARD.id, BOARD.text)
        ]
    );
    assert!(!reply.worker);
    assert_eq!(reply.project, "");
}
