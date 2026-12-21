use std::collections::BTreeSet;

use super::*;
use crate::config::{AgentPermissions, WorkerPolicy};
use crate::flows::engine::check::check_text;
use crate::flows::engine::evaluate::Sources;

fn facts(text: &str) -> FlowFacts {
    check_text("f.star", text, &Sources::new())
        .facts
        .expect("the flow parses")
}

fn names(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn column(name: &str, role: Option<&str>) -> ColumnRef {
    ColumnRef {
        id: name.to_lowercase(),
        name: name.into(),
        role: role.map(str::to_owned),
    }
}

fn workspace(owner: Owner) -> LiveWorkspace {
    LiveWorkspace {
        templates: names(&["claude-reviewer"]),
        agents: names(&["alice"]),
        columns: Some(vec![
            column("Backlog", Some("backlog")),
            column("Review", Some("review")),
            column("Staging", None),
        ]),
        prompts: names(&["review-worktree"]),
        owner,
    }
}

fn host() -> Owner {
    Owner::Present {
        label: "host".into(),
        grant: Grant::host(&names(&["vm-live"])),
    }
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<(&str, &str)> {
    diagnostics
        .iter()
        .map(|d| (d.code.as_str(), d.message.as_str()))
        .collect()
}

const NAMES: &str = r#"
def main(wt: Worktree):
    worker.spawn(template="claude-reviewer", task=prompt("review-worktree"), worktree=wt)
    worker.spawn(template="ghost", task=prompt("missing"), worktree=wt)
    task.send(to="alice", text="hi", timeout="1h")
    task.send(to="nobody", text="hi", timeout="1h")
    task.send(to="host", text="hi", timeout="1h")
    card.update(wt.cards, column="review")
    card.update(wt.cards, column="Staging")
    card.update(wt.cards, column="nowhere")
    agent.prompt("carol", "hello")

flow(name="n", on=[start(), card.moved(to="limbo")], inputs={"wt": param.worktree()}, key="wt", main=main)
"#;

#[test]
fn unknown_templates_agents_columns_and_prompts_are_errors() {
    let found = workspace(host()).check(&facts(NAMES));
    let found = codes(&found);
    assert!(found.contains(&("unknown-template", "worker.spawn: no agent template `ghost`")), "{found:?}");
    assert!(found.contains(&("unknown-prompt", "prompt: no Library prompt `missing`")));
    assert!(found.contains(&("unknown-agent", "task.send: no agent `nobody`")));
    assert!(found.contains(&("unknown-agent", "agent.prompt: no agent `carol`")));
    assert!(found.contains(&(
        "unknown-column",
        "card.update: the project board has no column `nowhere`"
    )));
    assert!(found.contains(&(
        "unknown-column",
        "card.moved(to=): the project board has no column `limbo`"
    )));
    assert_eq!(found.len(), 6, "roles, names and `host` are known: {found:?}");
    let all = workspace(host()).check(&facts(NAMES));
    assert!(all.iter().all(|d| d.severity == Severity::Error && d.stage == Stage::Workspace));
    let template = all.iter().find(|d| d.code == "unknown-template").expect("template");
    assert_eq!((template.path.as_str(), template.range.line), ("f.star", 4));
}

#[test]
fn a_project_without_a_board_has_its_columns_unchecked() {
    let mut live = workspace(host());
    live.columns = None;
    assert!(live.check(&facts(NAMES)).iter().all(|d| d.code != "unknown-column"));
}

const USES: &str = r#"
def main(wt: Worktree):
    card.update(wt.cards, column="review")
    worker.spawn(template="claude-reviewer", task="review", worktree=wt)
    wt.rebase(onto="main")
    checks.run(wt, timeout="1h")
    host.run("vm-live", [wt.name])
    return wt.land()

flow(name="u", on=start(), inputs={"wt": param.worktree()}, key="wt", main=main,
     limits=limits(host_commands=["vm-live"]))
"#;

#[test]
fn the_user_owns_everything_but_ungranted_host_commands() {
    assert_eq!(codes(&workspace(host()).check(&facts(USES))), vec![]);
    let ungranted = Owner::Present {
        label: "host".into(),
        grant: Grant::host(&BTreeSet::new()),
    };
    let found = workspace(ungranted).check(&facts(USES));
    assert_eq!(
        codes(&found),
        vec![(
            "owner-permission",
            "host may not run host commands vm-live: limits(host_commands=) must be within the owner's host_commands"
        )]
    );
}

#[test]
fn an_owner_lacking_a_permission_the_flow_uses_is_an_error() {
    let agent = Owner::Present {
        label: "alice".into(),
        grant: Grant {
            permissions: AgentPermissions {
                board_access: crate::config::BoardAccess::Read,
                ..AgentPermissions::default()
            },
            workers: WorkerPolicy::default(),
        },
    };
    let found = workspace(agent).check(&facts(USES));
    let messages: Vec<&str> = found.iter().map(|d| d.message.as_str()).collect();
    assert!(found.iter().all(|d| d.code == "owner-permission"), "{messages:?}");
    for expected in [
        "card.update: the flow's owner alice lacks board write access",
        "worker.spawn: the flow's owner alice lacks spawning workers with this template (its worker policy)",
        "wt.rebase: the flow's owner alice lacks worktrees",
        "checks.run: the flow's owner alice lacks worktrees",
        "wt.land: the flow's owner alice lacks worktrees and land",
    ] {
        assert!(messages.contains(&expected), "{expected}: {messages:?}");
    }
    assert!(messages.iter().any(|m| m.starts_with("alice may not run host commands vm-live")));

    let granted = Owner::Present {
        label: "alice".into(),
        grant: Grant {
            permissions: AgentPermissions {
                worktrees: true,
                land: true,
                host_commands: names(&["vm-live"]),
                ..AgentPermissions::default()
            },
            workers: WorkerPolicy {
                enabled: true,
                ..WorkerPolicy::default()
            },
        },
    };
    assert_eq!(codes(&workspace(granted).check(&facts(USES))), vec![]);
}

#[test]
fn a_gone_owner_makes_the_flow_invalid() {
    let found = workspace(Owner::Gone { name: "alice".into() }).check(&facts(USES));
    assert_eq!(
        codes(&found),
        vec![(
            "owner-gone",
            "the flow's owner alice no longer exists; save the flow to make it yours"
        )]
    );
}
