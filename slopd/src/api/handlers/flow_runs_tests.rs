use super::*;
use crate::api::protobuf::Proto;
use crate::config::{Config, ProjectCfg};
use crate::credentials::Cap;
use crate::flows::api::call::Call;
use axum::extract::{Extension, Path, Query, State};
use axum::http::HeaderMap;
use serde_json::json;

const OWN: &str = "0123456789abcdef";

fn agent(access: FlowAccess) -> FlowCaller {
    FlowCaller::Agent {
        name: "alice".into(),
        identity: "aaaaaaaaaaaaaaaa".into(),
        project: Some(OWN.into()),
        access,
    }
}

fn owned_by(id: &str) -> Actor {
    Actor::Agent {
        id: id.into(),
        name: "someone".into(),
    }
}

#[test]
fn the_host_reads_and_changes_every_run() {
    assert!(FlowCaller::Host.reads("any"));
    FlowCaller::Host.may_change(&Actor::Host, "any").unwrap();
    assert_eq!(FlowCaller::Host.agent_name(), None);
}

#[test]
fn an_agents_flows_permission_decides_what_it_reads_and_changes() {
    let denied = agent(FlowAccess::Deny);
    assert!(!denied.reads(OWN));
    assert_eq!(
        denied.may_change(&Actor::Host, OWN).unwrap_err().0,
        StatusCode::FORBIDDEN
    );

    let own = agent(FlowAccess::Own);
    assert!(own.reads(OWN));
    assert!(!own.reads("elsewhere"), "only its own project's runs");
    own.may_change(&owned_by("aaaaaaaaaaaaaaaa"), OWN).unwrap();
    let (status, Proto(message)) = own.may_change(&Actor::Host, OWN).unwrap_err();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        message.error,
        "Your flows permission covers only flows you own."
    );
    assert!(own.may_change(&owned_by("bbbbbbbbbbbbbbbb"), OWN).is_err());

    let project = agent(FlowAccess::Project);
    project.may_change(&Actor::Host, OWN).unwrap();
    let (_, Proto(message)) = project.may_change(&Actor::Host, "elsewhere").unwrap_err();
    assert_eq!(
        message.error,
        "Agents act only on flows of their own project."
    );
    assert_eq!(project.agent_name().as_deref(), Some("alice"));
}

#[test]
fn an_agent_lists_runs_of_its_own_project_only() {
    assert_eq!(FlowCaller::Host.run_scope(None), Some(None));
    assert_eq!(
        FlowCaller::Host.run_scope(Some("x".into())),
        Some(Some("x".into()))
    );
    let own = agent(FlowAccess::Own);
    assert_eq!(
        own.run_scope(None),
        Some(Some(OWN.into())),
        "scoped before the limit"
    );
    assert_eq!(own.run_scope(Some(OWN.into())), Some(Some(OWN.into())));
    assert_eq!(own.run_scope(Some("elsewhere".into())), None);
    assert_eq!(agent(FlowAccess::Deny).run_scope(None), None);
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
        line: Some(7),
        started_ms: 1,
        finished_ms: Some(2),
    };
    let view = call_view(&entry, false);
    assert_eq!(view.state, "finished");
    assert_eq!(view.name, "task.send");
    assert_eq!(view.line, 7);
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
    alice.permissions.flows = FlowAccess::Own;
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
                    trigger: crate::flows::store::RunTrigger::Start { by: Actor::Host },
                    key: None,
                    subject: None,
                    owner: Actor::Host,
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
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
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
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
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
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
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
        alice.permissions.flows = FlowAccess::Deny;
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
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
    {
        let mut cfg = m.config_authority.write().await;
        cfg.projects[0].flow_approval = false;
    }
    let flows = crate::application::flows::Flows::new(&m);
    let save = |name: &str, who: crate::flows::access::Caller| {
        let flows = flows.clone();
        let name = name.to_owned();
        async move {
            flows
                .save(
                    &who,
                    crate::application::flows::SaveRequest {
                        project: "own".into(),
                        name: name.clone(),
                        text: STARTABLE.into(),
                        test_text: None,
                        base_hash: None,
                        base_tests_hash: None,
                    },
                )
                .await
                .expect("saved");
            flows
                .set_settings(
                    &who,
                    "own",
                    &name,
                    crate::flows::access::SettingsChange {
                        mode: Some(crate::flows::store::FlowMode::On),
                        ..Default::default()
                    },
                )
                .await
                .expect("on");
        }
    };
    save("users", crate::flows::access::Caller::Host).await;
    let alice = flows.caller("alice").await.expect("alice");
    save("alices", alice).await;

    // An own-only agent starts its own flow, never the user's.
    start_as(&m, "alice", "alices", false).await.expect("hers");
    let (status, _) = start_as(&m, "alice", "users", false)
        .await
        .expect_err("the user's");
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The project starts asking for approval: alice's flow, already On, waits for it.
    {
        let mut cfg = m.config_authority.write().await;
        cfg.projects[0].flow_approval = true;
    }
    let (status, Proto(message)) = start_as(&m, "host", "alices", false)
        .await
        .expect_err("awaits approval");
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        message.error.contains("awaits the user's approval"),
        "{}",
        message.error
    );
    let dry = start_as(&m, "host", "alices", true)
        .await
        .expect("a dry start");
    assert_eq!(dry.0.mode, "dry_run");

    if let Some(engine) = m.services.flow_engine.get() {
        engine.shutdown().await;
    }
    looping.abort();
}

/// The running engine and an On flow `s` with tests, on a host with no free evaluation
/// child and nothing kept, as after a restart.
async fn busy_host() -> (App, tokio::task::JoinHandle<()>) {
    let m = app();
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
    {
        let mut cfg = m.config_authority.write().await;
        cfg.projects[0].flow_approval = false;
    }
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
    let looping = crate::flows::engine::daemon::spawn(
        &m,
        std::sync::Arc::new(crate::application::flows::StoreCatalog::new(&m)),
    );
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
