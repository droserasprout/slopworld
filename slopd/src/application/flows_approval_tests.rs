use super::super::tests::{
    FLOW, FLOW_2, OWN, app, caller, flow_dir, hash, refused, review, save, settings,
};
use super::*;
use crate::application::Application;
use crate::config::FlowApproval;
use crate::flows::access::Refusal;
use crate::flows::decisions::{Decision, Reply};
use std::sync::Arc;

fn turn(mode: FlowMode) -> SettingsChange {
    SettingsChange {
        mode: Some(mode),
        ..SettingsChange::default()
    }
}

/// Alice saves `m` and asks to turn it to `mode`; the open request.
async fn asked(app: &Application, mode: FlowMode) -> ApprovalRequestCfg {
    let alice = caller(app, "alice").await;
    save(app, &alice, "m", FLOW, None)
        .await
        .expect("alice's flow");
    let view = Flows::new(app)
        .set_settings(&alice, "own", "m", turn(mode))
        .await
        .expect("asks");
    assert_eq!(
        (view.settings.mode, view.settings.approval),
        (FlowMode::Off, FlowApproval::Pending),
        "the settings wait for the answer"
    );
    settings(app, "m")
        .await
        .and_then(|s| s.approval_request)
        .expect("a request")
}

async fn decision(app: &Application, id: &str) -> Decision {
    app.services
        .decisions
        .get(id)
        .await
        .expect("read")
        .expect("decision")
}

async fn answer(app: &Application, id: &str, choice: &str) {
    Inbox::new(app)
        .answer(
            id,
            Reply {
                choice: choice.into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await
        .expect("answered");
}

#[tokio::test]
async fn an_agent_turning_on_a_flow_needing_approval_asks_and_approval_applies_it() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    assert_eq!(
        (request.hash.clone(), request.mode),
        (review(&app, "m").await, FlowMode::On)
    );
    let question = decision(&app, &request.decision).await;
    assert_eq!(question.state, DecisionState::Open);
    assert_eq!(question.project, OWN);
    assert_eq!(question.title, "Turn on flow m?");
    assert!(question.body.contains(&request.hash), "{}", question.body);
    assert_eq!(
        question
            .choices
            .iter()
            .map(|choice| choice.key.as_str())
            .collect::<Vec<_>>(),
        vec![APPROVE, REJECT]
    );
    assert_eq!(
        question
            .about
            .iter()
            .map(|r| (r.kind, r.id.as_str(), r.label.as_str()))
            .collect::<Vec<_>>(),
        vec![(RefKind::Flow, format!("{OWN}/m").as_str(), "m")]
    );
    assert!(
        question
            .body
            .contains("its runs act with full permissions in the project"),
        "{}",
        question.body
    );
    assert!(matches!(question.asker, Actor::Agent { ref name, .. } if name == "alice"));

    // Asking again for the same version and mode keeps the question.
    let alice = caller(&app, "alice").await;
    let flows = Flows::new(&app);
    flows
        .set_settings(&alice, "own", "m", turn(FlowMode::On))
        .await
        .expect("asks again");
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        Some(request.clone())
    );

    // Unanswered: the tick waits.
    flows.maintain().await;
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        Some(request.clone())
    );

    answer(&app, &request.decision, APPROVE).await;
    flows.maintain().await;
    let settled = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (settled.mode, settled.approval, &settled.approval_request),
        (FlowMode::On, FlowApproval::Approved, &None)
    );
    // Settled once: the next tick changes nothing.
    flows.maintain().await;
    assert_eq!(settings(&app, "m").await, Some(settled));
}

#[tokio::test]
async fn a_rejected_or_withdrawn_request_clears_and_changes_nothing_else() {
    let app = app();
    let flows = Flows::new(&app);
    let request = asked(&app, FlowMode::DryRun).await;
    assert_eq!(
        decision(&app, &request.decision).await.title,
        "Dry-run flow m?"
    );
    answer(&app, &request.decision, REJECT).await;
    flows.maintain().await;
    let rejected = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (rejected.mode, rejected.approval, rejected.approval_request),
        (FlowMode::Off, FlowApproval::Pending, None)
    );

    // The agent takes its own question back.
    let alice = caller(&app, "alice").await;
    flows
        .set_settings(&alice, "own", "m", turn(FlowMode::On))
        .await
        .expect("asks");
    let request = settings(&app, "m")
        .await
        .and_then(|s| s.approval_request)
        .expect("a new request");
    Inbox::new(&app)
        .withdraw(&request.decision, alice.actor())
        .await
        .expect("withdrawn");
    flows.maintain().await;
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        None
    );
}

#[tokio::test]
async fn a_new_save_withdraws_the_open_request() {
    let app = app();
    let alice = caller(&app, "alice").await;
    let request = asked(&app, FlowMode::On).await;
    save(&app, &alice, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("alice edits");
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        None
    );

    // The user's save too: the question named the version before.
    Flows::new(&app)
        .set_settings(&alice, "own", "m", turn(FlowMode::On))
        .await
        .expect("asks");
    let request = settings(&app, "m")
        .await
        .and_then(|s| s.approval_request)
        .expect("a request");
    save(&app, &Caller::Host, "m", FLOW, Some(&hash(FLOW_2)))
        .await
        .expect("the user edits");
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
    // An answer that came too late approves nothing.
    assert!(matches!(
        Inbox::new(&app)
            .answer(
                &request.decision,
                Reply {
                    choice: APPROVE.into(),
                    comment: String::new(),
                    items: Vec::new(),
                },
            )
            .await,
        Err(DecisionError::Closed(_))
    ));
    assert_eq!(
        settings(&app, "m").await.map(|s| s.approval),
        Some(FlowApproval::Pending)
    );
}

#[tokio::test]
async fn an_edit_on_disk_withdraws_the_open_request_on_the_tick() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    std::fs::write(flow_dir(&app).join("m.star"), FLOW_2).expect("edit on disk");
    Flows::new(&app).maintain().await;
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
    let settled = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (settled.mode, settled.approval, settled.approval_request),
        (FlowMode::Off, FlowApproval::Pending, None)
    );
}

#[tokio::test]
async fn the_users_own_approval_settles_the_open_request() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    let approve = SettingsChange {
        mode: Some(FlowMode::On),
        approved: Some(true),
        approved_hash: Some(review(&app, "m").await),
    };
    let view = Flows::new(&app)
        .set_settings(&Caller::Host, "own", "m", approve)
        .await
        .expect("approved");
    assert_eq!(
        (view.settings.mode, view.settings.approval),
        (FlowMode::On, FlowApproval::Approved)
    );
    assert_eq!(view.settings.approval_request, None);
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
}

#[tokio::test]
async fn an_invalid_flow_asks_nobody() {
    let app = app();
    let alice = caller(&app, "alice").await;
    save(&app, &alice, "m", "flow(\n", None)
        .await
        .expect("saved with errors");
    let refusal = refused(
        Flows::new(&app)
            .set_settings(&alice, "own", "m", turn(FlowMode::On))
            .await,
    );
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        None
    );
}

#[tokio::test]
async fn an_agents_library_edit_never_runs_unapproved() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    let main = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"Main\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    save(&app, &Caller::Host, "main", main, None)
        .await
        .expect("main");
    flows
        .set_settings(&Caller::Host, "own", "main", turn(FlowMode::On))
        .await
        .expect("the user's flow, on");

    // Bob (`project`) rewrites the library the user's flow loads, then turns it back on.
    let bob = caller(&app, "bob").await;
    save(
        &app,
        &bob,
        "lib",
        "def one():\n    return 99\n",
        Some(&hash(lib)),
    )
    .await
    .expect("bob edits the library");
    let reviewing = settings(&app, "main").await.expect("settings");
    assert_eq!(
        (reviewing.mode, reviewing.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );
    let view = flows
        .set_settings(&bob, "own", "main", turn(FlowMode::On))
        .await
        .expect("asks");
    assert_eq!(
        (view.settings.mode, view.settings.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );
    assert!(flows.active().await.expect("active").is_empty());
    let request = settings(&app, "main")
        .await
        .and_then(|s| s.approval_request)
        .expect("the user is asked");
    assert_eq!(request.hash, review(&app, "main").await);

    // The user approves: the flow is on again.
    answer(&app, &request.decision, APPROVE).await;
    flows.maintain().await;
    let approved = settings(&app, "main").await.expect("settings");
    assert_eq!(
        (approved.mode, approved.approval),
        (FlowMode::On, FlowApproval::Approved)
    );
    // The answer covered the library too: the user's next save asks nothing again.
    let covered = settings(&app, "lib").await.expect("settings");
    assert_eq!(covered.approval, FlowApproval::Approved);
    let renamed = main.replace("name=\"Main\"", "name=\"Renamed\"");
    let view = save(&app, &Caller::Host, "main", &renamed, Some(&hash(main)))
        .await
        .expect("the user's save");
    assert_eq!(
        (view.settings.mode, view.settings.approval),
        (FlowMode::On, FlowApproval::Approved)
    );
}

/// The user answered Approve on a version that reaches a file that does not parse.
#[tokio::test]
async fn an_answer_approves_nothing_while_a_loaded_file_does_not_parse() {
    let app = app();
    let flows = Flows::new(&app);
    let bob = caller(&app, "bob").await;
    let main = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"Main\", on=start(), main=main)\n";
    for (name, text) in [
        ("lib", "def one():\n    return 1\n"),
        ("main", main),
        ("other", FLOW),
    ] {
        save(&app, &bob, name, text, None).await.expect(name);
    }
    let before = app.config_authority.snapshot().await.projects[0]
        .flows
        .clone();
    flows
        .set_settings(&bob, "own", "main", turn(FlowMode::On))
        .await
        .expect("asks");
    let request = settings(&app, "main")
        .await
        .and_then(|s| s.approval_request)
        .expect("a request");
    answer(&app, &request.decision, APPROVE).await;
    // The request names the broken version, so its hash alone does not refuse it.
    std::fs::write(flow_dir(&app).join("lib.star"), "def (:\n").expect("broken on disk");
    let broken = review(&app, "main").await;
    app.config_authority.write().await.projects[0]
        .flows
        .get_mut("main")
        .and_then(|s| s.approval_request.as_mut())
        .expect("a request")
        .hash = broken;

    let mut events = app.services.subscribe();
    flows.maintain().await;
    let now = app.config_authority.snapshot().await.projects[0]
        .flows
        .clone();
    assert_eq!(now, before, "the request is cleared and nothing approved");
    let notice = loop {
        let message = events.try_recv().expect("the user is told");
        if let crate::application::Event::Notification { notification } = message.event() {
            break notification.clone();
        }
    };
    assert_eq!(notice.title, "Flow main was not approved");
    assert!(
        notice.body.starts_with("`lib.star` cannot be parsed"),
        "{}",
        notice.body
    );
}

#[tokio::test]
async fn an_agent_asks_before_turning_on_the_users_flow() {
    let app = app();
    let flows = Flows::new(&app);
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("the user's flow");
    let bob = caller(&app, "bob").await;
    flows
        .set_settings(&bob, "own", "m", turn(FlowMode::DryRun))
        .await
        .expect("asks");
    let request = settings(&app, "m")
        .await
        .and_then(|s| s.approval_request)
        .expect("the user is asked");
    assert_eq!(
        (request.mode, settings(&app, "m").await.map(|s| s.mode)),
        (FlowMode::DryRun, Some(FlowMode::Off))
    );
    answer(&app, &request.decision, APPROVE).await;
    flows.maintain().await;
    assert_eq!(
        settings(&app, "m").await.map(|s| (s.mode, s.approval)),
        Some((FlowMode::DryRun, FlowApproval::Approved))
    );
}

#[tokio::test]
async fn an_agent_asks_to_turn_on_a_flow_written_on_disk() {
    let app = app();
    std::fs::create_dir_all(flow_dir(&app)).expect("flow dir");
    std::fs::write(flow_dir(&app).join("disk.star"), FLOW).expect("written outside");
    Flows::new(&app).maintain().await;
    assert_eq!(settings(&app, "disk").await, None, "no settings entry yet");

    let bob = caller(&app, "bob").await;
    let view = Flows::new(&app)
        .set_settings(&bob, "own", "disk", turn(FlowMode::On))
        .await
        .expect("asks");
    assert_eq!(view.settings.mode, FlowMode::Off);
    let settled = settings(&app, "disk").await.expect("an entry");
    assert_eq!(settled.approval, FlowApproval::NotRequired);
    let request = settled.approval_request.expect("the request");
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Open
    );
}

#[tokio::test]
async fn deleting_the_file_on_disk_withdraws_the_open_request_on_the_tick() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    std::fs::remove_file(flow_dir(&app).join("m.star")).expect("deleted on disk");
    Flows::new(&app).maintain().await;
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        None
    );
    assert!(
        !has_requests(&*app.config_authority.snapshot().await),
        "the tick has nothing left to settle"
    );
}

#[tokio::test]
async fn a_save_that_drops_a_deleted_flows_settings_withdraws_its_request() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    // Deleted on disk, and saved over before any tick settles it.
    std::fs::remove_file(flow_dir(&app).join("m.star")).expect("deleted on disk");
    save(&app, &Caller::Host, "other", FLOW_2, None)
        .await
        .expect("another flow saved");
    assert_eq!(
        settings(&app, "m").await,
        None,
        "the settings went with the file"
    );
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn
    );
}

#[tokio::test]
async fn a_loaded_file_edited_on_disk_withdraws_the_open_request_on_the_tick() {
    let app = app();
    let alice = caller(&app, "alice").await;
    let lib = "def one():\n    return 1\n";
    save(&app, &alice, "lib", lib, None).await.expect("lib");
    let flow = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"M\", on=start(), main=main)\n";
    save(&app, &alice, "m", flow, None)
        .await
        .expect("alice's flow");
    Flows::new(&app)
        .set_settings(&alice, "own", "m", turn(FlowMode::On))
        .await
        .expect("asks");
    let request = settings(&app, "m")
        .await
        .and_then(|s| s.approval_request)
        .expect("a request");
    std::fs::write(
        flow_dir(&app).join("lib.star"),
        "def one():\n    return 2\n",
    )
    .expect("edited on disk");
    Flows::new(&app).maintain().await;
    assert_eq!(
        decision(&app, &request.decision).await.state,
        DecisionState::Withdrawn,
        "the question showed other code"
    );
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        None
    );
}

#[tokio::test]
async fn an_approval_waits_for_a_check_that_ran_and_keeps_its_mode() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    answer(&app, &request.decision, APPROVE).await;
    // As after a restart on a busy host: nothing kept, and no free child.
    super::super::tests::children_unavailable(&app, true);
    let flows = Flows::new(&app);
    flows.maintain().await;
    let waiting = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (
            waiting.mode,
            waiting.approval,
            waiting.approval_request.as_ref()
        ),
        (FlowMode::Off, FlowApproval::Pending, Some(&request)),
        "no verdict: the request and its mode wait"
    );
    // A settings change answers "try again", never "invalid".
    let error = Flows::new(&app)
        .set_settings(&Caller::Host, "own", "m", turn(FlowMode::DryRun))
        .await
        .expect_err("unchecked");
    assert!(
        matches!(&error, super::super::FlowError::Unavailable(message) if message.contains("try again")),
        "{error:?}"
    );

    super::super::tests::children_unavailable(&app, false);
    flows.maintain().await;
    let settled = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (settled.mode, settled.approval, settled.approval_request),
        (FlowMode::On, FlowApproval::Approved, None)
    );
}

#[tokio::test]
async fn a_tick_with_only_open_requests_takes_no_exclusive_hold() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    // A shared request is under way: an exclusive hold would wait for it to end.
    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let shared = tokio::spawn({
        let sessions = app.sessions.clone();
        let (reached, release) = (reached.clone(), release.clone());
        async move {
            sessions
                .session_read_operation(async {
                    reached.notify_one();
                    release.notified().await;
                })
                .await;
        }
    });
    reached.notified().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        Flows::new(&app).maintain(),
    )
    .await
    .expect("the tick passes a shared request: nothing settled, no exclusive hold");
    assert_eq!(
        settings(&app, "m").await.and_then(|s| s.approval_request),
        Some(request.clone()),
        "the open request waits"
    );
    release.notify_one();
    shared.await.expect("joined");

    // Once answered, the tick settles it.
    answer(&app, &request.decision, APPROVE).await;
    Flows::new(&app).maintain().await;
    assert_eq!(
        settings(&app, "m")
            .await
            .map(|s| (s.mode, s.approval_request)),
        Some((FlowMode::On, None))
    );
}

#[tokio::test]
async fn an_overfull_project_holds_back_only_its_own_requests() {
    let app = app();
    let request = asked(&app, FlowMode::On).await;
    // The first project's request; the second has one of its own.
    let mut theirs = super::super::tests::save_request("o", FLOW, None);
    theirs.project = "other".into();
    let flows = Flows::new(&app);
    flows
        .save(&Caller::Host, theirs)
        .await
        .expect("other's flow");
    let config = flows.config().await;
    let other = crate::application::flows::find_project(&config, "other").expect("project");
    let hash = flows
        .files()
        .read(&other.id)
        .await
        .expect("files")
        .review_hash("o", FLOW);
    let super::super::Caller::Agent(alice) = caller(&app, "alice").await else {
        panic!("alice is an agent");
    };
    flows
        .ask_approval(&alice, other, "o", &other.flows["o"], &hash, FlowMode::On)
        .await
        .expect("asked");
    let mode = async || {
        let config = flows.config().await;
        let other = crate::application::flows::find_project(&config, "other").expect("project");
        (
            other.flows["o"].mode,
            other.flows["o"].approval_request.clone(),
        )
    };
    let asked = mode().await.1.expect("a request");
    answer(&app, &asked.decision, "approve").await;
    answer(&app, &request.decision, "approve").await;

    super::super::tests::fill_on_disk(&app, 0, crate::application::flows::MAX_FILES);
    flows.maintain().await;
    assert_eq!(
        mode().await,
        (FlowMode::On, None),
        "the other project's settles"
    );
    let own = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (own.mode, own.approval_request),
        (FlowMode::Off, Some(request))
    );
}
