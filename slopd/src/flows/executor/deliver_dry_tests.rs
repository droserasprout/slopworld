//! The Deliver template dry-run end to end: the engine's dry-run entry point over the real
//! executor in `DryRun` mode, on the executor fixture's project. Reads execute for real; every
//! write answers a placeholder, so the run reaches `ask.host`, takes its first choice (Land)
//! and ends done, and nothing changes. With `demo_vm` off it never offers Deploy or runs
//! `vm-live`.
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::config::{LibraryItemCfg, LibraryItemKind};
use crate::flows::engine::dry::DryRunRequest;
use crate::flows::engine::harness::FakeHost;
use crate::flows::engine::host::{EngineHost, Grant};
use crate::flows::engine::service::{Engine, Evaluator};

/// Rows in every table of `flows.sqlite3`.
fn rows(path: &std::path::Path) -> Vec<(String, i64)> {
    let db = crate::flows::store::open(path).unwrap();
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    tables
        .into_iter()
        .map(|table| {
            let count = db
                .query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

/// A dry call's placeholder value.
fn dry_value(entry: &crate::flows::engine::runs::JournalEntry) -> &Json {
    match entry.outcome.as_ref() {
        Some(crate::flows::store::Outcome::Value(value)) => value,
        other => panic!("{} answered {other:?}", entry.call.name),
    }
}

async fn task_count(fixture: &Fixture) -> usize {
    fixture
        .app
        .sessions
        .task_store()
        .all_tasks_async()
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn a_dry_run_of_the_deliver_template_reaches_ask_host_lands_and_changes_nothing() {
    dry_deliver(json!({"worktree": TREE, "agent": "agent"}), &["host.run"]).await;
}

#[tokio::test]
async fn a_dry_run_without_the_demo_vm_never_offers_deploy_or_runs_vm_live() {
    let ask = dry_deliver(
        json!({"worktree": TREE, "agent": "agent", "demo_vm": false}),
        &[],
    )
    .await;
    let choices: Vec<&str> = ask["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|choice| choice["key"].as_str().unwrap())
        .collect();
    assert_eq!(choices, ["land", "changes"]);
}

/// The Deliver template with `true` for `vm-live`, which only a host with a demo VM has on
/// its PATH. A dry run resolves the program but never runs it.
fn deliver_text() -> String {
    let template = crate::flows::templates::all()
        .iter()
        .find(|template| template.name == "deliver")
        .unwrap();
    template.text.replace("\"vm-live\"", "\"true\"")
}

/// Dry-runs Deliver with `inputs` and checks the path to `ask.host`, then `between` before the
/// land, and that nothing changed. Returns the ask's arguments.
async fn dry_deliver(inputs: Json, between: &[&str]) -> Json {
    let fixture = Fixture::with(&[], |config| {
        config.library = vec![LibraryItemCfg {
            kind: LibraryItemKind::Prompt,
            project: "repo".into(),
            ..LibraryItemCfg::named("review-worktree").with_text("Review {{ cards }}")
        }];
    })
    .await;
    let host = Arc::new(FakeHost::default());
    host.save_in(PROJECT, "deliver", &deliver_text(), FlowMode::On);
    *host.grant.lock().unwrap() = Grant {
        permissions: fixture.ctx().permissions,
        host_commands: vec!["true".into()],
        ..Grant::default()
    };
    let path = fixture.app.services.decisions.path().to_owned();
    let engine = Arc::new(Engine::new(
        path.clone(),
        Arc::clone(&host) as Arc<dyn EngineHost>,
        DaemonExecutor::new(&fixture.app, FakeRuns::default()),
        Evaluator::InProcess,
    ));

    let head = run_git(&fixture.tree, &["rev-parse", "HEAD"]);
    let tasks = task_count(&fixture).await;
    let before = rows(&path);

    let report = engine
        .dry_run(DryRunRequest {
            project: PROJECT.into(),
            flow: "deliver".into(),
            event: None,
            inputs,
            caller_agent: None,
            starter: crate::flows::engine::starts::Starter::Host,
        })
        .await
        .unwrap();

    let calls: Vec<&str> = report
        .calls
        .iter()
        .map(|entry| entry.call.name.as_str())
        .collect();
    let asked = calls
        .iter()
        .position(|name| *name == "ask.host")
        .unwrap_or_else(|| panic!("no ask.host in {calls:?}: {}", report.error));
    assert_eq!(
        calls[..asked],
        [
            "worktree.rebase",
            "prompt",
            "worker.spawn",
            "worker.result",
            "card.update"
        ],
        "{}",
        report.error
    );
    let ask = &report.calls[asked];
    assert!(
        ask.call.args["text"]
            .as_str()
            .unwrap()
            .starts_with("feature: "),
        "{:?}",
        ask.call.args
    );
    let answer = dry_value(ask);
    assert!(
        answer["$dry_run"]
            .as_str()
            .unwrap()
            .starts_with("would ask"),
        "{answer}"
    );

    // A dry ask.host answers the first choice, Land: Deliver checks the demo VM when it has
    // one and lands (dry), and the run ends done.
    assert_eq!(report.outcome, "done", "{}", report.error);
    let expected: Vec<&str> = std::iter::once("ask.host")
        .chain(between.iter().copied())
        .chain(std::iter::once("worktree.land"))
        .collect();
    assert_eq!(calls[asked..], expected, "{}", report.error);
    let landed = dry_value(report.calls.last().unwrap());
    assert!(
        landed["$dry_run"]
            .as_str()
            .unwrap()
            .starts_with("would land"),
        "{landed}"
    );
    // Nothing happened: no engine or decision rows, no tasks, the worktree where it was.
    assert_eq!(rows(&path), before);
    assert_eq!(task_count(&fixture).await, tasks);
    assert_eq!(run_git(&fixture.tree, &["rev-parse", "HEAD"]), head);
    assert!(host.recorded.lock().unwrap().is_empty());
    assert!(host.changed.lock().unwrap().is_empty());
    ask.call.args.clone()
}
