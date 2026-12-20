//! `flows.start`, `run.wait` and `run.result` through the engine's child runs (a fake).
use serde_json::json;

use crate::flows::api::values::RunOutcome;
use crate::flows::exec::{Checked, Executed};
use crate::flows::executor::tests::{Fixture, ready};
use crate::flows::store::{Outcome, WaitSpec};

fn outcome(id: &str, status: &str, ok: bool) -> Outcome {
    Outcome::Value(
        serde_json::to_value(RunOutcome {
            id: id.into(),
            status: status.into(),
            ok,
            value: json!({"landed": ok}),
            error: (!ok).then(|| "gave up".to_owned()),
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn a_child_run_starts_through_the_engine_and_its_refusal_is_an_error() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let run = fixture
        .value(
            &ctx,
            "flows.start",
            json!({"flow": "review", "inputs": {"n": 1}}),
        )
        .await;
    assert_eq!(
        (run["$type"].as_str(), run["id"].as_str()),
        (Some("Run"), Some("child"))
    );
    assert_eq!(
        *fixture.executor.runs.started.lock().unwrap(),
        vec![("review".to_owned(), json!({"n": 1}))]
    );
    let refused = fixture
        .error(&ctx, "flows.start", json!({"flow": "missing"}))
        .await;
    assert_eq!(refused, "no flow missing");
}

#[tokio::test]
async fn run_wait_parks_until_the_child_ends_and_run_result_raises_unless_done() {
    let fixture = Fixture::new(&[]).await;
    let ctx = fixture.ctx();
    let wait = json!({"run": "child", "timeout": "1h"});
    let Executed::Wait { spec, .. } = fixture.execute(&ctx, "run.wait", wait.clone()).await else {
        panic!("expected a wait");
    };
    assert_eq!(
        spec,
        WaitSpec::Run {
            run: "child".into()
        }
    );
    assert_eq!(
        fixture.check(&ctx, "run.wait", wait.clone(), &spec).await,
        Checked::Pending
    );

    fixture
        .executor
        .runs
        .ended
        .lock()
        .unwrap()
        .insert("child".into(), outcome("child", "done", true));
    let ended = ready(fixture.check(&ctx, "run.wait", wait, &spec).await);
    assert_eq!(ended["status"], "done");
    let value = ready(
        fixture
            .check(&ctx, "run.result", json!({"run": "child"}), &spec)
            .await,
    );
    assert_eq!(value, json!({"landed": true}));
    // Ended already: answered at once.
    assert_eq!(
        fixture
            .value(&ctx, "run.result", json!({"run": "child"}))
            .await,
        json!({"landed": true})
    );

    fixture
        .executor
        .runs
        .ended
        .lock()
        .unwrap()
        .insert("failed".into(), outcome("failed", "failed", false));
    let raised = fixture
        .error(&ctx, "run.result", json!({"run": "failed"}))
        .await;
    assert!(
        raised.contains("child run failed ended failed: gave up"),
        "{raised}"
    );
    assert_eq!(
        fixture
            .value(&ctx, "run.wait", json!({"run": "failed"}))
            .await["ok"],
        false
    );
    let unknown = fixture
        .error(&ctx, "run.wait", json!({"run": "unknown"}))
        .await;
    assert_eq!(unknown, "no run unknown");
}
