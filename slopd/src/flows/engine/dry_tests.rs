use serde_json::json;

use super::super::harness::{Harness, PROJECT, WAITER};
use super::*;
use crate::flows::events::EventKind;
use crate::flows::store::WaitSpec;

/// Rows in every table of `flows.sqlite3`, by table.
async fn rows(h: &Harness) -> Vec<(String, i64)> {
    h.engine
        .db(|db| {
            let tables: Vec<String> = db
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tables
                .into_iter()
                .map(|table| {
                    let count =
                        db.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                            row.get(0)
                        })?;
                    Ok((table, count))
                })
                .collect()
        })
        .await
        .unwrap()
}

fn request(flow: &str, event: Option<(Outbox, i64)>) -> DryRunRequest {
    DryRunRequest {
        project: PROJECT.to_owned(),
        flow: flow.to_owned(),
        event,
        inputs: json!({"wt": "w1"}),
        caller_agent: None,
        starter: crate::flows::engine::starts::Starter::Host,
    }
}

#[tokio::test]
async fn a_dry_run_reports_its_calls_and_touches_nothing() {
    let h = Harness::new();
    // Even a flow that is off can be tried.
    h.host.save("waiter", WAITER, FlowMode::Off);
    h.exec().wait(
        "task.wait",
        WaitSpec::Task {
            task: "t1".to_owned(),
            gated: false,
        },
        None,
    );
    let before = rows(&h).await;

    let report = h.engine.dry_run(request("waiter", None)).await.unwrap();
    assert_eq!(report.outcome, "waiting");
    let calls: Vec<&str> = report
        .calls
        .iter()
        .map(|entry| entry.call.name.as_str())
        .collect();
    assert_eq!(calls, ["task.get", "task.wait"]);
    assert_eq!(
        report.calls[1].state,
        JournalState::Started,
        "it stopped at the wait"
    );
    assert_eq!(report.log, ["waiting on t1"]);

    assert_eq!(rows(&h).await, before, "no row anywhere");
    assert!(h.host.recorded.lock().unwrap().is_empty(), "no events");
    assert!(h.host.changed.lock().unwrap().is_empty(), "no runs changed");
    assert!(h.host.asked.lock().unwrap().is_empty());
    let executed = h.exec().executed.lock().unwrap().clone();
    assert!(!executed.is_empty());
    assert!(
        executed
            .iter()
            .all(|(_, mode, _)| *mode == FlowMode::DryRun),
        "every call, input reads included, executes dry"
    );
}

#[tokio::test]
async fn a_dry_run_replays_a_recorded_event_of_its_project() {
    let h = Harness::new();
    h.host.save(
        "on_task",
        r#"
def main(event):
    return event.kind

flow(name="OnTask", on=task.finished(), main=main)
"#,
        FlowMode::On,
    );
    let event = h.host.workspace.push(
        EventKind::TaskFinished {
            task: "t1".to_owned(),
            status: "done".to_owned(),
        },
        None,
    );
    let mut asked = request("on_task", Some((Outbox::Workspace, event.seq)));
    asked.inputs = json!({});
    let report = h.engine.dry_run(asked.clone()).await.unwrap();
    assert_eq!(report.outcome, "done", "{}", report.error);
    assert!(report.calls.is_empty());

    asked.event = Some((Outbox::Workspace, 99));
    let missing = h.engine.dry_run(asked).await.unwrap_err();
    assert_eq!(
        missing.to_string(),
        "no recorded event workspace:99 in this project"
    );
}

#[tokio::test]
async fn a_dry_run_reports_a_failure_with_its_line() {
    let h = Harness::new();
    h.host.save(
        "broken",
        r#"
def main():
    fail("nope")

flow(name="Broken", on=start(), main=main)
"#,
        FlowMode::On,
    );
    let mut asked = request("broken", None);
    asked.inputs = json!({});
    let report = h.engine.dry_run(asked).await.unwrap();
    assert_eq!(report.outcome, "failed");
    assert_eq!(report.error, "line 3: nope");
    let missing = h.engine.dry_run(request("nope", None)).await.unwrap_err();
    assert!(matches!(missing, StartError::NotFound(_)), "{missing}");
}

#[tokio::test]
async fn an_agent_may_not_dry_run_anothers_flow_awaiting_approval() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::Off);
    let as_agent = |id: &str| {
        let mut asked = request("waiter", None);
        asked.starter = Starter::Agent {
            identity: id.to_owned(),
            project: Some(PROJECT.to_owned()),
            access: crate::config::FlowAccess::Project,
        };
        asked
    };
    // The user's flow loads code agent a1 changed: its reads would be the user's.
    h.host.edit("waiter", |flow| flow.approval_pending = true);
    let refused = h.engine.dry_run(as_agent("a1")).await.unwrap_err();
    assert!(
        matches!(&refused, StartError::Forbidden(message) if message.contains("approval")),
        "{refused:?}"
    );
    assert!(h.exec().calls().is_empty(), "nothing was read");
    h.engine.dry_run(request("waiter", None)).await.unwrap();

    // Its owner tries its own flow with its own permissions.
    h.host.edit("waiter", |flow| {
        flow.owner = Actor::Agent {
            id: "a1".to_owned(),
            name: "alice".to_owned(),
        };
    });
    h.engine.dry_run(as_agent("a1")).await.unwrap();
    h.engine.dry_run(as_agent("a2")).await.unwrap_err();
    h.host.edit("waiter", |flow| flow.approval_pending = false);
    h.engine.dry_run(as_agent("a2")).await.unwrap();
}
