use std::collections::BTreeSet;

use super::*;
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
        shadowed: None,
    }
}

fn workspace() -> LiveWorkspace {
    LiveWorkspace {
        templates: names(&["claude-reviewer"]),
        agents: names(&["alice"]),
        columns: Some(vec![
            column("Backlog", Some("backlog")),
            column("Review", Some("review")),
            column("Staging", None),
        ]),
        prompts: names(&["review-worktree"]),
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
    let found = workspace().check(&facts(NAMES));
    let found = codes(&found);
    assert!(
        found.contains(&(
            "unknown-template",
            "worker.spawn: no agent template `ghost`"
        )),
        "{found:?}"
    );
    assert!(found.contains(&("unknown-prompt", "prompt: no Library prompt `missing`")));
    assert!(found.contains(&("unknown-agent", "task.send: no agent `nobody`")));
    assert!(found.contains(&("unknown-agent", "agent.prompt: no agent `carol`")));
    assert!(found.contains(&(
        "unknown-column",
        "card.update: the project board has no column `nowhere` (its columns: Backlog, Review, Staging)"
    )));
    assert!(found.contains(&(
        "unknown-column",
        "card.moved(to=): the project board has no column `limbo` (its columns: Backlog, Review, Staging)"
    )));
    assert_eq!(
        found.len(),
        6,
        "roles, names and `host` are known: {found:?}"
    );
    let all = workspace().check(&facts(NAMES));
    assert!(
        all.iter()
            .all(|d| d.severity == Severity::Error && d.stage == Stage::Workspace)
    );
    let template = all
        .iter()
        .find(|d| d.code == "unknown-template")
        .expect("template");
    assert_eq!((template.path.as_str(), template.range.line), ("f.star", 4));
}

#[test]
fn a_project_without_a_board_has_its_columns_unchecked() {
    let mut live = workspace();
    live.columns = None;
    assert!(
        live.check(&facts(NAMES))
            .iter()
            .all(|d| d.code != "unknown-column")
    );
}
