//! `worktree.*` and `checks.run` as a run on a real repository: reads, the run as the actor
//! of worktree events, permissions, refusals as values, and check verdicts.
use std::time::Duration;

use serde_json::{Value as Json, json};

use crate::flows::events::{Actor, EventKind, EventSource};
use crate::flows::exec::{Checked, Executed, Executor};
use crate::flows::executor::tests::{Fixture, TREE, ready};
use crate::flows::store::{Outcome, WaitSpec};
use crate::test_support::run_git;

fn worktree_ref() -> Json {
    json!({"$ref": "worktree", "id": TREE})
}

#[tokio::test]
async fn a_worktree_reads_its_branch_head_and_linked_cards() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Linked", "in_progress").await;
    let ctx = fixture.ctx();
    fixture
        .value(
            &ctx,
            "card.link",
            json!({"cards": card.key, "target": worktree_ref()}),
        )
        .await;
    let worktree = fixture
        .value(&ctx, "worktree.get", json!({"worktree": "feature"}))
        .await;
    assert_eq!(worktree["$type"], "Worktree");
    assert_eq!(worktree["id"], TREE);
    assert_eq!(worktree["branch"], "feature");
    assert_eq!(
        worktree["head"],
        run_git(&fixture.tree, &["rev-parse", "HEAD"]).trim()
    );
    assert_eq!(worktree["cards"][0]["key"], card.key.as_str());
    let main = fixture
        .error(&ctx, "worktree.get", json!({"worktree": "main"}))
        .await;
    assert!(main.contains("main checkout"), "{main}");
}

#[tokio::test]
async fn a_rebase_moves_the_branch_once_and_records_the_run_as_its_actor() {
    let fixture = Fixture::new(&[]).await;
    std::fs::write(fixture.root.join("main.txt"), "main").unwrap();
    run_git(&fixture.root, &["add", "main.txt"]);
    run_git(&fixture.root, &["commit", "-qm", "Main moves"]);
    let main = run_git(&fixture.root, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let branch = run_git(&fixture.root, &["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    let ctx = fixture.ctx();
    let args = json!({"worktree": TREE, "onto": branch});
    let rebased = fixture.value(&ctx, "worktree.rebase", args.clone()).await;
    assert_eq!(
        (rebased["ok"].as_bool(), rebased["moved"].as_bool()),
        (Some(true), Some(true))
    );
    assert_eq!(run_git(&fixture.tree, &["rev-parse", "HEAD^"]).trim(), main);
    let again = fixture.value(&ctx, "worktree.rebase", args).await;
    assert_eq!(
        (again["ok"].as_bool(), again["moved"].as_bool()),
        (Some(true), Some(false))
    );

    let events = fixture
        .app
        .services
        .flow_events
        .workspace
        .read_after(0, 100)
        .unwrap();
    let rebases: Vec<_> = events
        .iter()
        .filter(|event| matches!(event.kind, EventKind::WorktreeRebased { .. }))
        .collect();
    assert_eq!(rebases.len(), 1);
    assert_eq!(rebases[0].actor, ctx.actor);
    assert_eq!(
        rebases[0].cause.as_ref().map(|c| c.run.as_str()),
        Some("r1")
    );
}

#[tokio::test]
async fn a_conflicting_or_dirty_rebase_is_a_value() {
    let fixture = Fixture::new(&[]).await;
    std::fs::write(fixture.tree.join("loose.txt"), "uncommitted").unwrap();
    let ctx = fixture.ctx();
    let dirty = fixture
        .value(&ctx, "worktree.rebase", json!({"worktree": "feature"}))
        .await;
    assert_eq!(dirty["ok"], false);
    assert!(!dirty["error"].as_str().unwrap().is_empty());
    let unknown = fixture
        .error(&ctx, "worktree.rebase", json!({"worktree": "nowhere"}))
        .await;
    assert!(unknown.contains("nowhere"), "{unknown}");
}

#[tokio::test]
async fn worktree_changes_need_the_worktrees_permission_and_a_land_also_land() {
    let fixture = Fixture::new(&["true"]).await;
    let mut ctx = fixture.ctx();
    ctx.permissions.land = crate::config::ProjectScope::Deny;
    let land = fixture
        .error(&ctx, "worktree.land", json!({"worktree": TREE}))
        .await;
    assert!(land.contains("`land`"), "{land}");
    ctx.permissions.worktrees = crate::config::ProjectScope::Deny;
    for (name, args) in [
        ("worktree.rebase", json!({"worktree": TREE})),
        ("worktree.remove", json!({"worktree": TREE})),
        ("worktree.create", json!({"name": "second"})),
        ("checks.run", json!({"worktree": TREE})),
    ] {
        let refused = fixture.error(&ctx, name, args).await;
        assert!(refused.contains("`worktrees`"), "{name}: {refused}");
    }
    // Nothing moved or went away.
    assert!(fixture.tree.exists());
}

#[tokio::test]
async fn a_created_worktree_links_its_cards_and_a_refused_removal_is_a_value() {
    let fixture = Fixture::new(&[]).await;
    let card = fixture.card("Second", "ready").await;
    let ctx = fixture.ctx();
    let created = fixture
        .value(
            &ctx,
            "worktree.create",
            json!({"name": "second", "cards": [card.key]}),
        )
        .await;
    assert_eq!(created["name"], "second");
    assert_eq!(created["cards"][0]["key"], card.key.as_str());
    let events = fixture
        .app
        .services
        .flow_events
        .workspace
        .read_after(0, 100)
        .unwrap();
    assert!(events.iter().any(|event| {
        matches!(event.kind, EventKind::WorktreeCreated { .. })
            && matches!(&event.actor, Actor::Run { run, .. } if run == "r1")
    }));

    let removed = fixture
        .value(&ctx, "worktree.remove", json!({"worktree": created["id"]}))
        .await;
    assert_eq!(
        removed,
        json!({"$type": "OpResult", "ok": true, "error": ""})
    );
    let again = fixture
        .value(&ctx, "worktree.remove", json!({"worktree": created["id"]}))
        .await;
    assert_eq!(again["ok"], false);
}

/// Re-checks a check wait until it settles.
async fn verdict(fixture: &Fixture, spec: &WaitSpec) -> Json {
    let ctx = fixture.ctx();
    for _ in 0..1_200 {
        if let Checked::Ready(outcome) = fixture.check(&ctx, "checks.run", Json::Null, spec).await {
            return ready(Checked::Ready(outcome));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("checks did not settle");
}

#[tokio::test]
async fn checks_run_waits_for_the_verdict_of_every_run() {
    let fixture = Fixture::new(&["true", "echo broken; exit 3"]).await;
    let ctx = fixture.ctx();
    let Executed::Wait { spec, effect, .. } = fixture
        .execute(
            &ctx,
            "checks.run",
            json!({"worktree": TREE, "timeout": "30m"}),
        )
        .await
    else {
        panic!("expected a wait");
    };
    let WaitSpec::Check { runs } = &spec else {
        panic!("expected a check wait, got {spec:?}");
    };
    assert_eq!(runs.len(), 2);
    assert_eq!(effect, json!(runs));
    let result = verdict(&fixture, &spec).await;
    assert_eq!(result["passed"], false);
    let summary = result["summary"].as_str().unwrap();
    assert!(summary.contains("check1 exit 3"), "{summary}");
    assert!(summary.contains("broken"), "{summary}");

    // A run record that is gone counts as failed rather than waiting forever.
    let gone = WaitSpec::Check {
        runs: vec!["gone".into()],
    };
    assert_eq!(verdict(&fixture, &gone).await["passed"], false);
}

#[tokio::test]
async fn checks_that_all_pass_pass_and_a_project_without_checks_is_an_error() {
    let fixture = Fixture::new(&["true"]).await;
    let ctx = fixture.ctx();
    let Executed::Wait { spec, .. } = fixture
        .execute(&ctx, "checks.run", json!({"worktree": "feature"}))
        .await
    else {
        panic!("expected a wait");
    };
    assert_eq!(verdict(&fixture, &spec).await["passed"], true);

    let bare = Fixture::new(&[]).await;
    let error = bare
        .error(&bare.ctx(), "checks.run", json!({"worktree": TREE}))
        .await;
    assert!(error.contains("no checks"), "{error}");
}

#[tokio::test]
async fn a_land_as_the_run_lands_or_reports_why_not() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let head = run_git(&fixture.tree, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    // A blocker is a refusal, reported as a value; nothing moved.
    std::fs::write(fixture.tree.join("feature.txt"), "edited, not committed").unwrap();
    let refused = fixture
        .value(&ctx, "worktree.land", json!({"worktree": TREE}))
        .await;
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(!refused["error"].as_str().unwrap().is_empty());
    assert_ne!(run_git(&fixture.root, &["rev-parse", "HEAD"]).trim(), head);
    run_git(&fixture.tree, &["checkout", "--", "feature.txt"]);
    // No linked card is needed to protect a reviewed tip.
    let previous = run_git(&fixture.root, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let changed = fixture
        .value(
            &ctx,
            "worktree.land",
            json!({"worktree": TREE, "expected_head": previous}),
        )
        .await;
    assert_eq!(changed["ok"], false);
    assert!(
        changed["error"]
            .as_str()
            .unwrap()
            .contains("Review the new head"),
        "{changed}"
    );
    assert_eq!(
        run_git(&fixture.root, &["rev-parse", "HEAD"]).trim(),
        previous
    );
    let landed = fixture
        .value(
            &ctx,
            "worktree.land",
            json!({"worktree": TREE, "expected_head": head}),
        )
        .await;
    assert_eq!(landed["ok"], true, "{landed}");
    assert_eq!(landed["head"], head.as_str());
    assert_eq!(run_git(&fixture.root, &["rev-parse", "HEAD"]).trim(), head);
    let unknown = fixture
        .value(&ctx, "worktree.land", json!({"worktree": "nowhere"}))
        .await;
    assert_eq!(unknown["ok"], false);
}

/// A flow's own land, in the daemon's engine, waits for its turn while the run is cancelled.
#[tokio::test]
async fn a_land_whose_run_is_cancelled_while_it_waits_changes_nothing() {
    use crate::application::flows::{Flows, SaveRequest};
    use crate::flows::access::{Caller, SettingsChange};
    use crate::flows::engine::actions::RunAction;
    use crate::flows::engine::runs;
    use crate::flows::engine::starts::{StartRequest, Starter};
    use crate::flows::store::{FlowMode, RunStatus, RunTrigger};
    let fixture = Fixture::new(&[]).await;
    let app = &fixture.app;
    let flows = Flows::new(app);
    let text = "def main(wt: Worktree):\n    return wt.land().ok\n\nflow(name=\"Lander\", on=start(), main=main, inputs={\"wt\": param.worktree()}, key=\"wt\")\n";
    let saved = flows
        .save(
            &Caller::Host,
            SaveRequest {
                project: "repo".into(),
                name: "lander".into(),
                text: text.into(),
                test_text: None,
                base_hash: None,
                base_tests_hash: None,
            },
        )
        .await
        .unwrap();
    assert!(saved.report.summary.valid, "{:?}", saved.report.diagnostics);
    let on = SettingsChange {
        mode: Some(FlowMode::On),
        ..SettingsChange::default()
    };
    flows
        .set_settings(&Caller::Host, "repo", "lander", on)
        .await
        .unwrap();
    let looping = crate::flows::engine::daemon::spawn(app);
    let engine = std::sync::Arc::clone(app.services.flow_engine.get().unwrap());

    let before = run_git(&fixture.root, &["rev-parse", "HEAD"]);
    let turn = app.workspace.worktrees.landing.lock().await;
    let run = engine
        .start(StartRequest {
            project: super::super::tests::PROJECT.into(),
            flow: "lander".into(),
            inputs: json!({"wt": TREE}),
            trigger: RunTrigger::Start { by: Actor::Host },
            dry_run: false,
            parent: None,
            event: None,
            schedule: None,
            caller_agent: None,
            starter: Starter::Host,
        })
        .await
        .unwrap()
        .id;
    let calls = async || {
        let id = run.clone();
        engine
            .db(move |db| runs::load_journal(db, &id))
            .await
            .unwrap()
    };
    // Its step's guard has passed: only the land's own admission can still stop it.
    tokio::time::timeout(Duration::from_secs(60), async {
        while calls().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the land was called");
    assert_eq!(calls().await[0].call.name, "worktree.land");
    engine
        .act(&run, RunAction::Cancel, &Actor::Host)
        .await
        .unwrap();
    drop(turn);
    tokio::time::timeout(Duration::from_secs(60), async {
        while engine.busy() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the cancelled land ended");
    assert_eq!(run_git(&fixture.root, &["rev-parse", "HEAD"]), before);
    assert!(fixture.tree.join("feature.txt").exists());
    let row = engine.run_view(&run).await.unwrap().unwrap().row;
    assert_eq!(row.status, RunStatus::Cancelled);
    engine.shutdown().await;
    looping.abort();
}

/// The check run records as a daemon stopped mid-run leaves them.
async fn interrupt(fixture: &Fixture, id: &str, check: &str) -> WaitSpec {
    crate::application::checks::Checks::new(&fixture.app)
        .record(crate::checks::CheckRun {
            id: id.into(),
            project_id: super::super::tests::PROJECT.into(),
            worktree_id: TREE.into(),
            check: check.into(),
            status: crate::checks::RunStatus::Interrupted,
            detail: "the daemon stopped during the run".into(),
            ..Default::default()
        })
        .await;
    WaitSpec::Check {
        runs: vec![id.into()],
    }
}

#[tokio::test]
async fn checks_a_restart_interrupted_run_again_instead_of_failing() {
    let fixture = Fixture::new(&["true"]).await;
    let spec = interrupt(&fixture, "cut", "check0").await;
    let ctx = fixture.ctx();
    assert_eq!(
        fixture.check(&ctx, "checks.run", Json::Null, &spec).await,
        Checked::Pending
    );
    let result = verdict(&fixture, &spec).await;
    assert_eq!(result["passed"], true, "{result}");
    assert_eq!(result["runs"], json!(["cut"]));
}

#[tokio::test]
async fn an_interrupted_check_that_cannot_run_again_is_an_error_not_a_failure() {
    let fixture = Fixture::new(&["true"]).await;
    let spec = interrupt(&fixture, "cut", "removed").await;
    let ctx = fixture.ctx();
    let checked = fixture.check(&ctx, "checks.run", Json::Null, &spec).await;
    let Checked::Ready(Outcome::Error(error)) = checked else {
        panic!("expected an error, got {checked:?}");
    };
    assert!(error.contains("interrupted by a daemon restart"), "{error}");
}

#[tokio::test]
async fn an_interrupted_check_stays_interrupted_after_permission_revocation() {
    let fixture = Fixture::new(&["true"]).await;
    let spec = interrupt(&fixture, "cut", "check0").await;
    let mut ctx = fixture.ctx();
    ctx.permissions.worktrees = crate::config::ProjectScope::Deny;
    let checked = fixture.check(&ctx, "checks.run", Json::Null, &spec).await;
    assert!(
        matches!(checked, Checked::Ready(Outcome::Error(ref error)) if error.contains("worktrees")),
        "{checked:?}"
    );
    assert_interrupted(&fixture).await;
}

async fn assert_interrupted(fixture: &Fixture) {
    let run = crate::application::checks::Checks::new(&fixture.app)
        .get("cut")
        .await
        .unwrap();
    assert_eq!(run.status, crate::checks::RunStatus::Interrupted);
}

#[tokio::test]
async fn an_interrupted_check_stays_interrupted_at_the_wait_deadline() {
    let fixture = Fixture::new(&["true"]).await;
    let spec = interrupt(&fixture, "cut", "check0").await;
    let mut ctx = fixture.ctx();
    ctx.wait_deadline_ms = Some(ctx.now_ms);
    assert_eq!(
        fixture.check(&ctx, "checks.run", Json::Null, &spec).await,
        Checked::Pending
    );
    assert_interrupted(&fixture).await;

    // A step started before the deadline can reach the queue after it.
    ctx.now_ms -= 1;
    assert_eq!(
        fixture.check(&ctx, "checks.run", Json::Null, &spec).await,
        Checked::Pending
    );
    assert_interrupted(&fixture).await;
}

/// Starts the project's checks as the run and returns their wait.
async fn started(fixture: &Fixture) -> (WaitSpec, Vec<String>) {
    let executed = fixture
        .execute(&fixture.ctx(), "checks.run", json!({"worktree": TREE}))
        .await;
    let Executed::Wait { spec, .. } = executed else {
        panic!("expected a wait");
    };
    let WaitSpec::Check { runs } = &spec else {
        panic!("expected a check wait, got {spec:?}");
    };
    let runs = runs.clone();
    (spec, runs)
}

async fn assert_canceled(fixture: &Fixture, runs: &[String]) {
    let checks = crate::application::checks::Checks::new(&fixture.app);
    for id in runs {
        let mut run = checks.get(id).await.unwrap();
        for _ in 0..1_200 {
            if run.status.is_terminal() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            run = checks.get(id).await.unwrap();
        }
        assert_eq!(run.status, crate::checks::RunStatus::Canceled, "{run:?}");
    }
}

#[tokio::test]
async fn cancelling_a_run_cancels_only_the_checks_it_started() {
    let fixture = Fixture::new(&["sleep 30"]).await;
    let (_, runs) = started(&fixture).await;
    let checks = crate::application::checks::Checks::new(&fixture.app);
    let theirs = checks
        .start(crate::application::checks::StartRequest {
            project: "repo".into(),
            worktree: TREE.into(),
            check: String::new(),
            trigger: crate::checks::Trigger::Manual,
            only_worktree: None,
            actor: crate::flows::events::Actor::Host,
        })
        .await
        .unwrap()
        .runs;
    fixture.executor.cancel(&fixture.ctx()).await.unwrap();
    assert_canceled(&fixture, &runs).await;
    // A repeated cleanup finds nothing left to cancel.
    fixture.executor.cancel(&fixture.ctx()).await.unwrap();
    let kept = checks.get(&theirs[0].id).await.unwrap();
    assert!(!kept.status.is_terminal(), "{kept:?}");
    assert!(checks.cancel(&theirs[0].id).await);
}

#[tokio::test]
async fn a_check_wait_that_times_out_cancels_its_checks() {
    let fixture = Fixture::new(&["sleep 30"]).await;
    let (spec, runs) = started(&fixture).await;
    fixture.executor.timed_out(&spec).await;
    assert_canceled(&fixture, &runs).await;
}
