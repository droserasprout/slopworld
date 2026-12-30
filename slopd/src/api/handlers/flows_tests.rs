use super::*;
use crate::config::{Config, ProjectCfg, SessionCfg};
use crate::flows::engine::fixtures::{DELIVER, DELIVER_TEST};
use axum::extract::Query;

const OWN: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";

fn app() -> App {
    let agent = |name: &str, state: &str| SessionCfg {
        name: name.into(),
        project: "own".into(),
        state_id: state.into(),
        permissions: crate::config::AgentPermissions {
            flows: crate::config::ProjectScope::Deny,
            ..Default::default()
        },
        ..Default::default()
    };
    crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("own", "/tmp").with_id(OWN),
            ProjectCfg::at("other", "/tmp").with_id(OTHER),
        ],
        sessions: vec![
            agent("alice", "aaaaaaaaaaaaaaaa"),
            agent("bob", "bbbbbbbbbbbbbbbb"),
        ],
        ..Default::default()
    })
}

fn caller(name: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        crate::shared::protocol::SESSION_HEADER,
        name.parse().unwrap(),
    );
    headers
}

/// An agent's own scoped token.
fn scoped(name: &str) -> (Cap, HeaderMap) {
    let cap = Cap::scoped(name);
    (cap, caller(name))
}

fn host() -> (Cap, HeaderMap) {
    (Cap::Root, caller(crate::tasks::HOST))
}

fn asking(project: &str) -> wire::DecisionAsk {
    wire::DecisionAsk {
        project: project.into(),
        title: "Land it?".into(),
        body: "The branch is green.".into(),
        choices: vec![
            wire::DecisionChoice {
                key: "land".into(),
                label: "Land".into(),
                comment: String::new(),
            },
            wire::DecisionChoice {
                key: "changes".into(),
                label: "Ask for changes".into(),
                comment: "required".into(),
            },
        ],
        ..Default::default()
    }
}

async fn ask(
    m: &App,
    (cap, headers): (Cap, HeaderMap),
    q: wire::DecisionAsk,
) -> ApiResult<wire::Decision> {
    ask_decision(State(m.clone()), Extension(cap), headers, Proto(q)).await
}

async fn read(m: &App, (cap, headers): (Cap, HeaderMap), id: &str) -> ApiResult<wire::Decision> {
    one_decision(State(m.clone()), Extension(cap), headers, Path(id.into())).await
}

async fn list(m: &App, (cap, headers): (Cap, HeaderMap)) -> Vec<String> {
    let Proto(reply) = list_decisions(State(m.clone()), Extension(cap), headers)
        .await
        .unwrap();
    reply.decisions.into_iter().map(|d| d.id).collect()
}

async fn withdraw(m: &App, (cap, headers): (Cap, HeaderMap), id: &str) -> ApiResult<wire::Ack> {
    withdraw_decision(State(m.clone()), Extension(cap), headers, Path(id.into())).await
}

async fn answer(m: &App, id: &str, choice: &str, comment: &str) -> ApiResult<wire::Decision> {
    reply(
        m,
        id,
        wire::DecisionReply {
            choice: choice.into(),
            comment: comment.into(),
            items: Vec::new(),
        },
    )
    .await
}

async fn reply(m: &App, id: &str, q: wire::DecisionReply) -> ApiResult<wire::Decision> {
    answer_decision(State(m.clone()), Path(id.into()), Proto(q)).await
}

fn status<T: std::fmt::Debug>(result: ApiResult<T>) -> StatusCode {
    result.unwrap_err().0
}

#[tokio::test]
async fn agents_ask_in_their_project_and_see_only_their_own_decisions() {
    let m = app();
    m.sessions.sync_from_config().await;
    // An empty project is the caller's own; another project is refused.
    let Proto(mine) = ask(&m, scoped("alice"), asking("")).await.unwrap();
    assert_eq!(mine.project, OWN);
    assert_eq!(mine.asker, "alice");
    assert_eq!(mine.state, "open");
    assert_eq!(
        status(ask(&m, scoped("alice"), asking("other")).await),
        StatusCode::FORBIDDEN
    );
    let Proto(theirs) = ask(&m, scoped("bob"), asking("own")).await.unwrap();

    // Other agents' decisions are invisible: listed nowhere, read and withdrawn as missing.
    assert_eq!(list(&m, scoped("alice")).await, vec![mine.id.clone()]);
    assert_eq!(
        status(read(&m, scoped("alice"), &theirs.id).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        status(withdraw(&m, scoped("alice"), &theirs.id).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read(&m, scoped("bob"), &theirs.id).await.unwrap().0.id,
        theirs.id
    );
    // The user sees them all.
    assert_eq!(
        list(&m, host()).await,
        vec![theirs.id.clone(), mine.id.clone()]
    );

    // The asker withdraws its own, once.
    withdraw(&m, scoped("alice"), &mine.id).await.unwrap();
    assert_eq!(
        read(&m, scoped("alice"), &mine.id).await.unwrap().0.state,
        "withdrawn"
    );
    assert_eq!(
        status(withdraw(&m, scoped("alice"), &mine.id).await),
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn a_question_shows_its_agent_under_the_name_it_has_now() {
    let m = app();
    m.sessions.sync_from_config().await;
    let (alice, headers) = scoped("alice");
    let Proto(asked) = ask(&m, (alice, headers), asking(OWN)).await.unwrap();
    let before = inbox(State(m.clone()), Query(InboxQuery::default()))
        .await
        .unwrap()
        .0;
    assert_eq!(before.decisions[0].asker, "alice");

    // The agent gets another name, and a new agent takes the old one.
    let config = m.config_authority.snapshot().await;
    let edits = crate::application::SessionEdits::new(&m);
    let mut renamed = config.session("alice").unwrap().clone();
    renamed.name = "carol".into();
    edits.update("alice", renamed).await.unwrap();
    edits
        .add(SessionCfg {
            name: "alice".into(),
            project: "own".into(),
            command: "bash".into(),
            ..Default::default()
        })
        .await
        .unwrap();

    // A client that already shows the question reads it again.
    let query = InboxQuery {
        since: Some(before.revision),
    };
    let after = inbox(State(m.clone()), Query(query)).await.unwrap().0;
    assert!(!after.unchanged);
    assert_eq!(after.decisions[0].asker, "carol");
    let Proto(listed) = {
        let (cap, headers) = host();
        list_decisions(State(m.clone()), Extension(cap), headers)
            .await
            .unwrap()
    };
    assert_eq!(listed.decisions[0].asker, "carol");
    assert_eq!(read(&m, host(), &asked.id).await.unwrap().0.asker, "carol");
    let notices = m.services.notifications.pending();
    assert_eq!(notices[0].session, "carol");
    assert_eq!(notices[0].title, "carol asks: Land it?");
    let Proto(answered) = answer(&m, &asked.id, "land", "").await.unwrap();
    assert_eq!(answered.asker, "carol");
}

#[tokio::test]
async fn the_user_answers_once_within_the_comment_rules() {
    let m = app();
    m.sessions.sync_from_config().await;
    let Proto(asked) = ask(&m, host(), asking(OWN)).await.unwrap();
    assert_eq!(asked.asker, "host");
    assert_eq!(
        status(answer(&m, &asked.id, "changes", "").await),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(answer(&m, &asked.id, "ship", "").await),
        StatusCode::BAD_REQUEST
    );
    let Proto(answered) = answer(&m, &asked.id, "changes", "Rename it").await.unwrap();
    assert_eq!(answered.state, "answered");
    let recorded = answered.answer.unwrap();
    assert_eq!(
        (recorded.choice.as_str(), recorded.by.as_str()),
        ("changes", "host")
    );
    assert_eq!(recorded.comment, "Rename it");
    // First answer wins.
    assert_eq!(
        status(answer(&m, &asked.id, "land", "").await),
        StatusCode::CONFLICT
    );
    assert_eq!(
        status(answer(&m, "0000000000000000", "land", "").await),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn asks_are_checked_at_the_boundary() {
    let m = app();
    m.sessions.sync_from_config().await;
    let deadline = |deadline: &str, default: Option<&str>| wire::DecisionAsk {
        deadline: Some(deadline.into()),
        default_choice: default.map(Into::into),
        ..asking(OWN)
    };
    assert_eq!(
        status(ask(&m, host(), deadline("soon", Some("land"))).await),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(ask(&m, host(), deadline("1h", None)).await),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(ask(&m, host(), deadline("1h", Some("nope"))).await),
        StatusCode::BAD_REQUEST
    );
    let Proto(timed) = ask(&m, host(), deadline("1h", Some("land"))).await.unwrap();
    let left = timed.deadline_ms.unwrap() - timed.created_ms;
    assert!((3_590_000..=3_600_000).contains(&left), "{left}");

    let about = |about: &str| wire::DecisionAsk {
        about: vec![about.into()],
        ..asking(OWN)
    };
    assert_eq!(
        status(ask(&m, host(), about("agent:alice")).await),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(ask(&m, host(), about("card:SW-1")).await),
        StatusCode::BAD_REQUEST
    );
    let rule = wire::DecisionAsk {
        choices: Vec::new(),
        comment: "sometimes".into(),
        ..asking(OWN)
    };
    assert_eq!(status(ask(&m, host(), rule).await), StatusCode::BAD_REQUEST);
    assert_eq!(
        status(ask(&m, host(), asking("nowhere")).await),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn inbox_reads_are_conditional_on_the_revision() {
    let m = app();
    m.sessions.sync_from_config().await;
    let Proto(asked) = ask(&m, scoped("alice"), asking("")).await.unwrap();
    let Proto(first) = inbox(State(m.clone()), Query(InboxQuery::default()))
        .await
        .unwrap();
    assert!(!first.unchanged);
    assert_eq!(first.decisions.len(), 1);
    assert_eq!(first.decisions[0].id, asked.id);
    let Proto(again) = inbox(
        State(m.clone()),
        Query(InboxQuery {
            since: Some(first.revision.clone()),
        }),
    )
    .await
    .unwrap();
    assert!(again.unchanged);
    assert!(again.decisions.is_empty());
    assert_eq!(again.revision, first.revision);

    answer(&m, &asked.id, "land", "").await.unwrap();
    let Proto(after) = inbox(
        State(m.clone()),
        Query(InboxQuery {
            since: Some(first.revision),
        }),
    )
    .await
    .unwrap();
    assert!(!after.unchanged);
    assert!(after.decisions.is_empty());
}

#[tokio::test]
async fn the_inbox_answers_with_a_notice_about_a_card() {
    use crate::application::notifications::{NotificationDraft, NotificationKind};
    use crate::flows::decisions::{RefKind, Reference};
    let m = app();
    m.services.notifications.raise(
        &Default::default(),
        NotificationDraft {
            kind: NotificationKind::FlowNotice,
            session: String::new(),
            title: "flow:deliver#r1: Deployed".into(),
            body: String::new(),
            task_id: String::new(),
            decision: None,
            about: vec![Reference {
                label: "Fix it".into(),
                card: "3a7e059e".into(),
                ..Reference::new(RefKind::Card, "SW-1")
            }],
            project: "p1".into(),
        },
    );
    let Proto(reply) = inbox(State(m), Query(InboxQuery::default())).await.unwrap();
    let alert = &reply.alerts[0];
    assert_eq!(
        (alert.kind.as_str(), alert.project.as_str()),
        ("flow_notice", "p1")
    );
    assert_eq!(
        alert.about,
        [wire::FlowLink {
            kind: "card".into(),
            id: "SW-1".into(),
            label: "Fix it".into(),
        }]
    );
}

#[tokio::test]
async fn an_agent_asks_in_the_project_its_session_names_not_one_with_that_id() {
    const NAMED: &str = "aaaaaaaaaaaaaaab";
    // Project A is named after project B's ID.
    let m = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at(OTHER, "/tmp").with_id(NAMED),
            ProjectCfg::at("other", "/tmp").with_id(OTHER),
        ],
        sessions: vec![SessionCfg {
            name: "alice".into(),
            project: OTHER.into(),
            state_id: "aaaaaaaaaaaaaaaa".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    m.sessions.sync_from_config().await;
    let Proto(own) = ask(&m, scoped("alice"), asking("")).await.unwrap();
    assert_eq!(own.project, NAMED);
    // Naming its project by name is its own; B, by B's name, is not.
    let Proto(named) = ask(&m, scoped("alice"), asking(OTHER)).await.unwrap();
    assert_eq!(named.project, NAMED);
    assert_eq!(
        status(ask(&m, scoped("alice"), asking("other")).await),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn card_references_follow_the_agents_board_permissions() {
    let mut cfg = Config {
        projects: vec![ProjectCfg::at("own", "/tmp").with_id(OWN)],
        ..Default::default()
    };
    for (name, state, permissions) in [
        (
            "reader",
            "aaaaaaaaaaaaaaaa",
            crate::config::AgentPermissions::default(),
        ),
        (
            "off",
            "bbbbbbbbbbbbbbbb",
            crate::config::AgentPermissions {
                board_access: crate::config::BoardAccess::Off,
                ..Default::default()
            },
        ),
    ] {
        cfg.sessions.push(SessionCfg {
            name: name.into(),
            project: "own".into(),
            state_id: state.into(),
            permissions,
            ..Default::default()
        });
    }
    let m = crate::application::test_application(cfg);
    m.sessions.sync_from_config().await;
    let boards = &m.services.boards;
    let projects = vec![(OWN.to_owned(), "own".to_owned())];
    let edit = |action: &str, column: String, text: &str| wire::BoardEdit {
        board: OWN.into(),
        action: action.into(),
        column,
        text: text.into(),
        ..Default::default()
    };
    boards
        .run(
            projects.clone(),
            Some((edit("enable-board", String::new(), "own"), "host".into())),
        )
        .await
        .unwrap();
    let column = boards.run(projects.clone(), None).await.unwrap().boards[0].columns[0]
        .id
        .clone();
    let catalog = boards
        .run(
            projects,
            Some((edit("add-card", column, "Secret plan"), "host".into())),
        )
        .await
        .unwrap();
    let key = catalog.boards[0].columns[0].cards[0].key.clone();
    let about = || wire::DecisionAsk {
        about: vec![format!("card:{key}")],
        ..asking("")
    };
    let refused = ask(&m, scoped("off"), about()).await.unwrap_err();
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);
    assert!(!format!("{refused:?}").contains("Secret plan"));
    let Proto(seen) = ask(&m, scoped("reader"), about()).await.unwrap();
    assert_eq!(seen.about[0].label, "Secret plan");
}

fn request(name: &str, text: &str, test_text: Option<&str>) -> wire::FlowCheckRequest {
    wire::FlowCheckRequest {
        project: "p".to_owned(),
        name: name.to_owned(),
        text: text.to_owned(),
        test_text: test_text.map(str::to_owned),
        run_tests: test_text.is_some(),
    }
}

async fn check_as(cap: Cap, q: Proto<wire::FlowCheckRequest>) -> ApiResult<wire::FlowCheckReply> {
    check_as_in(&app(), cap, q).await
}

async fn check_as_in(
    m: &App,
    cap: Cap,
    q: Proto<wire::FlowCheckRequest>,
) -> ApiResult<wire::FlowCheckReply> {
    check_flow(State(m.clone()), Extension(cap), HeaderMap::new(), q).await
}

#[tokio::test]
async fn check_reports_diagnostics_summary_and_the_diagram() {
    let Proto(reply) = check_as(Cap::Root, Proto(request("deliver", &DELIVER, None)))
        .await
        .expect("checked");
    let summary = reply.summary.expect("summary");
    assert_eq!(
        (summary.project.as_str(), summary.name.as_str()),
        ("p", "deliver")
    );
    assert_eq!(summary.title, "Deliver");
    assert_eq!(summary.key.as_deref(), Some("worktree"));
    assert_eq!(summary.triggers[0].r#type, "start");
    assert_eq!(summary.triggers[0].summary, "start()");
    assert_eq!(summary.inputs[0].kind, "worktree");
    assert_eq!(
        summary.inputs[1].default_json.as_deref(),
        Some("\"attached\"")
    );
    assert_eq!(summary.inputs[0].default_json, None);
    // Deliver runs host.run without declaring limits(host_commands=...).
    assert!(!summary.valid);
    let host = reply
        .diagnostics
        .iter()
        .find(|d| d.code == "host-command")
        .expect("host-command");
    assert_eq!(
        (host.severity.as_str(), host.stage.as_str()),
        ("error", "workspace")
    );
    assert_eq!(host.path, "deliver.star");
    assert!(host.line > 0 && host.column > 0 && host.end_line >= host.line);
    let diagram = reply.diagram.expect("diagram");
    assert_eq!(
        diagram,
        crate::flows::diagram::diagram(
            "deliver.star",
            &std::collections::BTreeMap::from([("deliver.star".to_owned(), DELIVER.to_owned())])
        )
    );
    assert!(!diagram.nodes.is_empty());
    assert!(reply.tests.is_empty());
}

#[tokio::test]
async fn check_runs_tests_when_asked() {
    let Proto(reply) = check_as(
        Cap::Root,
        Proto(request("deliver", &DELIVER, Some(DELIVER_TEST))),
    )
    .await
    .expect("checked");
    assert_eq!(reply.tests.len(), 5);
    assert!(reply.tests.iter().all(|t| t.passed), "{:?}", reply.tests);
    let waiting = reply
        .tests
        .iter()
        .find(|t| t.name == "test_rebase_conflict_sends_a_fix")
        .expect("test");
    let states: Vec<&str> = waiting.calls.iter().map(|c| c.state.as_str()).collect();
    assert_eq!(states, vec!["finished", "finished", "planned"]);
    assert_eq!(waiting.calls[0].name, "worktree.rebase");
    assert!(
        waiting.calls[0]
            .outcome_json
            .contains("conflict in web/src/a.ts")
    );
    assert_eq!(waiting.calls[2].idx, 2);
}

#[tokio::test]
async fn check_reports_syntax_errors_and_refuses_bad_names() {
    let Proto(reply) = check_as(Cap::Root, Proto(request("broken", "def main(:\n", None)))
        .await
        .expect("checked");
    assert_eq!(reply.diagnostics.len(), 1);
    assert_eq!(reply.diagnostics[0].stage, "syntax");
    assert_eq!(reply.diagnostics[0].path, "broken.star");
    assert!(!reply.summary.expect("summary").valid);

    for name in ["", "Deliver", "../x", "-x", "a.b"] {
        let (status, _) = check_as(Cap::Root, Proto(request(name, "x = 1\n", None)))
            .await
            .expect_err(name);
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}");
    }
}

#[tokio::test]
async fn checking_needs_the_flows_permission_for_agents() {
    let session = |name: &str, state: &str, flows| SessionCfg {
        name: name.into(),
        project: "own".into(),
        state_id: state.into(),
        permissions: crate::config::AgentPermissions {
            flows,
            ..Default::default()
        },
        ..Default::default()
    };
    let m = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("own", "/tmp").with_id(OWN)],
        sessions: vec![
            session(
                "denied",
                "aaaaaaaaaaaaaaaa",
                crate::config::ProjectScope::Deny,
            ),
            session(
                "writer",
                "bbbbbbbbbbbbbbbb",
                crate::config::ProjectScope::Project,
            ),
        ],
        ..Default::default()
    });
    let flow = "def main():\n    return 1\n\nflow(name=\"m\", on=start(), main=main)\n";
    for agent in ["denied", "gone"] {
        let (status, _) = check_as_in(&m, scoped(agent).0, Proto(request("m", flow, None)))
            .await
            .expect_err(agent);
        assert_eq!(status, StatusCode::FORBIDDEN, "{agent}");
    }
    let Proto(reply) = check_as_in(&m, scoped("writer").0, Proto(request("m", flow, None)))
        .await
        .expect("an agent with flows permission checks");
    assert!(reply.summary.expect("summary").valid);
    check_as_in(&m, Cap::Root, Proto(request("m", flow, None)))
        .await
        .expect("the user checks");
}

#[tokio::test]
async fn a_huge_repetition_fails_the_check_not_the_daemon() {
    let text = "X = [0] * 2000000000\n";
    let Proto(reply) = check_as(Cap::Root, Proto(request("big", text, None)))
        .await
        .expect("checked");
    assert_eq!(reply.diagnostics.len(), 1, "{:?}", reply.diagnostics);
    assert!(
        reply.diagnostics[0]
            .message
            .starts_with("evaluation exceeded its memory or time limit"),
        "{}",
        reply.diagnostics[0].message
    );
    assert!(!reply.summary.expect("summary").valid);
}

/// Nesting past any stack the daemon's threads have: parsing it in-process would overflow.
fn deeply_nested() -> String {
    let depth = 200_000;
    format!("X = {}1{}\n", "(".repeat(depth), ")".repeat(depth))
}

#[tokio::test]
async fn deep_nesting_is_drawn_in_the_child_and_never_parsed_by_the_daemon() {
    let text = deeply_nested();
    let Proto(reply) = check_as(Cap::Root, Proto(request("deep", &text, None)))
        .await
        .expect("checked");
    assert!(reply.diagram.expect("diagram").nodes.is_empty());
    assert!(!reply.summary.expect("summary").valid);

    // Saved and read back: the read draws nothing in the daemon either.
    let m = app();
    let (cap, headers) = host();
    let Proto(saved) = save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("deep", &text, None)),
    )
    .await
    .expect("saved");
    assert!(saved.diagram.expect("diagram").nodes.is_empty());
    let Proto(read) = one_flow(
        State(m.clone()),
        Extension(cap),
        headers,
        Path(("own".into(), "deep".into())),
        Query(FlowQuery::default()),
    )
    .await
    .expect("read");
    assert!(read.diagram.expect("diagram").nodes.is_empty());
}

// ── Flow store routes ──

const SIMPLE: &str = "def main():\n    return 1\n\nflow(name=\"S\", on=start(), main=main)\n";

fn flow_save(name: &str, text: &str, base: Option<String>) -> wire::FlowSave {
    wire::FlowSave {
        project: "own".into(),
        name: name.into(),
        text: text.into(),
        test_text: None,
        base_hash: base,
        base_tests_hash: None,
    }
}

async fn list_of(
    m: &App,
    (cap, headers): (Cap, HeaderMap),
    since: Option<String>,
) -> wire::FlowsReply {
    let Proto(reply) = list_flows(
        State(m.clone()),
        Extension(cap),
        headers,
        Query(FlowsQuery {
            since,
            project: None,
        }),
    )
    .await
    .expect("listed");
    reply
}

#[tokio::test]
async fn flow_lists_carry_the_built_in_templates() {
    let m = app();
    let listed = list_of(&m, host(), None).await;
    let names: Vec<&str> = listed.templates.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names.first(), Some(&"deliver"), "Deliver first: {names:?}");
    let deliver = &listed.templates[0];
    assert_eq!(deliver.text, crate::flows::templates::all()[0].text);
    assert!(!deliver.test_text.is_empty() && !deliver.description.is_empty());
    // An agent that may read no flows (alice: deny) still sees what it could copy.
    let denied = list_of(&m, scoped("alice"), None).await;
    assert!(denied.flows.is_empty());
    assert_eq!(denied.templates, listed.templates);
}

#[tokio::test]
async fn flow_lists_are_conditional_on_their_content() {
    let m = app();
    let first = list_of(&m, host(), None).await;
    assert!(first.flows.is_empty() && !first.unchanged);
    let same = list_of(&m, host(), Some(first.revision.clone())).await;
    assert!(same.unchanged && same.flows.is_empty() && same.templates.is_empty());
    assert_eq!(same.revision, first.revision);

    let mut events = m.services.subscribe();
    let (cap, headers) = host();
    let Proto(saved) = save_flow(
        State(m.clone()),
        Extension(cap),
        None,
        headers,
        Proto(flow_save("s", SIMPLE, None)),
    )
    .await
    .expect("saved");
    let summary = saved.summary.expect("summary");
    assert_eq!(summary.mode, "off");
    assert_eq!(summary.approval, "not_required");
    assert!(summary.valid);
    assert_eq!(summary.project_name, "own");
    // What an approval names: the source and what it loads, not the entry's hash alone.
    assert_eq!(summary.review_hash.len(), 64);
    assert_ne!(summary.review_hash, summary.hash);
    assert!(!saved.diagram.expect("diagram").nodes.is_empty());
    let pushed = events.try_recv().expect("flows push");
    assert!(matches!(
        pushed.event(),
        crate::application::Event::FlowsChanged { projects } if projects == &[OWN.to_owned()]
    ));

    let changed = list_of(&m, host(), Some(first.revision.clone())).await;
    assert!(!changed.unchanged);
    assert_eq!(changed.flows.len(), 1);
    assert_eq!(changed.flows[0].project_name, "own");
    assert_ne!(changed.revision, first.revision);
    // Settings move the revision too.
    let (cap, headers) = host();
    set_flow_settings(
        State(m.clone()),
        Extension(cap),
        None,
        headers,
        Path(("own".into(), "s".into())),
        Proto(wire::FlowSettings {
            mode: Some("dry_run".into()),
            ..Default::default()
        }),
    )
    .await
    .expect("dry run");
    let after = list_of(&m, host(), Some(changed.revision.clone())).await;
    assert!(!after.unchanged);
    assert_eq!(after.flows[0].mode, "dry_run");
}

#[tokio::test]
async fn a_stale_tests_only_save_answers_409() {
    let m = app();
    let save = |q: wire::FlowSave| {
        let m = m.clone();
        async move {
            let (cap, headers) = host();
            save_flow(State(m), Extension(cap), None, headers, Proto(q)).await
        }
    };
    let mut created = flow_save("s", SIMPLE, None);
    created.test_text = Some("def test_a():\n    pass\n".into());
    let Proto(read) = save(created).await.expect("created");
    let summary = read.summary.expect("summary");
    assert_eq!(summary.tests_hash.len(), 64);

    let edit = |tests: &str| wire::FlowSave {
        test_text: Some(tests.into()),
        base_tests_hash: Some(summary.tests_hash.clone()),
        ..flow_save("s", SIMPLE, Some(summary.hash.clone()))
    };
    let Proto(first) = save(edit("def test_b():\n    pass\n"))
        .await
        .expect("first editor");
    assert_ne!(
        first.summary.expect("summary").tests_hash,
        summary.tests_hash
    );
    let (status, _) = save(edit("def test_c():\n    pass\n"))
        .await
        .expect_err("stale tests");
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn flow_routes_answer_with_statuses() {
    let m = app();
    let (cap, headers) = host();
    save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("s", SIMPLE, None)),
    )
    .await
    .expect("saved");
    let (status, _) = save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("s", SIMPLE, None)),
    )
    .await
    .expect_err("exists");
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("s", SIMPLE, Some("stale".into()))),
    )
    .await
    .expect_err("stale");
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("../s", SIMPLE, None)),
    )
    .await
    .expect_err("bad name");
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let read = |project: &str, name: &str, hash: Option<String>| {
        one_flow(
            State(m.clone()),
            Extension(cap.clone()),
            headers.clone(),
            Path((project.to_owned(), name.to_owned())),
            Query(FlowQuery { hash, run: None }),
        )
    };
    let Proto(source) = read(OWN, "s", None).await.expect("by id");
    assert_eq!(source.text, SIMPLE);
    assert_eq!(
        read("nowhere", "s", None).await.expect_err("project").0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read("own", "t", None).await.expect_err("flow").0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read("own", "s", Some("nohash".into()))
            .await
            .expect_err("hash")
            .0,
        StatusCode::NOT_FOUND
    );
}

/// As after an upgrade: the earlier daemon stored the user's approval of the flow alone and
/// left the agent's library it loads awaiting approval. The user reviews and approves it
/// again as `flow show` and `flow approve` do.
#[tokio::test]
async fn approving_an_approved_flow_covers_the_library_that_holds_it() {
    use crate::config::{FlowApproval, FlowSettingsCfg};
    let m = app();
    let (cap, headers) = host();
    let calls = |file: &str| {
        format!(
            "load(\"{file}.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"F\", on=start(), main=main)\n"
        )
    };
    let library = "def one():\n    return 1\n";
    // `middle` and `plain` have no settings of their own.
    let middle = "load(\"lib.star\", _one = \"one\")\n\ndef one():\n    return _one()\n";
    let dir = m
        .workspace
        .configuration
        .records
        .binding
        .config
        .join("flows")
        .join(OWN);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [
        ("lib", library),
        ("middle", middle),
        ("plain", library),
        ("direct", &calls("lib")),
        ("through", &calls("middle")),
        ("free", &calls("plain")),
    ] {
        std::fs::write(dir.join(format!("{name}.star")), text).unwrap();
    }
    let store = async |name: &str, mode, approval| {
        let settings = FlowSettingsCfg {
            mode,
            approval,
            approval_request: None,
        };
        let mut config = m.config_authority.write().await;
        let project = config.projects.iter_mut().find(|p| p.id == OWN).unwrap();
        project.flows.insert(name.into(), settings);
    };
    for name in ["direct", "through", "free"] {
        store(name, FlowMode::On, FlowApproval::Approved).await;
    }
    let active = async || -> Vec<String> {
        let flows = Flows::new(&m).active().await.expect("active");
        flows.into_iter().map(|flow| flow.name).collect()
    };
    let show = async |name: &str| {
        let Proto(source) = one_flow(
            State(m.clone()),
            Extension(cap.clone()),
            headers.clone(),
            Path(("own".into(), name.into())),
            Query(FlowQuery::default()),
        )
        .await
        .expect("shown");
        source.summary.expect("summary")
    };
    let approve = async |name: &str, hash: String| {
        set_flow_settings(
            State(m.clone()),
            Extension(cap.clone()),
            None,
            headers.clone(),
            Path(("own".into(), name.into())),
            Proto(wire::FlowSettings {
                approved: Some(true),
                approved_hash: Some(hash),
                ..Default::default()
            }),
        )
        .await
    };
    for name in ["direct", "through"] {
        store("lib", FlowMode::Off, FlowApproval::Pending).await;
        assert_eq!(active().await, ["free"], "{name}");
        let shown = show(name).await;
        assert_eq!(
            (shown.mode.as_str(), shown.approval.as_str()),
            ("on", "pending")
        );

        // The entry's own hash does not name what the flow loads.
        let (status, _) = approve(name, shown.hash).await.expect_err("another hash");
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(active().await, ["free"], "{name}");

        let Proto(approved) = approve(name, shown.review_hash).await.expect("approved");
        assert_eq!(
            (approved.mode.as_str(), approved.approval.as_str()),
            ("on", "approved"),
            "{name}"
        );
        assert_eq!(show("lib").await.approval, "approved");
        assert_eq!(active().await, ["direct", "free", "through"]);
    }
}

#[tokio::test]
async fn an_unavailable_evaluation_answers_503_not_500() {
    let m = app();
    let (cap, headers) = host();
    save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("s", SIMPLE, None)),
    )
    .await
    .expect("saved");
    // As after a restart on a busy host: nothing kept, no free child.
    m.services
        .flows
        .children_unavailable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    m.services.flows.forget_checks();
    let (status, Proto(message)) = set_flow_settings(
        State(m.clone()),
        Extension(cap),
        None,
        headers,
        Path(("own".into(), "s".into())),
        Proto(wire::FlowSettings {
            mode: Some("on".into()),
            ..Default::default()
        }),
    )
    .await
    .expect_err("unchecked");
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        message.error.contains("evaluation unavailable, try again"),
        "{}",
        message.error
    );
}

#[tokio::test]
async fn flow_settings_tests_and_deletes_answer_with_statuses() {
    let m = app();
    let (cap, headers) = host();
    save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("s", SIMPLE, None)),
    )
    .await
    .expect("saved");
    let settings = |q: wire::FlowSettings| {
        set_flow_settings(
            State(m.clone()),
            Extension(cap.clone()),
            None,
            headers.clone(),
            Path(("own".to_owned(), "s".to_owned())),
            Proto(q),
        )
    };
    let (status, _) = settings(wire::FlowSettings {
        mode: Some("sometimes".into()),
        ..Default::default()
    })
    .await
    .expect_err("mode");
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // An agent whose `flows` permission is `deny` may not delete it.
    let (agent_cap, agent_headers) = scoped("alice");
    let (status, _) = delete_flow(
        State(m.clone()),
        Extension(agent_cap),
        agent_headers,
        Path(("own".into(), "s".into())),
    )
    .await
    .expect_err("not alice's");
    assert_eq!(status, StatusCode::FORBIDDEN);

    let Proto(tested) = test_flow(
        State(m.clone()),
        Extension(cap.clone()),
        HeaderMap::new(),
        Path(("own".into(), "s".into())),
    )
    .await
    .expect("tested");
    assert!(tested.summary.expect("summary").valid);

    delete_flow(
        State(m.clone()),
        Extension(cap.clone()),
        headers.clone(),
        Path(("own".into(), "s".into())),
    )
    .await
    .expect("deleted");
    let gone = one_flow(
        State(m.clone()),
        Extension(cap.clone()),
        headers.clone(),
        Path(("own".to_owned(), "s".to_owned())),
        Query(FlowQuery::default()),
    )
    .await
    .expect_err("gone");
    assert_eq!(gone.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_check_in_a_project_loads_its_flows_and_runs_live_checks() {
    let m = app();
    let (cap, headers) = host();
    save_flow(
        State(m.clone()),
        Extension(cap.clone()),
        None,
        headers.clone(),
        Proto(flow_save("lib", "def one():\n    return 1\n", None)),
    )
    .await
    .expect("lib");
    let text = "load(\"lib.star\", \"one\")\n\ndef main():\n    worker.spawn(template=\"ghost\", task=\"t\")\n    return one()\n\nflow(name=\"C\", on=start(), main=main)\n";
    let q = wire::FlowCheckRequest {
        project: "own".into(),
        name: "c".into(),
        text: text.into(),
        test_text: None,
        run_tests: false,
    };
    let Proto(reply) = check_flow(
        State(m.clone()),
        Extension(cap.clone()),
        headers.clone(),
        Proto(q.clone()),
    )
    .await
    .expect("checked");
    let codes: Vec<&str> = reply.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes,
        vec!["start-without-key", "unknown-template"],
        "lib.star resolves: {:?}",
        reply.diagnostics
    );
    // A root request without the session header is the user's.
    let Proto(users) = check_flow(
        State(m.clone()),
        Extension(cap.clone()),
        HeaderMap::new(),
        Proto(q.clone()),
    )
    .await
    .expect("checked");
    assert_eq!(users.diagnostics, reply.diagnostics);
    // Outside a known project the check is pure: no project files to load.
    let mut q = q;
    q.project = "nowhere".into();
    let Proto(pure) = check_flow(State(m.clone()), Extension(cap), headers, Proto(q))
        .await
        .expect("checked");
    assert!(
        pure.diagnostics
            .iter()
            .any(|d| d.message.contains("lib.star")),
        "{:?}",
        pure.diagnostics
    );
    assert!(
        pure.diagnostics
            .iter()
            .all(|d| d.code != "unknown-template")
    );
}

fn wire_item(key: &str, checked: bool, input: &str) -> wire::DecisionItem {
    wire::DecisionItem {
        key: key.into(),
        label: format!("Row {key}"),
        description: format!("About {key}"),
        checked,
        input: input.into(),
    }
}

fn wire_row(key: &str, checked: bool, text: &str) -> wire::DecisionItemAnswer {
    wire::DecisionItemAnswer {
        key: key.into(),
        checked,
        text: text.into(),
    }
}

#[tokio::test]
async fn items_go_out_with_the_decision_and_come_back_with_every_row_answered() {
    let m = app();
    m.sessions.sync_from_config().await;
    let q = wire::DecisionAsk {
        items: vec![
            wire_item("logs", true, ""),
            wire_item("cache", false, "required"),
            wire_item("tmp", true, "none"),
        ],
        ..asking(OWN)
    };
    let Proto(asked) = ask(&m, scoped("alice"), q).await.unwrap();
    assert_eq!(
        asked.items[0],
        wire::DecisionItem {
            // An empty input is optional, as item() defaults it.
            input: "optional".into(),
            ..wire_item("logs", true, "")
        }
    );
    assert_eq!(asked.items[1].input, "required");
    assert_eq!(
        read(&m, scoped("alice"), &asked.id).await.unwrap().0.items,
        asked.items
    );

    let refused = |items: Vec<wire::DecisionItemAnswer>| {
        let m = m.clone();
        let id = asked.id.clone();
        async move {
            let q = wire::DecisionReply {
                choice: "land".into(),
                comment: String::new(),
                items,
            };
            status(reply(&m, &id, q).await)
        }
    };
    assert_eq!(
        refused(vec![wire_row("nope", true, "")]).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        refused(vec![
            wire_row("logs", true, ""),
            wire_row("logs", false, "")
        ])
        .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        refused(vec![wire_row("cache", true, "")]).await,
        StatusCode::BAD_REQUEST
    );

    let q = wire::DecisionReply {
        choice: "land".into(),
        comment: String::new(),
        items: vec![wire_row("cache", true, "build only")],
    };
    let Proto(answered) = reply(&m, &asked.id, q).await.unwrap();
    assert_eq!(
        answered.answer.unwrap().items,
        vec![
            wire_row("logs", true, ""),
            wire_row("cache", true, "build only"),
            wire_row("tmp", true, ""),
        ]
    );

    let bad_input = wire::DecisionAsk {
        items: vec![wire_item("a", true, "sometimes")],
        ..asking(OWN)
    };
    assert_eq!(
        status(ask(&m, scoped("alice"), bad_input).await),
        StatusCode::BAD_REQUEST
    );
}
