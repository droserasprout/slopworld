//! Child runs end to end: a parent's `flows.start` passes a `Worktree` (as a reference)
//! through the real executor and the engine's `DaemonChildren`, and the child reads it again
//! with its own scope.
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::flows::engine::daemon::{DaemonChildren, DaemonEngine};
use crate::flows::engine::harness::FakeHost;
use crate::flows::engine::host::{EngineHost, Grant};
use crate::flows::engine::service::{Engine, Evaluator};
use crate::flows::engine::starts::StartRequest;
use crate::flows::store::{RunStatus, RunTrigger};

const PARENT: &str = r#"
def main(wt: Worktree):
    child = flows.start("child", wt=wt)
    return child.result(timeout="1h")

flow(name="Parent", on=start(), inputs={"wt": param.worktree()}, main=main)
"#;

const CHILD: &str = r#"
def main(wt: Worktree):
    return "%s:%s" % (wt.id, wt.name)

flow(name="Child", on=start(), inputs={"wt": param.worktree()}, main=main)
"#;

async fn settle(engine: &DaemonEngine) {
    for _ in 0..2000 {
        if !engine.busy() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("the engine did not settle");
}

fn engine_for(fixture: &Fixture, child: &str) -> Arc<DaemonEngine> {
    let host = Arc::new(FakeHost::default());
    host.save_in(PROJECT, "parent", PARENT, FlowMode::On);
    host.save_in(PROJECT, "child", child, FlowMode::On);
    *host.grant.lock().unwrap() = Grant {
        permissions: fixture.ctx().permissions,
        host_commands: Vec::new(),
        ..Grant::default()
    };
    let path = fixture.app.services.decisions.path().to_owned();
    Arc::new_cyclic(|engine: &Weak<DaemonEngine>| {
        Engine::new(
            path,
            Arc::clone(&host) as Arc<dyn EngineHost>,
            DaemonExecutor::new(&fixture.app, DaemonChildren::new(engine.clone())),
            Evaluator::InProcess,
        )
    })
}

#[tokio::test]
async fn a_child_resolves_an_agent_by_identity_even_when_its_old_name_is_reused() {
    let fixture = Fixture::new(&[]).await;
    let engine = engine_for(
        &fixture,
        r#"
def main(who: Agent):
    return who.name

flow(name="Child", on=start(), inputs={"who": param.agent()}, main=main)
"#,
    );
    let ctx = fixture.ctx();
    // The name now belongs to a different agent of the same project.
    let started = engine
        .start_child(&ctx, "child", &json!({"who": agent_ref("other", AGENT)}))
        .await;
    let Outcome::Value(run) = started else {
        panic!("{started:?}")
    };
    settle(&engine).await;
    let child = engine
        .run_row(run["id"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child.result, Some(json!("agent")));
    for id in ["gone", STRANGER] {
        let refused = engine
            .start_child(&ctx, "child", &json!({"who": agent_ref("other", id)}))
            .await;
        assert!(matches!(refused, Outcome::Error(_)), "{refused:?}");
    }
}

#[tokio::test]
async fn a_parent_passes_a_worktree_to_its_child_through_the_executor() {
    let fixture = Fixture::new(&[]).await;
    let engine = engine_for(&fixture, CHILD);
    let parent = engine
        .start(StartRequest {
            project: PROJECT.into(),
            flow: "parent".into(),
            inputs: json!({"wt": TREE}),
            trigger: RunTrigger::Start { by: Actor::Host },
            dry_run: false,
            parent: None,
            event: None,
            schedule: None,
            caller_agent: None,
            starter: crate::flows::engine::starts::Starter::Host,
        })
        .await
        .unwrap();
    settle(&engine).await;
    // The child has ended; the parent's run.result sees it at its next check.
    engine.wake_all().await.unwrap();
    settle(&engine).await;

    let parent = engine.run_row(&parent.id).await.unwrap().unwrap();
    assert_eq!(parent.status, RunStatus::Done, "{:?}", parent.error);
    assert_eq!(parent.result, Some(json!(format!("{TREE}:feature"))));
    let journal = engine
        .run_detail(&parent.id)
        .await
        .unwrap()
        .unwrap()
        .journal;
    let start = journal
        .iter()
        .find(|entry| entry.call.name == "flows.start")
        .unwrap();
    assert_eq!(
        start.call.args["inputs"]["wt"],
        json!({"$ref": "worktree", "id": TREE}),
        "passed as a reference, read again by the child"
    );
}
