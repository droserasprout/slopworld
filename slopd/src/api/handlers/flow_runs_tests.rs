use super::*;
use crate::api::protobuf::{Proto, Readmitted};
use crate::config::{Config, ProjectCfg};
use crate::credentials::Cap;
use crate::flows::access::AgentCaller;
use crate::flows::api::call::Call;
use axum::extract::{Extension, Path, Query, State};
use axum::http::HeaderMap;
use serde_json::json;

const OWN: &str = "0123456789abcdef";

fn agent(access: ProjectScope) -> Caller {
    Caller::Agent(AgentCaller {
        name: "alice".into(),
        identity: "aaaaaaaaaaaaaaaa".into(),
        project: Some(OWN.into()),
        access,
    })
}

fn may_run(caller: &Caller, project: &str) -> Result<(), ApiError> {
    caller.starter().may_run(project).map_err(start_error)
}

#[test]
fn the_host_reads_and_changes_every_run() {
    Caller::Host.may_read("any").unwrap();
    may_run(&Caller::Host, "any").unwrap();
    assert_eq!(Caller::Host.agent_name(), None);
}

#[test]
fn an_agents_flows_permission_decides_what_it_reads_and_changes() {
    let denied = agent(ProjectScope::Deny);
    assert!(!denied.may_read(OWN).is_ok());
    assert_eq!(may_run(&denied, OWN).unwrap_err().0, StatusCode::FORBIDDEN);

    let allowed = agent(ProjectScope::Project);
    allowed.may_read(OWN).unwrap();
    assert!(
        !allowed.may_read("elsewhere").is_ok(),
        "only its own project's runs"
    );
    may_run(&allowed, OWN).unwrap();
    let (_, Proto(message)) = may_run(&allowed, "elsewhere").unwrap_err();
    assert_eq!(
        message.error,
        "This agent acts only on flows of its own project."
    );
    assert_eq!(allowed.agent_name().as_deref(), Some("alice"));

    let everywhere = agent(ProjectScope::All);
    everywhere.may_read("elsewhere").unwrap();
    may_run(&everywhere, "elsewhere").unwrap();
}

#[test]
fn an_agent_lists_runs_of_its_own_project_unless_it_reaches_all() {
    assert_eq!(Caller::Host.run_scope(None), Some(None));
    assert_eq!(
        Caller::Host.run_scope(Some("x".into())),
        Some(Some("x".into()))
    );
    let own = agent(ProjectScope::Project);
    assert_eq!(
        own.run_scope(None),
        Some(Some(OWN.into())),
        "scoped before the limit"
    );
    assert_eq!(own.run_scope(Some(OWN.into())), Some(Some(OWN.into())));
    assert_eq!(own.run_scope(Some("elsewhere".into())), None);
    assert_eq!(agent(ProjectScope::Deny).run_scope(None), None);
    let everywhere = agent(ProjectScope::All);
    assert_eq!(everywhere.run_scope(None), Some(None));
    assert_eq!(
        everywhere.run_scope(Some("elsewhere".into())),
        Some(Some("elsewhere".into()))
    );
}

#[test]
fn start_and_action_errors_answer_their_status() {
    let cases = [
        (StartError::NotFound("x".into()), StatusCode::NOT_FOUND),
        (StartError::Refused("x".into()), StatusCode::CONFLICT),
        (
            StartError::KeyHeld {
                run: "r1".into(),
                key: "w1".into(),
            },
            StatusCode::CONFLICT,
        ),
        (StartError::Limit("x".into()), StatusCode::TOO_MANY_REQUESTS),
        (StartError::Invalid("x".into()), StatusCode::BAD_REQUEST),
        (
            StartError::Unavailable("x".into()),
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ];
    for (error, status) in cases {
        assert_eq!(start_error(error).0, status);
    }
    let (status, Proto(message)) = start_error(StartError::KeyHeld {
        run: "r1".into(),
        key: "w1".into(),
    });
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(message.error, "live run r1 holds key w1");
    assert_eq!(act_error(ActError::NotFound).0, StatusCode::NOT_FOUND);
    assert_eq!(
        act_error(ActError::Conflict("x".into())).0,
        StatusCode::CONFLICT
    );
}

#[test]
fn inputs_json_is_optional_but_must_parse() {
    assert_eq!(inputs("  ").unwrap(), Json::Null);
    assert_eq!(inputs(r#"{"wt": "w1"}"#).unwrap(), json!({"wt": "w1"}));
    assert_eq!(inputs("{").unwrap_err().0, StatusCode::BAD_REQUEST);
}

#[test]
fn a_call_view_carries_its_outcome_and_the_values_it_references() {
    let entry = JournalEntry {
        idx: 2,
        call: Call {
            name: "task.send".into(),
            args: json!({"text": "fix"}),
        },
        state: JournalState::Finished,
        outcome: Some(Outcome::Value(json!({
            "$type": "Task", "id": "t1", "status": "working",
        }))),
        place: Some(crate::flows::engine::evaluate::Place {
            path: "lib.star".to_owned(),
            line: 7,
        }),
        started_ms: 1,
        finished_ms: Some(2),
    };
    let view = call_view(&entry, false);
    assert_eq!(view.state, "finished");
    assert_eq!(view.name, "task.send");
    assert_eq!((view.path.as_str(), view.line), ("lib.star", 7));
    assert!(!view.error);
    assert_eq!(view.links.len(), 1, "{:?}", view.links);
    assert_eq!(view.links[0].kind, "task");
    assert_eq!(view.links[0].id, "t1");
    assert_eq!(call_view(&entry, true).state, "planned");

    let failed = JournalEntry {
        outcome: Some(Outcome::Error("no such task".into())),
        ..entry
    };
    let view = call_view(&failed, false);
    assert!(view.error);
    assert_eq!(view.outcome_json, "no such task");
    assert!(view.links.is_empty());
}

// ── Routes ──

const OTHER: &str = "fedcba9876543210";

fn app() -> App {
    let mut alice = crate::config::SessionCfg {
        name: "alice".into(),
        project: "own".into(),
        state_id: "aaaaaaaaaaaaaaaa".into(),
        ..Default::default()
    };
    alice.permissions.flows = ProjectScope::Project;
    crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("own", "/tmp").with_id(OWN),
            ProjectCfg::at("other", "/tmp").with_id(OTHER),
        ],
        sessions: vec![alice],
        ..Default::default()
    })
}

/// Inserts a running run of `project` started at `at_ms`.
async fn seed_run(m: &App, project: &'static str, id: &'static str, at_ms: u64) {
    seed(m, project, id, at_ms, false).await;
}

/// A run that ends in the call that creates it: the engine loop never sees it live, so it
/// cannot move the run revision under a test.
async fn seed_done_run(m: &App, project: &'static str, id: &'static str, at_ms: u64) {
    seed(m, project, id, at_ms, true).await;
}

async fn seed(m: &App, project: &'static str, id: &'static str, at_ms: u64, done: bool) {
    let engine = m.services.flow_engine.get().unwrap();
    engine
        .db(move |db| {
            use crate::flows::engine::runs;
            let entry = runs::put_source(db, project, "f.star", "x", at_ms)?;
            runs::create_run(
                db,
                &runs::NewRun {
                    id: id.into(),
                    project: project.into(),
                    flow: "f".into(),
                    entry,
                    loads: Default::default(),
                    inputs: json!({}),
                    trigger: crate::flows::store::RunTrigger::Start {
                        by: crate::flows::events::Actor::Host,
                    },
                    key: None,
                    subject: None,
                    mode: crate::flows::store::FlowMode::On,
                    parent: None,
                    depth: 1,
                    now_ms: at_ms,
                },
            )?;
            if done {
                runs::finish_run(
                    db,
                    id,
                    &runs::Finish::Done(json!(null)),
                    runs::Settle::Lane { unexecuted: None },
                    at_ms,
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
}

fn host() -> (Cap, HeaderMap) {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        crate::tasks::HOST.parse().unwrap(),
    );
    (Cap::Root, headers)
}

async fn list(
    m: &App,
    query: super::super::flows::RunsQuery,
) -> crate::api::ApiResult<wire::RunsReply> {
    let (cap, headers) = host();
    super::super::flows::list_runs(State(m.clone()), Extension(cap), headers, Query(query)).await
}

#[tokio::test]
async fn run_routes_answer_503_until_the_engine_runs() {
    let m = app();
    assert_eq!(
        list(&m, Default::default()).await.unwrap_err().0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn run_routes_read_the_running_engine() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    let Proto(first) = list(&m, Default::default()).await.unwrap();
    assert!(first.runs.is_empty());
    assert!(!first.unchanged);
    let query: super::super::flows::RunsQuery =
        serde_json::from_value(json!({"since": first.revision})).unwrap();
    let Proto(again) = list(&m, query).await.unwrap();
    assert!(again.unchanged, "an unchanged revision answers unchanged");

    let (cap, headers) = host();
    let missing = super::super::flows::one_run(
        State(m.clone()),
        Extension(cap.clone()),
        headers.clone(),
        Path("nope".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    let start = super::super::flows::start_flow(
        State(m.clone()),
        Extension(cap),
        headers,
        Path(("own".into(), "deliver".into())),
        Proto(wire::FlowStart::default()),
    )
    .await
    .unwrap_err();
    assert_eq!(start.0, StatusCode::NOT_FOUND, "{}", (start.1).0.error);

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

#[tokio::test]
async fn an_agents_run_list_holds_its_projects_runs_only() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    seed_run(&m, OWN, "older", 1_000).await;
    seed_run(&m, OTHER, "newer", 2_000).await;
    let alice = |query: serde_json::Value| {
        let m = m.clone();
        async move {
            let (cap, headers) = (Cap::Root, {
                let mut headers = HeaderMap::new();
                headers.insert(
                    crate::shared::protocol::SESSION_HEADER,
                    "alice".parse().unwrap(),
                );
                headers
            });
            let Proto(reply) = super::super::flows::list_runs(
                State(m),
                Extension(cap),
                headers,
                Query(serde_json::from_value(query).unwrap()),
            )
            .await
            .unwrap();
            reply.runs.into_iter().map(|run| run.id).collect::<Vec<_>>()
        }
    };
    assert_eq!(alice(json!({})).await, ["older"]);
    assert_eq!(alice(json!({"project": "own"})).await, ["older"]);
    assert!(alice(json!({"project": "other"})).await.is_empty());
    let Proto(all) = list(&m, Default::default()).await.unwrap();
    assert_eq!(all.runs.len(), 2, "the host lists every project");

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

/// alice's run list as raw reply.
async fn alice_runs(m: &App, query: serde_json::Value) -> wire::RunsReply {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        "alice".parse().unwrap(),
    );
    let Proto(reply) = super::super::flows::list_runs(
        State(m.clone()),
        Extension(Cap::Root),
        headers,
        Query(serde_json::from_value(query).unwrap()),
    )
    .await
    .unwrap();
    reply
}

#[tokio::test]
async fn a_run_list_revision_names_the_callers_scope_and_filters() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    seed_done_run(&m, OWN, "mine", 1_000).await;
    seed_done_run(&m, OTHER, "theirs", 2_000).await;

    // Another filter with no run changed between: a fresh list, not `unchanged`.
    let Proto(own) = list(
        &m,
        serde_json::from_value(json!({"project": "own"})).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(own.runs.len(), 1);
    let Proto(other) = list(
        &m,
        serde_json::from_value(json!({"project": "other", "since": own.revision})).unwrap(),
    )
    .await
    .unwrap();
    assert!(!other.unchanged, "another project filter reads afresh");
    assert_eq!(other.runs[0].id, "theirs");
    let Proto(live) = list(
        &m,
        serde_json::from_value(json!({"project": "own", "live": true, "since": own.revision}))
            .unwrap(),
    )
    .await
    .unwrap();
    assert!(!live.unchanged, "another liveness filter reads afresh");

    // The same caller and query answer unchanged until the caller's access changes.
    let first = alice_runs(&m, json!({})).await;
    assert_eq!(first.runs.len(), 1);
    let again = alice_runs(&m, json!({"since": first.revision})).await;
    assert!(again.unchanged);
    {
        let mut cfg = m.config_authority.write().await;
        let alice = cfg
            .sessions
            .iter_mut()
            .find(|session| session.name == "alice")
            .unwrap();
        alice.permissions.flows = ProjectScope::Deny;
    }
    m.sessions.sync_from_config().await;
    let revoked = alice_runs(&m, json!({"since": first.revision})).await;
    assert!(!revoked.unchanged, "a revoked permission reads afresh");
    assert!(revoked.runs.is_empty());

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

#[tokio::test]
async fn run_replies_name_their_project_and_a_rename_moves_the_revision() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    seed_done_run(&m, OWN, "mine", 1_000).await;
    seed_done_run(&m, "0000000000000000", "orphan", 2_000).await;
    let Proto(first) = list(&m, Default::default()).await.unwrap();
    let names: Vec<_> = first
        .runs
        .iter()
        .map(|run| (run.project.as_str(), run.project_name.as_str()))
        .collect();
    assert_eq!(names, [("0000000000000000", ""), (OWN, "own")]);

    let (cap, headers) = host();
    let Proto(detail) = super::super::flows::one_run(
        State(m.clone()),
        Extension(cap),
        headers,
        Path("mine".into()),
    )
    .await
    .unwrap();
    assert_eq!(detail.run.unwrap().project_name, "own");

    m.config_authority.write().await.projects[0].name = "renamed".into();
    let since = serde_json::from_value(json!({"since": first.revision})).unwrap();
    let Proto(renamed) = list(&m, since).await.unwrap();
    assert!(!renamed.unchanged, "the names are part of the reply");
    assert_eq!(renamed.runs[1].project_name, "renamed");

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

const STARTABLE: &str = "def main():\n    return 1\n\nflow(name=\"S\", on=start(), main=main)\n";

/// Starts `flow` of project `own` as `session` (`host` or an agent's name).
async fn start_as(
    m: &App,
    session: &str,
    flow: &str,
    dry_run: bool,
) -> crate::api::ApiResult<wire::RunSummary> {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        session.parse().unwrap(),
    );
    super::super::flows::start_flow(
        State(m.clone()),
        Extension(Cap::Root),
        headers,
        Path(("own".into(), flow.into())),
        Proto(wire::FlowStart {
            dry_run,
            ..Default::default()
        }),
    )
    .await
}

#[tokio::test]
async fn starts_are_judged_on_the_flow_the_engine_starts() {
    use crate::flows::access::{Caller, SettingsChange};
    use crate::flows::store::FlowMode;
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    let flows = crate::application::flows::Flows::new(&m);
    let turn = |approved: Option<String>| SettingsChange {
        mode: Some(FlowMode::On),
        approved: approved.is_some().then_some(true),
        approved_hash: approved,
    };
    let save = |who: Caller, base: Option<String>| {
        let request = crate::application::flows::SaveRequest {
            project: "own".into(),
            name: "s".into(),
            text: STARTABLE.into(),
            test_text: None,
            base_hash: base,
            base_tests_hash: None,
        };
        let flows = flows.clone();
        async move { flows.save(&who, request).await.expect("saved") }
    };
    let saved = save(Caller::Host, None).await;
    flows
        .set_settings(&Caller::Host, "own", "s", turn(None))
        .await
        .expect("on");
    // An agent with the permission starts the user's flow.
    start_as(&m, "alice", "s", false).await.expect("started");

    // Its edit stops the flow; the user dry-runs it, and the agent may not.
    let alice = flows.caller("alice").await.expect("alice");
    let edited = save(alice, Some(saved.report.summary.hash)).await;
    let (status, _) = start_as(&m, "host", "s", false).await.expect_err("off");
    assert_eq!(status, StatusCode::CONFLICT);
    let dry_mode = SettingsChange {
        mode: Some(FlowMode::DryRun),
        ..Default::default()
    };
    flows
        .set_settings(&Caller::Host, "own", "s", dry_mode)
        .await
        .expect("dry run");
    let dry = start_as(&m, "host", "s", true).await.expect("a dry start");
    assert_eq!(dry.0.mode, "dry_run");
    let (status, Proto(message)) = start_as(&m, "alice", "s", true)
        .await
        .expect_err("awaits approval");
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        message.error.contains("awaits the user's approval"),
        "{}",
        message.error
    );

    // Approved: it starts again.
    flows
        .set_settings(&Caller::Host, "own", "s", turn(Some(edited.review_hash)))
        .await
        .expect("approved");
    start_as(&m, "alice", "s", false).await.expect("started");

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

/// The running engine and an On flow `s` with tests, on a host with no free evaluation
/// child and nothing kept, as after a restart.
async fn busy_host() -> (App, tokio::task::JoinHandle<()>) {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    let flows = crate::application::flows::Flows::new(&m);
    flows
        .save(
            &crate::flows::access::Caller::Host,
            crate::application::flows::SaveRequest {
                project: "own".into(),
                name: "s".into(),
                text: STARTABLE.into(),
                test_text: Some(
                    "def test_one():\n    r = run_flow(inputs={}, script=[])\n    assert_eq(r.value, 1)\n"
                        .into(),
                ),
                base_hash: None,
                base_tests_hash: None,
            },
        )
        .await
        .expect("saved");
    flows
        .set_settings(
            &crate::flows::access::Caller::Host,
            "own",
            "s",
            crate::flows::access::SettingsChange {
                mode: Some(crate::flows::store::FlowMode::On),
                ..Default::default()
            },
        )
        .await
        .expect("on");
    m.services
        .flows
        .children_unavailable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    m.services.flows.forget_checks();
    (m, looping)
}

async fn stop(m: &App, looping: tokio::task::JoinHandle<()>) {
    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

/// 503 naming "try again": never a 500, and never a 200 that says nothing.
fn unavailable(what: &str, result: Result<(), crate::api::ApiError>) {
    let (status, Proto(message)) = result.expect_err(what);
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{what}: {}",
        message.error
    );
    assert!(
        message.error.contains("try again"),
        "{what}: {}",
        message.error
    );
}

#[tokio::test]
async fn a_busy_check_answers_503_on_start_and_dry_run() {
    let (m, looping) = busy_host().await;
    unavailable("start", start_as(&m, "host", "s", false).await.map(drop));
    let (cap, headers) = host();
    unavailable(
        "dry run",
        super::super::flows::dry_run_flow(
            State(m.clone()),
            Extension(cap),
            headers,
            Path(("own".into(), "s".into())),
            Proto(wire::FlowDryRun::default()),
        )
        .await
        .map(drop),
    );
    stop(&m, looping).await;
}

#[tokio::test]
async fn a_busy_check_answers_503_on_check_and_test() {
    let (m, looping) = busy_host().await;
    let (cap, headers) = host();
    unavailable(
        "check",
        super::super::flows::check_flow(
            State(m.clone()),
            Extension(cap.clone()),
            headers.clone(),
            Proto(wire::FlowCheckRequest {
                project: "own".into(),
                name: "s".into(),
                text: STARTABLE.into(),
                ..Default::default()
            }),
        )
        .await
        .map(drop),
    );
    unavailable(
        "test",
        super::super::flows::test_flow(
            State(m.clone()),
            Extension(cap),
            headers,
            Path(("own".into(), "s".into())),
        )
        .await
        .map(drop),
    );
    stop(&m, looping).await;
}

#[tokio::test]
async fn the_run_list_revision_tells_every_project_from_nothing_to_list() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    seed_done_run(&m, OWN, "mine", 1_000).await;
    // An unknown project lists nothing; the host's unfiltered list then reads every project.
    let Proto(nothing) = list(
        &m,
        serde_json::from_value(json!({"project": "nope"})).unwrap(),
    )
    .await
    .unwrap();
    assert!(nothing.runs.is_empty());
    let Proto(every) = list(
        &m,
        serde_json::from_value(json!({"since": nothing.revision})).unwrap(),
    )
    .await
    .unwrap();
    assert!(!every.unchanged, "every project is another scope than none");
    assert_eq!(every.runs.len(), 1);

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

async fn remove(m: &App, ids: Vec<String>) -> crate::api::ApiResult<wire::RunsRemoved> {
    super::super::flows::remove_runs(State(m.clone()), Readmitted(wire::RunsRemove { ids })).await
}

#[tokio::test]
async fn ended_runs_are_removed_and_the_rest_named_with_a_reason() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    // Its loop would run the pending cleanup below; the store answers without it.
    stop(&m, looping).await;
    seed_done_run(&m, OWN, "ended", 1_000).await;
    seed_done_run(&m, OTHER, "elsewhere", 1_000).await;
    m.services
        .flow_engine
        .get()
        .unwrap()
        .db(|db| {
            crate::flows::store::add_cleanup(db, "elsewhere", 1_000)?;
            Ok(())
        })
        .await
        .unwrap();
    let asked = ["ended", "elsewhere", "unknown"].map(str::to_owned);
    let Proto(reply) = remove(&m, asked.to_vec()).await.unwrap();
    assert_eq!(reply.removed, ["ended"]);
    assert_eq!(reply.kept.len(), 1);
    assert_eq!(reply.kept[0].id, "elsewhere");
    assert_eq!(reply.kept[0].reason, "is still cleaning up");
    let Proto(repeated) = remove(&m, vec!["ended".into()]).await.unwrap();
    assert_eq!(repeated, wire::RunsRemoved::default());
}

#[tokio::test]
async fn a_removal_names_one_to_500_runs() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    let many = |count: usize| (0..count).map(|n| format!("r{n}")).collect::<Vec<_>>();
    for refused in [many(0), many(501)] {
        assert_eq!(
            remove(&m, refused).await.unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
    }
    remove(&m, many(500)).await.unwrap();
    stop(&m, looping).await;
}

#[tokio::test]
async fn a_request_dropped_during_the_removal_still_moves_the_revision_and_pushes() {
    use futures::FutureExt;
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    stop(&m, looping).await;
    seed_done_run(&m, OWN, "ended", 1_000).await;
    let engine = m.services.flow_engine.get().unwrap().clone();
    let before = engine.revision();
    let mut events = m.services.subscribe();

    // The store is busy, so the request is dropped after it dispatched the removal.
    let (reached_tx, reached) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    let busy = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .db(move |_| {
                    reached_tx.send(())?;
                    Ok(release_rx.recv()?)
                })
                .await
        }
    });
    tokio::task::spawn_blocking(move || reached.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(remove(&m, vec!["ended".into()]).now_or_never().is_none());
    release.send(()).unwrap();
    busy.await.unwrap().unwrap();

    let pushed = tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            if let crate::application::Event::RunsChanged { runs } =
                events.recv().await.unwrap().event()
            {
                return runs.clone();
            }
        }
    })
    .await
    .expect("the removal is pushed");
    assert_eq!(pushed, ["ended"]);
    assert_ne!(engine.revision(), before);
}

#[tokio::test]
async fn a_removal_neither_waits_for_a_session_change_nor_holds_one_up() {
    use tower::ServiceExt;
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    stop(&m, looping).await;
    seed_done_run(&m, OWN, "ended", 1_000).await;
    let router = crate::api::router(m.clone()).layer(Extension(Cap::Root));
    let body = prost::Message::encode_to_vec(&wire::RunsRemove {
        ids: vec!["ended".into()],
    });
    let request = axum::http::Request::post("/api/runs/remove")
        .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
        .body(axum::body::Body::from(body))
        .unwrap();
    // The exclusive session boundary is held for as long as the request runs.
    let response = m
        .sessions
        .session_operation(async {
            let removal = tokio::spawn(router.oneshot(request));
            tokio::time::timeout(std::time::Duration::from_secs(20), removal).await
        })
        .await
        .expect("the removal waited for the session boundary")
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let engine = m.services.flow_engine.get().unwrap();
    assert!(engine.run_view("ended").await.unwrap().is_none());
}

#[tokio::test]
async fn a_removal_whose_credential_is_rotated_during_its_upload_removes_nothing() {
    use tower::ServiceExt;
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    stop(&m, looping).await;
    seed_done_run(&m, OWN, "ended", 1_000).await;
    let rotate = async |token: &str| {
        crate::application::Configuration::new(&m)
            .patch_config(json!({"daemon": {"token": token}}))
            .await
            .unwrap();
    };
    rotate("root-secret").await;
    let router = crate::api::router(m.clone())
        .layer(axum::middleware::from_fn_with_state(m.clone(), crate::auth));

    // Authenticated and admitted, then its body stalls.
    let (entered, observed) = tokio::sync::oneshot::channel();
    let (release, resume) = tokio::sync::oneshot::channel::<()>();
    let body = prost::Message::encode_to_vec(&wire::RunsRemove {
        ids: vec!["ended".into()],
    });
    let stream = futures::stream::once(async move {
        entered.send(()).unwrap();
        resume.await.unwrap();
        Ok::<_, std::io::Error>(body)
    });
    let request = axum::http::Request::post("/api/runs/remove")
        .header(crate::shared::protocol::TOKEN_HEADER, "root-secret")
        .header("content-type", crate::shared::http_wire::CONTENT_TYPE)
        .body(axum::body::Body::from_stream(stream))
        .unwrap();
    let removal = tokio::spawn(router.oneshot(request));
    let limit = std::time::Duration::from_secs(10);
    tokio::time::timeout(limit, observed)
        .await
        .unwrap()
        .unwrap();
    // Returning to the original token does not revive the request.
    rotate("rotated-root").await;
    rotate("root-secret").await;
    release.send(()).unwrap();

    let response = tokio::time::timeout(limit, removal).await.unwrap();
    assert_eq!(
        response.unwrap().unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let engine = m.services.flow_engine.get().unwrap();
    assert!(
        engine.run_view("ended").await.unwrap().is_some(),
        "it stays"
    );
}

#[tokio::test]
async fn a_run_the_engine_fails_leaves_an_alert_in_the_inbox() {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(&m);
    // Its flow does not exist, so the engine fails it.
    seed_run(&m, "own", "r1", 1).await;
    let engine = std::sync::Arc::clone(m.services.flow_engine.get().unwrap());
    engine.resume().await;
    let notifications = &m.services.notifications;
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while notifications.pending().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the failed run raises an alert");
    let pending = notifications.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].title, "flow:f#r1 failed");
    assert_eq!(pending[0].project, "own");
    engine.shutdown().await;
    looping.abort();
}
