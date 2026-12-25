use serde_json::json;

use super::super::harness::{Harness, PROJECT, WAITER};
use super::super::runs;
use super::*;
use crate::flows::engine::host::EngineHost;
use crate::flows::store::{RunStatus, WaitSpec};

fn waiting(h: &Harness) {
    h.exec().wait(
        "task.wait",
        WaitSpec::Task {
            task: "t1".to_owned(),
            gated: false,
        },
        None,
    );
}

fn event_request(flow: &str, event: WorkspaceEvent) -> StartRequest {
    StartRequest {
        project: PROJECT.to_owned(),
        flow: flow.to_owned(),
        inputs: Json::Null,
        trigger: RunTrigger::Event {
            outbox: event.outbox,
            seq: event.seq,
            kind: event.kind.name().to_owned(),
        },
        dry_run: false,
        parent: None,
        event: Some(event),
        schedule: None,
        caller_agent: None,
        starter: crate::flows::engine::starts::Starter::Trigger,
    }
}

const ON_TASK: &str = r#"
def main(event):
    return event.kind

flow(name="OnTask", on=task.finished(), main=main)
"#;

#[tokio::test]
async fn a_second_start_with_a_live_key_is_refused_naming_the_live_run() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let first = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    assert_eq!(first.key.as_deref(), Some("w1"));
    assert_eq!(
        first.subject,
        Some(json!({"$ref": "worktree", "id": "w1", "label": "w1"}))
    );

    let refused = h.start("waiter", json!({"wt": "w1"})).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("live run {} holds key w1", first.id)
    );
    assert!(matches!(refused, StartError::KeyHeld { .. }));

    waiting(&h);
    let other = h.start("waiter", json!({"wt": "w2"})).await;
    assert!(other.is_ok(), "another key starts");

    // Once the holder ends, the key is free again.
    h.engine
        .act(
            &first.id,
            super::super::actions::RunAction::Cancel,
            &Actor::Host,
        )
        .await
        .unwrap();
    waiting(&h);
    h.start("waiter", json!({"wt": "w1"})).await.unwrap();
}

#[tokio::test]
async fn live_runs_per_flow_are_capped() {
    let h = Harness::new();
    h.host.save(
        "capped",
        &WAITER.replace("key=\"wt\",", "limits=limits(live_runs=1),"),
        FlowMode::On,
    );
    waiting(&h);
    h.start("capped", json!({"wt": "w1"})).await.unwrap();
    let refused = h.start("capped", json!({"wt": "w2"})).await.unwrap_err();
    assert!(matches!(refused, StartError::Limit(_)));
    assert!(refused.to_string().contains("live_runs=1"), "{refused}");
}

#[tokio::test]
async fn starts_per_minute_are_rate_limited() {
    let h = Harness::new();
    h.host.save(
        "quick",
        r#"
def main():
    return 1

flow(name="Quick", on=start(), limits=limits(runs_per_minute=2), main=main)
"#,
        FlowMode::On,
    );
    h.start("quick", json!({})).await.unwrap();
    h.start("quick", json!({})).await.unwrap();
    let refused = h.start("quick", json!({})).await.unwrap_err();
    assert!(
        refused.to_string().contains("runs_per_minute=2"),
        "{refused}"
    );
    h.host.advance(60_001);
    assert!(h.start("quick", json!({})).await.is_ok(), "a minute later");
}

#[tokio::test]
async fn a_chain_of_runs_stops_at_its_depth() {
    let h = Harness::new();
    h.host.save("on_task", ON_TASK, FlowMode::On);
    // A run four deep caused the event: the started run is fifth, the limit.
    let mut causing = Vec::new();
    for depth in [MAX_CHAIN_DEPTH - 1, MAX_CHAIN_DEPTH] {
        let id = format!("cause{depth}");
        let run = runs::NewRun {
            id: id.clone(),
            project: PROJECT.to_owned(),
            flow: "other".to_owned(),
            entry: String::new(),
            loads: Default::default(),
            inputs: json!({}),
            trigger: RunTrigger::Start { by: Actor::Host },
            key: None,
            subject: None,
            mode: FlowMode::On,
            parent: None,
            depth,
            now_ms: h.host.now_ms(),
        };
        h.engine
            .db(move |db| {
                let entry = runs::put_source(db, PROJECT, "other.star", "x", 1)?;
                runs::create_run(db, &NewRun { entry, ..run })?;
                Ok(())
            })
            .await
            .unwrap();
        causing.push(id);
    }
    let event = |run: &str| {
        h.host.workspace.push(
            EventKind::TaskFinished {
                task: "t".to_owned(),
                status: "done".to_owned(),
            },
            Some(Cause {
                run: run.to_owned(),
                flow: "other".to_owned(),
            }),
        )
    };
    let fifth = h
        .engine
        .start(event_request("on_task", event(&causing[0])))
        .await
        .unwrap();
    assert_eq!(fifth.depth, MAX_CHAIN_DEPTH);
    let refused = h
        .engine
        .start(event_request("on_task", event(&causing[1])))
        .await
        .unwrap_err();
    assert!(matches!(refused, StartError::Limit(_)));
    assert!(refused.to_string().contains("stops at 5"), "{refused}");
}

#[tokio::test]
async fn a_flow_does_not_react_to_its_own_runs_unless_it_opts_in() {
    let h = Harness::new();
    h.host.save("on_task", ON_TASK, FlowMode::On);
    let own = h
        .engine
        .start(event_request(
            "on_task",
            h.host.workspace.push(
                EventKind::TaskFinished {
                    task: "t".to_owned(),
                    status: "done".to_owned(),
                },
                None,
            ),
        ))
        .await
        .unwrap();
    h.settle().await;
    let caused = |h: &Harness| {
        h.host.workspace.push(
            EventKind::TaskFinished {
                task: "t2".to_owned(),
                status: "done".to_owned(),
            },
            Some(Cause {
                run: own.id.clone(),
                flow: "on_task".to_owned(),
            }),
        )
    };
    let refused = h
        .engine
        .start(event_request("on_task", caused(&h)))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("own runs"), "{refused}");

    h.host.save(
        "on_task",
        &ON_TASK.replace("main=main)", "main=main, self_trigger=True)"),
        FlowMode::On,
    );
    let started = h.engine.start(event_request("on_task", caused(&h))).await;
    assert!(started.is_ok(), "{:?}", started.err());
}

#[tokio::test]
async fn an_off_or_invalid_flow_does_not_start_and_explicit_starts_need_start() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::Off);
    let refused = h.start("waiter", json!({"wt": "w1"})).await.unwrap_err();
    assert_eq!(refused.to_string(), "flow waiter is off");

    h.host.save("waiter", WAITER, FlowMode::On);
    h.host.flows.lock().unwrap()[0].valid = false;
    let refused = h.start("waiter", json!({"wt": "w1"})).await.unwrap_err();
    assert!(refused.to_string().contains("has errors"), "{refused}");

    h.host.save("on_task", ON_TASK, FlowMode::On);
    let refused = h.start("on_task", json!({})).await.unwrap_err();
    assert_eq!(refused.to_string(), "flow on_task has no start() trigger");

    let missing = h.start("nope", json!({})).await.unwrap_err();
    assert!(matches!(missing, StartError::NotFound(_)));
}

#[tokio::test]
async fn inputs_are_checked_resolved_and_stored_typed() {
    let h = Harness::new();
    h.host.save(
        "typed",
        r#"
def main(wt: Worktree, agent: Agent, n: int, fast: bool, how: str):
    return [wt.name, agent.name, n, fast, how]

flow(
    name="Typed",
    on=start(),
    inputs={
        "wt": param.worktree(),
        "agent": param.agent(default="attached"),
        "n": param.int(default=3),
        "fast": param.boolean(default=False),
        "how": param.choice(["quick", "slow"]),
    },
    main=main,
)
"#,
        FlowMode::On,
    );
    let bad = h
        .start("typed", json!({"wt": "w1", "how": "fast"}))
        .await
        .unwrap_err();
    assert!(
        bad.to_string()
            .contains("input how must be one of quick, slow"),
        "{bad}"
    );
    let unknown = h
        .start("typed", json!({"wt": "w1", "how": "quick", "x": 1}))
        .await
        .unwrap_err();
    assert_eq!(unknown.to_string(), "flow Typed has no input x");
    let missing = h.start("typed", json!({"how": "quick"})).await.unwrap_err();
    assert_eq!(missing.to_string(), "input wt is required");
    let not_int = h
        .start("typed", json!({"wt": "w1", "how": "quick", "n": "many"}))
        .await
        .unwrap_err();
    assert!(
        not_int.to_string().contains("must be an integer"),
        "{not_int}"
    );

    let run = h
        .start(
            "typed",
            json!({"wt": "w1", "how": "quick", "n": "7", "fast": "true"}),
        )
        .await
        .unwrap();
    let row = h.run(&run.id).await;
    assert_eq!(row.status, RunStatus::Done, "{:?}", row.error);
    assert_eq!(row.result, Some(json!(["w1", "slop-1", 7, true, "quick"])));
    // The agent defaulted to the one attached to the worktree, read through the executor.
    assert!(h.exec().calls().contains(&"agent.attached".to_owned()));
    let (inputs, meta) = super::super::meta::split(&row.inputs);
    assert_eq!(inputs["wt"]["$type"], "Worktree");
    assert!(meta.wall_ms.is_some());
}

#[tokio::test]
async fn a_calling_agent_is_the_attached_default() {
    let h = Harness::new();
    h.host.save(
        "fixer",
        r#"
def main(wt: Worktree, agent: Agent):
    return agent.name

flow(name="Fixer", on=start(), inputs={"wt": param.worktree(), "agent": param.agent(default="attached")}, main=main)
"#,
        FlowMode::On,
    );
    let run = h
        .engine
        .start(StartRequest {
            project: PROJECT.to_owned(),
            flow: "fixer".to_owned(),
            inputs: json!({"wt": "w1"}),
            trigger: RunTrigger::Start { by: Actor::Host },
            dry_run: false,
            parent: None,
            event: None,
            schedule: None,
            caller_agent: Some("slop-7".to_owned()),
            starter: crate::flows::engine::starts::Starter::Host,
        })
        .await
        .unwrap();
    h.settle().await;
    assert_eq!(h.run(&run.id).await.result, Some(json!("slop-7")));
}

#[tokio::test]
async fn child_runs_start_in_the_parents_project_one_level_deeper_and_report_their_end() {
    let h = Harness::new();
    h.host.save(
        "child",
        r#"
def main(n: int):
    return n * 2

flow(name="Child", on=start(), inputs={"n": param.int()}, main=main)
"#,
        FlowMode::On,
    );
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let parent = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    let ctx = super::super::step::context(&parent, Default::default(), h.host.now_ms());
    let started = h.engine.start_child(&ctx, "child", &json!({"n": 21})).await;
    let Outcome::Value(run) = started else {
        panic!("child refused: {started:?}");
    };
    assert_eq!(run["$type"], "Run");
    let id = run["id"].as_str().unwrap().to_owned();
    h.settle().await;
    let child = h.run(&id).await;
    assert_eq!(child.parent.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child.depth, 2);
    let ended = h.engine.ended(PROJECT, &id).await.unwrap();
    let Outcome::Value(outcome) = ended else {
        panic!("{ended:?}");
    };
    assert_eq!(outcome["$type"], "RunOutcome");
    assert_eq!(outcome["ok"], true);
    assert_eq!(outcome["value"], 42);
    assert_eq!(h.engine.ended(PROJECT, &parent.id).await, None, "live");
    assert_eq!(
        h.engine.ended(PROJECT, "missing").await,
        Some(Outcome::Error("unknown run missing".to_owned()))
    );
    assert_eq!(
        h.engine.ended("elsewhere", &id).await,
        Some(Outcome::Error(format!("unknown run {id}"))),
        "another project's run is unknown to the asking run"
    );
    let refused = h.engine.start_child(&ctx, "nope", &json!({})).await;
    assert!(matches!(refused, Outcome::Error(_)));
}

#[test]
fn key_text_takes_ids_of_typed_values() {
    assert_eq!(key_text(&json!("main")), "main");
    assert_eq!(
        key_text(&json!({"$type": "Worktree", "id": "w1", "name": "x"})),
        "w1"
    );
    assert_eq!(key_text(&json!(3)), "3");
}

#[tokio::test]
async fn a_typed_input_from_a_caller_is_read_again_and_only_a_parents_is_trusted() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let forged = json!({"$type": "Worktree", "id": "w9", "name": "forged", "path": "/etc"});
    let run = h.start("waiter", json!({"wt": forged})).await.unwrap();
    let read: Vec<Json> = h
        .exec()
        .executed
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, call)| call.name == "worktree.get")
        .map(|(_, _, call)| call.args.clone())
        .collect();
    assert_eq!(read, [json!({"worktree": "w9"})], "read again by its id");
    let (inputs, _) = super::super::meta::split(&run.inputs);
    assert_eq!(
        inputs["wt"]["name"], "w9",
        "the read value, not the forged one"
    );
    assert_eq!(inputs["wt"].get("path"), None);
    assert_eq!(run.key.as_deref(), Some("w9"));

    let nameless = h
        .start("waiter", json!({"wt": {"$type": "Worktree", "name": "x"}}))
        .await
        .unwrap_err();
    assert!(matches!(nameless, StartError::Invalid(_)), "{nameless}");

    // A child start reads references and records again, with the child's scope.
    h.host.save("child", CHILD_WT, FlowMode::On);
    let ctx = super::super::step::context(&run, Default::default(), h.host.now_ms());
    for given in [
        json!({"$ref": "worktree", "id": "w5"}),
        json!({"$type": "Worktree", "id": "w5", "name": "forged", "path": "/etc"}),
    ] {
        h.exec().executed.lock().unwrap().clear();
        let started = h
            .engine
            .start_child(&ctx, "child", &json!({"wt": given}))
            .await;
        let Outcome::Value(child) = started else {
            panic!("child refused: {started:?}");
        };
        h.settle().await;
        let child = h.run(child["id"].as_str().unwrap()).await;
        assert_eq!(
            child.result,
            Some(json!("w5")),
            "the read name, not the given one"
        );
        let read: Vec<Json> = h
            .exec()
            .executed
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, call)| call.name == "worktree.get")
            .map(|(_, _, call)| call.args.clone())
            .collect();
        assert_eq!(read, [json!({"worktree": "w5"})]);
    }
}

const CHILD_WT: &str = r#"
def main(wt: Worktree):
    return wt.name

flow(name="Child", on=start(), inputs={"wt": param.worktree()}, main=main)
"#;

#[tokio::test]
async fn a_run_starts_any_approved_flow_of_its_project() {
    let h = Harness::new();
    h.host.save("waiter", WAITER, FlowMode::On);
    waiting(&h);
    let parent = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    h.host.save("child", CHILD_WT, FlowMode::On);
    h.host.save("unapproved", CHILD_WT, FlowMode::On);
    h.host
        .edit("unapproved", |flow| flow.approval_pending = true);
    let ctx = super::super::step::context(&parent, Default::default(), h.host.now_ms());
    let inputs = json!({"wt": "w1"});
    assert!(matches!(
        h.engine.start_child(&ctx, "child", &inputs).await,
        Outcome::Value(_)
    ));
    let Outcome::Error(refused) = h.engine.start_child(&ctx, "unapproved", &inputs).await else {
        panic!("a run started a flow awaiting approval");
    };
    assert!(refused.contains("awaits the user's approval"), "{refused}");
    h.settle().await;
}

const QUICK: &str = r#"
def main():
    return 1

flow(name="Quick", on=start(), main=main)
"#;

fn agent_starter(project: &str, access: ProjectScope) -> Starter {
    Starter::Agent {
        project: Some(project.to_owned()),
        access,
    }
}

#[tokio::test]
async fn recorded_dry_starts_leave_unapproved_reads_to_the_user() {
    for (mode, dry) in [(FlowMode::On, true), (FlowMode::DryRun, false)] {
        let h = Harness::new();
        h.host.save("quick", QUICK, mode);
        h.host.edit("quick", |flow| flow.approval_pending = true);
        for starter in [agent_starter(PROJECT, ProjectScope::Project), Starter::Run] {
            assert!(matches!(
                h.start_as("quick", json!({}), starter, dry).await,
                Err(StartError::Forbidden(_))
            ));
        }
        let row = h
            .start_as("quick", json!({}), Starter::Host, dry)
            .await
            .unwrap();
        assert_eq!(row.mode, FlowMode::DryRun);
    }
}

#[tokio::test]
async fn real_starts_wait_for_a_pending_approval_whoever_asks() {
    let h = Harness::new();
    h.host.save("quick", QUICK, FlowMode::On);
    h.host.edit("quick", |flow| flow.approval_pending = true);
    for starter in [Starter::Host, Starter::Trigger, Starter::Run] {
        let refused = h
            .start_as("quick", json!({}), starter.clone(), false)
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, StartError::Refused(message) if message.contains("awaits the user's approval")),
            "{starter:?}: {refused:?}"
        );
    }
    // A dry start acts on nothing and needs none.
    let dry = h
        .start_as("quick", json!({}), Starter::Host, true)
        .await
        .unwrap();
    assert_eq!(dry.mode, FlowMode::DryRun);
    h.host.edit("quick", |flow| flow.approval_pending = false);
    h.start_as("quick", json!({}), Starter::Host, false)
        .await
        .unwrap();
}

#[tokio::test]
async fn agents_start_flows_of_their_project_with_the_flows_permission() {
    let h = Harness::new();
    h.host.save("quick", QUICK, FlowMode::On);
    for (starter, expected) in [
        (
            agent_starter(PROJECT, ProjectScope::Deny),
            "Running flows needs the flows permission.",
        ),
        (
            agent_starter("p2", ProjectScope::Project),
            "This agent acts only on flows of its own project.",
        ),
    ] {
        let Err(StartError::Forbidden(refused)) =
            h.start_as("quick", json!({}), starter.clone(), false).await
        else {
            panic!("{starter:?} started it");
        };
        assert_eq!(refused, expected);
        let dry = h
            .engine
            .dry_run(super::super::dry::DryRunRequest {
                project: PROJECT.to_owned(),
                flow: "quick".to_owned(),
                event: None,
                inputs: json!({}),
                caller_agent: None,
                starter,
            })
            .await;
        assert!(matches!(dry, Err(StartError::Forbidden(_))), "{dry:?}");
    }
    h.start_as(
        "quick",
        json!({}),
        agent_starter(PROJECT, ProjectScope::Project),
        false,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_flow_deleted_before_the_commit_starts_nothing() {
    let h = Harness::new();
    h.host.save("quick", QUICK, FlowMode::On);
    h.host
        .deleted_before_commit
        .store(true, std::sync::atomic::Ordering::Release);
    let refused = h.start("quick", json!({})).await.unwrap_err();
    assert!(matches!(refused, StartError::NotFound(_)), "{refused:?}");
    let live = h.engine.db(|db| runs::list_live_runs(db)).await.unwrap();
    assert!(live.runs.is_empty());
}

#[tokio::test]
async fn runs_act_within_the_limits_they_pinned() {
    let h = Harness::new();
    h.host.save(
        "waiter",
        &WAITER.replace("key=\"wt\",", "key=\"wt\", limits=limits(board=\"read\"),"),
        FlowMode::On,
    );
    waiting(&h);
    let run = h.start("waiter", json!({"wt": "w1"})).await.unwrap();
    // Replaced with other limits while the run waits.
    h.host.save(
        "waiter",
        &WAITER.replace("key=\"wt\",", "key=\"wt\", limits=limits(board=\"write\"),"),
        FlowMode::On,
    );
    h.host.granted.lock().unwrap().clear();
    h.recheck().await;
    let granted = h.host.granted.lock().unwrap().clone();
    assert!(!granted.is_empty(), "the step read its grant");
    for limits in granted {
        assert_eq!(
            limits.board.as_deref(),
            Some("read"),
            "the limits it pinned"
        );
    }
    assert!(h.run(&run.id).await.status.is_live());
}

#[tokio::test]
async fn a_run_without_pinned_limits_fails_rather_than_act_unnarrowed() {
    let h = Harness::new();
    h.host.save("quick", QUICK, FlowMode::On);
    let now = h.host.now_ms();
    let id = h
        .engine
        .db(move |db| {
            let entry = runs::put_source(db, PROJECT, "quick.star", QUICK, now)?;
            let run = runs::NewRun {
                id: "r-old".to_owned(),
                project: PROJECT.to_owned(),
                flow: "quick".to_owned(),
                entry,
                loads: Default::default(),
                inputs: json!({}),
                trigger: RunTrigger::Start { by: Actor::Host },
                key: None,
                subject: None,
                mode: FlowMode::On,
                parent: None,
                depth: 1,
                now_ms: now,
            };
            runs::create_run(db, &run)?;
            Ok(run.id)
        })
        .await
        .unwrap();
    h.recheck().await;
    let row = h.run(&id).await;
    assert_eq!(row.status, RunStatus::Failed);
    assert_eq!(
        row.error.as_deref(),
        Some("the run has no pinned limits to act within; start it again")
    );
}

#[tokio::test]
async fn a_cancelled_start_holds_the_store_until_its_admission_ends() {
    let h = Harness::new();
    h.host.save("quick", QUICK, FlowMode::On);
    let (reached_tx, reached) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    *h.engine.admit_pause.lock().unwrap() = Some((reached_tx, release_rx));
    let starting = tokio::spawn({
        let engine = Arc::clone(&h.engine);
        async move {
            engine
                .start(StartRequest {
                    project: PROJECT.to_owned(),
                    flow: "quick".to_owned(),
                    inputs: Json::Null,
                    trigger: RunTrigger::Start { by: Actor::Host },
                    dry_run: false,
                    parent: None,
                    event: None,
                    schedule: None,
                    caller_agent: None,
                    starter: Starter::Host,
                })
                .await
        }
    });
    tokio::task::spawn_blocking(move || reached.recv())
        .await
        .expect("joined")
        .expect("the admission paused");
    starting.abort();
    assert!(starting.await.expect_err("cancelled").is_cancelled());

    // The admission still runs: a delete cannot see no run and remove the flow meanwhile.
    assert!(
        h.host.store.try_lock().is_err(),
        "the store is held by the admission, not by the dropped start"
    );
    release.send(()).expect("released");
    let _released = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        Arc::clone(&h.host.store).lock_owned(),
    )
    .await
    .expect("released after the admission");
    let live = h.engine.db(|db| runs::list_live_runs(db)).await.unwrap();
    assert_eq!(live.runs.len(), 1, "the admitted run is in");
}
