use super::*;
use crate::config::{ProjectCfg, ProjectScope, SessionCfg};
use crate::flows::access::Refusal;
use crate::flows::api::decl::LimitsSpec;
use crate::flows::engine::host::Grant;
use crate::flows::engine::runs::{Created, Finish, NewRun, create_run, finish_run, new_run_id};
use crate::flows::events::Actor;
use crate::flows::store::RunTrigger;

pub(super) const OWN: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";
const ALICE: &str = "aaaaaaaaaaaaaaaa";
const BOB: &str = "bbbbbbbbbbbbbbbb";

pub(super) const FLOW: &str =
    "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n";
pub(super) const FLOW_2: &str =
    "def main():\n    return 2\n\nflow(name=\"M\", on=start(), main=main)\n";
const TESTS: &str =
    "def test_returns():\n    r = run_flow(inputs={}, script=[])\n    assert_eq(r.value, 1)\n";

pub(super) fn app() -> Application {
    app_with(|_| {})
}

pub(super) fn app_with(edit: impl FnOnce(&mut Config)) -> Application {
    let agent = |name: &str, state: &str, flows| SessionCfg {
        name: name.into(),
        project: "own".into(),
        state_id: state.into(),
        permissions: crate::config::AgentPermissions {
            flows,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut config = Config {
        projects: vec![
            ProjectCfg::at("own", "/tmp").with_id(OWN),
            ProjectCfg::at("other", "/tmp").with_id(OTHER),
        ],
        sessions: vec![
            agent("alice", ALICE, ProjectScope::Project),
            agent("bob", BOB, ProjectScope::Project),
            agent("dan", "dddddddddddddddd", ProjectScope::Deny),
        ],
        ..Default::default()
    };
    edit(&mut config);
    crate::application::test_application(config)
}

pub(super) async fn caller(app: &Application, name: &str) -> Caller {
    Flows::new(app).caller(name).await.expect("caller")
}

pub(super) fn save_request(name: &str, text: &str, base: Option<&str>) -> SaveRequest {
    SaveRequest {
        project: "own".into(),
        name: name.into(),
        text: text.into(),
        test_text: None,
        base_hash: base.map(str::to_owned),
        base_tests_hash: None,
    }
}

pub(super) async fn save(
    app: &Application,
    who: &Caller,
    name: &str,
    text: &str,
    base: Option<&str>,
) -> Result<FlowView> {
    Flows::new(app)
        .save(who, save_request(name, text, base))
        .await
}

pub(super) fn flow_dir(app: &Application) -> std::path::PathBuf {
    app.workspace
        .configuration
        .records
        .binding
        .config
        .join("flows")
        .join(OWN)
}

pub(super) async fn settings(app: &Application, name: &str) -> Option<FlowSettingsCfg> {
    app.config_authority
        .snapshot()
        .await
        .projects
        .iter()
        .find(|p| p.id == OWN)
        .and_then(|p| p.flows.get(name).cloned())
}

/// The grant a run started now would act with: the saved flow's snapshot's.
async fn entry_grant(app: &Application, flow: &str) -> Result<Grant, Gone> {
    Flows::new(app)
        .saved(OWN, flow)
        .await
        .expect("read")
        .expect("exists")
        .grant
}

pub(super) fn refused(result: Result<impl std::fmt::Debug>) -> Refusal {
    match result {
        Err(FlowError::Refused(refusal)) => refusal,
        other => panic!("expected a refusal: {other:?}"),
    }
}

pub(super) fn hash(text: &str) -> String {
    sha256_hex(text)
}

/// The saved flow's review hash: what an approval names.
pub(super) async fn review(app: &Application, name: &str) -> String {
    Flows::new(app)
        .read(&Caller::Host, OWN, name, None)
        .await
        .expect("read")
        .review_hash
}

#[tokio::test]
async fn saving_creates_once_and_replaces_only_the_version_it_read() {
    let app = app();
    let host = Caller::Host;
    let view = save(&app, &host, "m", FLOW, None).await.expect("created");
    assert_eq!(view.project, OWN);
    assert_eq!(view.report.summary.hash, hash(FLOW));
    assert!(view.report.summary.valid, "{:?}", view.report.diagnostics);
    assert_eq!(
        std::fs::read_to_string(flow_dir(&app).join("m.star")).unwrap(),
        FLOW
    );

    let again = refused(save(&app, &host, "m", FLOW_2, None).await);
    assert!(matches!(again, Refusal::Conflict(_)), "{again:?}");
    let stale = refused(save(&app, &host, "m", FLOW_2, Some(&hash("old"))).await);
    assert!(matches!(stale, Refusal::Conflict(_)), "{stale:?}");
    let gone = refused(save(&app, &host, "nope", FLOW_2, Some(&hash(FLOW))).await);
    assert!(matches!(gone, Refusal::Conflict(_)), "{gone:?}");

    let replaced = save(&app, &host, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("replaced");
    assert_eq!(replaced.text, FLOW_2);
    // The project took its name or ID.
    let by_id = Flows::new(&app)
        .read(&host, OWN, "m", None)
        .await
        .expect("read by id");
    assert_eq!(by_id.text, FLOW_2);
}

#[tokio::test]
async fn tests_are_kept_replaced_or_deleted_with_a_save() {
    let app = app();
    let host = Caller::Host;
    let flows = Flows::new(&app);
    let mut request = save_request("m", FLOW, None);
    request.test_text = Some(TESTS.into());
    let view = flows.save(&host, request).await.expect("created");
    assert_eq!(view.test_text, TESTS);
    assert_eq!(view.report.tests.len(), 1);
    assert!(view.report.tests[0].passed, "{:?}", view.report.tests);

    // Without test_text the tests stay; the replaced flow now fails them.
    let view = save(&app, &host, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("kept");
    assert_eq!(view.test_text, TESTS);
    assert!(!view.report.tests[0].passed);
    assert!(!view.report.summary.valid, "a failing test blocks enabling");

    assert_eq!(view.tests_hash, hash(TESTS));

    let mut request = save_request("m", FLOW_2, Some(&hash(FLOW_2)));
    request.test_text = Some(String::new());
    request.base_tests_hash = Some(hash(TESTS));
    let view = flows.save(&host, request).await.expect("deleted tests");
    assert_eq!(view.test_text, "");
    assert_eq!(view.tests_hash, "", "no tests: the empty revision");
    assert!(!flow_dir(&app).join("m_test.star").exists());
    assert!(view.report.summary.valid);
}

#[tokio::test]
async fn a_stale_tests_only_save_is_refused() {
    let app = app();
    let host = Caller::Host;
    let flows = Flows::new(&app);
    let mut request = save_request("m", FLOW, None);
    request.test_text = Some(TESTS.into());
    let read = flows.save(&host, request).await.expect("created");
    let tests_base = read.tests_hash.clone();

    // Two editors change only the tests from the same read: the second is refused.
    let mut first = save_request("m", FLOW, Some(&hash(FLOW)));
    first.test_text = Some(format!("{TESTS}# first\n"));
    first.base_tests_hash = Some(tests_base.clone());
    flows.save(&host, first).await.expect("first editor");
    let mut second = save_request("m", FLOW, Some(&hash(FLOW)));
    second.test_text = Some(format!("{TESTS}# second\n"));
    second.base_tests_hash = Some(tests_base);
    let refusal = refused(flows.save(&host, second.clone()).await);
    assert!(
        matches!(&refusal, Refusal::Conflict(message) if message.contains("tests")),
        "{refusal:?}"
    );
    // Without base_tests_hash replacing tests is refused too.
    second.base_tests_hash = None;
    assert!(matches!(
        refused(flows.save(&host, second).await),
        Refusal::Conflict(_)
    ));
    let saved = flows.read(&host, "own", "m", None).await.expect("read");
    assert_eq!(saved.test_text, format!("{TESTS}# first\n"));

    // A flow without tests is replaced against the empty revision.
    save(&app, &host, "n", FLOW, None).await.expect("created");
    let mut tests = save_request("n", FLOW, Some(&hash(FLOW)));
    tests.test_text = Some(TESTS.into());
    tests.base_tests_hash = Some(String::new());
    let view = flows.save(&host, tests).await.expect("tests added");
    assert_eq!(view.tests_hash, hash(TESTS));
}

#[tokio::test]
async fn new_flows_start_off_and_an_agents_save_resets_approval() {
    let app = app();
    let alice = caller(&app, "alice").await;
    let flows = Flows::new(&app);
    let view = save(&app, &alice, "m", FLOW, None)
        .await
        .expect("alice creates");
    assert_eq!(view.settings.mode, FlowMode::Off);
    assert_eq!(view.settings.approval, FlowApproval::Pending);

    // Agents never turn on a flow that needs approval (they ask: `approval`), nor approve.
    let on = SettingsChange {
        mode: Some(FlowMode::On),
        ..SettingsChange::default()
    };
    let asked = flows
        .set_settings(&alice, "own", "m", on.clone())
        .await
        .expect("asks");
    assert_eq!(
        (asked.settings.mode, asked.settings.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );
    let approve = |hash: &str| SettingsChange {
        mode: Some(FlowMode::On),
        approved: Some(true),
        approved_hash: Some(hash.to_owned()),
    };
    assert!(matches!(
        refused(
            flows
                .set_settings(&alice, "own", "m", approve(&hash(FLOW)))
                .await
        ),
        Refusal::Forbidden(_)
    ));
    assert!(matches!(
        refused(
            flows
                .set_settings(&Caller::Host, "own", "m", approve(&hash("other")))
                .await
        ),
        Refusal::Conflict(_)
    ));
    let approved = flows
        .set_settings(&Caller::Host, "own", "m", approve(&review(&app, "m").await))
        .await
        .expect("the user approves");
    assert_eq!(
        (approved.settings.mode, approved.settings.approval),
        (FlowMode::On, FlowApproval::Approved)
    );

    // The user's save keeps the approval; the agent's resets it and turns the flow off.
    save(&app, &Caller::Host, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("user edit");
    assert_eq!(
        settings(&app, "m").await.map(|s| s.approval),
        Some(FlowApproval::Approved)
    );
    let view = save(&app, &alice, "m", FLOW, Some(&hash(FLOW_2)))
        .await
        .expect("agent edit");
    assert_eq!(
        (view.settings.mode, view.settings.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );
}

#[tokio::test]
async fn an_agents_save_of_a_loaded_file_resets_its_loaders() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    let user_flow = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"U\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    let view = save(&app, &Caller::Host, "uses", user_flow, None)
        .await
        .expect("uses");
    assert!(view.report.summary.valid, "{:?}", view.report.diagnostics);
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "uses",
            SettingsChange {
                mode: Some(FlowMode::On),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("on");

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
    let uses = settings(&app, "uses").await.expect("settings");
    assert_eq!(
        uses.mode,
        FlowMode::Off,
        "the user's flow would run bob's code"
    );
    assert_eq!(uses.approval, FlowApproval::Pending);
}

#[tokio::test]
async fn an_agents_save_below_a_deleted_library_resets_the_flows_above_it() {
    let app = app();
    let flows = Flows::new(&app);
    let deep = "def one():\n    return 1\n";
    let middle = "load(\"deep.star\", _one = \"one\")\n\ndef two():\n    return _one() + 1\n";
    let top = "load(\"middle.star\", \"two\")\n\ndef main():\n    return two()\n\nflow(name=\"T\", on=start(), main=main)\n";
    for (name, text) in [("deep", deep), ("middle", middle), ("top", top)] {
        save(&app, &Caller::Host, name, text, None)
            .await
            .expect(name);
    }
    let on = SettingsChange {
        mode: Some(FlowMode::On),
        ..SettingsChange::default()
    };
    flows
        .set_settings(&Caller::Host, "own", "top", on)
        .await
        .expect("on");

    let bob = caller(&app, "bob").await;
    flows.delete(&bob, "own", "middle").await.expect("deletes");
    let changed = "def one():\n    return 99\n";
    save(&app, &bob, "deep", changed, Some(&hash(deep)))
        .await
        .expect("bob edits the library below");
    save(&app, &Caller::Host, "middle", middle, None)
        .await
        .expect("the user restores the library");
    let top = settings(&app, "top").await.expect("settings");
    assert_eq!(
        (top.mode, top.approval),
        (FlowMode::Off, FlowApproval::Pending),
        "the user's flow would run bob's code"
    );
}

#[tokio::test]
async fn an_agents_library_edit_marks_a_disk_written_loader_for_review() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    // The user writes a flow that loads the library outside the daemon: no settings entry.
    let user_flow = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"U\", on=start(), main=main)\n";
    std::fs::write(flow_dir(&app).join("uses.star"), user_flow).expect("written on disk");
    flows.maintain().await;
    assert_eq!(settings(&app, "uses").await, None);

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
    let marked = settings(&app, "uses").await.expect("an entry now");
    assert_eq!(
        (marked.mode, marked.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );
    // The user's turn-on asks for the approval first.
    let refusal = refused(
        flows
            .set_settings(
                &Caller::Host,
                "own",
                "uses",
                SettingsChange {
                    mode: Some(FlowMode::On),
                    ..SettingsChange::default()
                },
            )
            .await,
    );
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");
}

#[tokio::test]
async fn the_users_save_of_a_loader_keeps_it_awaiting_review() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    let deliver = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"D\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    save(&app, &Caller::Host, "deliver", deliver, None)
        .await
        .expect("deliver");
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

    // The user fixes a typo in deliver.star: lib.star is still bob's, unreviewed.
    let fixed = deliver.replace("name=\"D\"", "name=\"Deliver\"");
    let view = save(&app, &Caller::Host, "deliver", &fixed, Some(&hash(deliver)))
        .await
        .expect("the user's save");
    assert_eq!(view.settings.approval, FlowApproval::Pending);
    let reviewed = review(&app, "deliver").await;
    let on = |approved: Option<bool>| SettingsChange {
        mode: Some(FlowMode::On),
        approved,
        approved_hash: approved.map(|_| reviewed.clone()),
    };
    let refusal = refused(
        flows
            .set_settings(&Caller::Host, "own", "deliver", on(None))
            .await,
    );
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");
    // Only the approval clears it.
    let approved = flows
        .set_settings(&Caller::Host, "own", "deliver", on(Some(true)))
        .await
        .expect("approved");
    assert_eq!(approved.settings.mode, FlowMode::On);
    assert_eq!(approved.settings.approval, FlowApproval::Approved);
}

/// An agent wrote a library nothing loads yet; the user's own save adds the load.
#[tokio::test]
async fn the_users_load_of_an_unapproved_library_awaits_approval() {
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    let state = async |name: &str| {
        let settings = settings(&app, name).await.expect("settings");
        (settings.mode, settings.approval)
    };
    let turn_on = |approved_hash: Option<String>| SettingsChange {
        mode: Some(FlowMode::On),
        approved: approved_hash.as_ref().map(|_| true),
        approved_hash,
    };
    let held = (FlowMode::Off, FlowApproval::Pending);
    let approved = (FlowMode::On, FlowApproval::Approved);

    // `deliver` is the user's and On, through `middle`.
    let middle = "def two():\n    return 2\n";
    let deliver = "load(\"middle.star\", \"two\")\n\ndef main():\n    return two()\n\nflow(name=\"D\", on=start(), main=main)\n";
    for (name, text) in [("middle", middle), ("deliver", deliver)] {
        save(&app, &host, name, text, None).await.expect(name);
    }
    flows
        .set_settings(&host, "own", "deliver", turn_on(None))
        .await
        .expect("on");
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "lib", "def one():\n    return 1\n", None)
        .await
        .expect("bob's library");
    assert_eq!(
        state("deliver").await,
        (FlowMode::On, FlowApproval::NotRequired)
    );

    // A new flow of the user's that loads it does not turn on without an approval.
    let fresh = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"F\", on=start(), main=main)\n";
    save(&app, &host, "fresh", fresh, None)
        .await
        .expect("fresh");
    assert_eq!(state("fresh").await, held);
    let refusal = refused(
        flows
            .set_settings(&host, "own", "fresh", turn_on(None))
            .await,
    );
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");

    // Nor does a running one stay on, when the load is added below it.
    let through = "load(\"lib.star\", _one = \"one\")\n\ndef two():\n    return _one() + 1\n";
    save(&app, &host, "middle", through, Some(&hash(middle)))
        .await
        .expect("the user loads the library");
    assert_eq!(state("middle").await, held);
    assert_eq!(state("deliver").await, held);

    // The approval covers the files `deliver` loads: its later saves ask nothing again.
    let reviewed = review(&app, "deliver").await;
    flows
        .set_settings(&host, "own", "deliver", turn_on(Some(reviewed)))
        .await
        .expect("approved");
    assert_eq!(state("lib").await.1, FlowApproval::Approved);
    assert_eq!(state("middle").await.1, FlowApproval::Approved);
    let renamed = deliver.replace("name=\"D\"", "name=\"Deliver\"");
    save(&app, &host, "deliver", &renamed, Some(&hash(deliver)))
        .await
        .expect("the user's save");
    assert_eq!(state("deliver").await, approved);
    // `fresh` was not part of it.
    assert_eq!(state("fresh").await, held);
}

/// The load reached the flow without a save: its file was written outside the daemon.
#[tokio::test]
async fn a_disk_written_load_of_an_unapproved_library_does_not_turn_on() {
    let app = app();
    let flows = Flows::new(&app);
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "lib", "def one():\n    return 1\n", None)
        .await
        .expect("bob's library");
    let uses = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"U\", on=start(), main=main)\n";
    std::fs::write(flow_dir(&app).join("uses.star"), uses).expect("written on disk");
    flows.maintain().await;
    let on = SettingsChange {
        mode: Some(FlowMode::On),
        ..SettingsChange::default()
    };
    let refusal = refused(flows.set_settings(&Caller::Host, "own", "uses", on).await);
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");
}

/// The flow was already On when its file was edited on disk to load the library, and no save
/// or settings change has read it since.
#[tokio::test]
async fn a_running_flow_edited_on_disk_to_load_an_unapproved_library_stops_starting() {
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    save(&app, &host, "m", FLOW, None).await.expect("saved");
    let on = SettingsChange {
        mode: Some(FlowMode::On),
        ..SettingsChange::default()
    };
    flows.set_settings(&host, "own", "m", on).await.expect("on");
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "lib", "def one():\n    return 1\n", None)
        .await
        .expect("bob's library");
    let names = async || -> Vec<String> {
        let active = flows.active().await.expect("active");
        active.into_iter().map(|flow| flow.name).collect()
    };
    assert_eq!(names().await, ["m"]);

    // Through `middle`, so only the transitive load reaches bob's code.
    let middle = "load(\"lib.star\", _one = \"one\")\n\ndef two():\n    return _one() + 1\n";
    let uses = "load(\"middle.star\", \"two\")\n\ndef main():\n    return two()\n\nflow(name=\"M\", on=start(), main=main)\n";
    for (file, text) in [("middle.star", middle), ("m.star", uses)] {
        std::fs::write(flow_dir(&app).join(file), text).expect("written on disk");
    }
    flows.maintain().await;
    let stored = settings(&app, "m").await.expect("settings");
    assert_eq!(
        (stored.mode, stored.approval),
        (FlowMode::On, FlowApproval::NotRequired),
        "nothing marked it"
    );
    let entry = flows.saved(OWN, "m").await.expect("read").expect("exists");
    assert!(entry.valid);
    assert!(entry.approval_pending, "every start waits for approval");
    assert!(names().await.is_empty());
    let view = flows.read(&host, "own", "m", None).await.expect("view");
    assert_eq!(view.settings.approval, FlowApproval::Pending);

    // Approving the version that loads it lets it start again.
    let approve = SettingsChange {
        approved: Some(true),
        approved_hash: Some(view.review_hash),
        ..SettingsChange::default()
    };
    flows
        .set_settings(&host, "own", "m", approve)
        .await
        .expect("approved");
    let entry = flows.saved(OWN, "m").await.expect("read").expect("exists");
    assert!(!entry.approval_pending);
    assert_eq!(names().await, ["m"]);
}

#[tokio::test]
async fn an_agents_save_resets_a_loader_that_does_not_parse() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    let deliver = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"D\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    save(&app, &Caller::Host, "deliver", deliver, None)
        .await
        .expect("deliver");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "deliver",
            SettingsChange {
                mode: Some(FlowMode::On),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("on");
    // The user's edit on disk leaves deliver.star unparsable for a while.
    std::fs::write(flow_dir(&app).join("deliver.star"), "def (:\n").expect("broken");
    flows.maintain().await;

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
    let marked = settings(&app, "deliver").await.expect("settings");
    assert_eq!(
        (marked.mode, marked.approval),
        (FlowMode::Off, FlowApproval::Pending),
        "its loads are unknown: it is reset like any loader"
    );

    // The user's fix on disk keeps it awaiting review.
    std::fs::write(flow_dir(&app).join("deliver.star"), deliver).expect("fixed");
    flows.maintain().await;
    assert_eq!(
        settings(&app, "deliver")
            .await
            .map(|s| (s.mode, s.approval)),
        Some((FlowMode::Off, FlowApproval::Pending))
    );
}

/// A file that does not parse may load anything, which holds the flow; its approval must not
/// approve the guess.
#[tokio::test]
async fn an_approval_is_refused_while_a_file_the_flow_reaches_does_not_parse() {
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    let approve = async |name: &str| {
        let approve = SettingsChange {
            approved: Some(true),
            approved_hash: Some(review(&app, name).await),
            ..SettingsChange::default()
        };
        flows.set_settings(&host, "own", name, approve).await
    };
    let uses = "load(\"middle.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"U\", on=start(), main=main)\n";
    let middle = "load(\"lib.star\", _one = \"one\")\n\ndef one():\n    return _one()\n";
    let library = "def one():\n    return 1\n";
    for (name, text) in [
        ("lib", library),
        ("middle", middle),
        ("m", FLOW),
        ("uses", uses),
    ] {
        save(&app, &host, name, text, None).await.expect(name);
    }
    for name in ["m", "uses"] {
        let on = SettingsChange {
            mode: Some(FlowMode::On),
            ..SettingsChange::default()
        };
        flows
            .set_settings(&host, "own", name, on)
            .await
            .expect("on");
        approve(name).await.expect("approved");
    }
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "other", FLOW_2, None)
        .await
        .expect("bob's flow, which nothing loads");
    let before = app.config_authority.snapshot().await.projects[0]
        .flows
        .clone();
    assert_eq!(before["other"].approval, FlowApproval::Pending);

    // `m` is broken itself, `uses` two loads down.
    for (flow, file, text) in [("m", "m.star", FLOW), ("uses", "lib.star", library)] {
        std::fs::write(flow_dir(&app).join(file), "def (:\n").expect("broken on disk");
        flows.maintain().await;
        let refusal = refused(approve(flow).await);
        assert!(
            matches!(&refusal, Refusal::Conflict(message) if message.starts_with(&format!("`{file}` cannot be parsed"))),
            "{refusal:?}"
        );
        let now = app.config_authority.snapshot().await.projects[0]
            .flows
            .clone();
        assert_eq!(now, before, "{flow}: nothing was approved");
        std::fs::write(flow_dir(&app).join(file), text).expect("fixed on disk");
        flows.maintain().await;
        approve(flow).await.expect("approved once fixed");
        let now = app.config_authority.snapshot().await.projects[0]
            .flows
            .clone();
        assert_eq!(now, before, "{flow}: `other` is not part of it");
    }
}

/// A library declares no flow, so its check calls it invalid; it parses all the same.
#[tokio::test]
async fn a_library_is_approved_alone_and_through_the_flows_that_load_it() {
    let app = app();
    let flows = Flows::new(&app);
    let approve = async |name: &str| {
        let approve = SettingsChange {
            approved: Some(true),
            approved_hash: Some(review(&app, name).await),
            ..SettingsChange::default()
        };
        flows
            .set_settings(&Caller::Host, "own", name, approve)
            .await
            .expect("approved")
    };
    let state = async |name: &str| settings(&app, name).await.expect("settings").approval;
    let bob = caller(&app, "bob").await;
    let uses = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"U\", on=start(), main=main)\n";
    let first = "def one():\n    return 1\n";
    save(&app, &bob, "lib", first, None).await.expect("lib");
    save(&app, &bob, "uses", uses, None).await.expect("uses");
    let view = approve("lib").await;
    assert!(!view.report.summary.valid, "it declares no flow");
    assert_eq!(view.settings.approval, FlowApproval::Approved);
    assert_eq!(state("uses").await, FlowApproval::Pending);

    let second = "def one():\n    return 2\n";
    save(&app, &bob, "lib", second, Some(&hash(first)))
        .await
        .expect("bob edits it");
    assert_eq!(state("lib").await, FlowApproval::Pending);
    let view = approve("uses").await;
    assert_eq!(view.settings.approval, FlowApproval::Approved);
    assert_eq!(state("lib").await, FlowApproval::Approved);
}

#[tokio::test]
async fn an_approval_names_the_loaded_files_as_the_user_reviewed_them() {
    let app = app();
    let flows = Flows::new(&app);
    let lib = "def one():\n    return 1\n";
    let deliver = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"D\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "lib", lib, None)
        .await
        .expect("lib");
    save(&app, &Caller::Host, "deliver", deliver, None)
        .await
        .expect("deliver");
    let bob = caller(&app, "bob").await;
    let lib_2 = "def one():\n    return 2\n";
    save(&app, &bob, "lib", lib_2, Some(&hash(lib)))
        .await
        .expect("bob's lib v2");

    // The user reads deliver and the lib v2 it loads...
    let read = flows
        .read(&Caller::Host, OWN, "deliver", None)
        .await
        .expect("read");
    assert_eq!(read.settings.approval, FlowApproval::Pending);
    let approve = |hash: &str| SettingsChange {
        mode: Some(FlowMode::On),
        approved: Some(true),
        approved_hash: Some(hash.to_owned()),
    };
    // (the entry's own hash never approves: an approval covers what it loads)
    let entry_only = refused(
        flows
            .set_settings(&Caller::Host, "own", "deliver", approve(&hash(deliver)))
            .await,
    );
    assert!(matches!(entry_only, Refusal::Conflict(_)), "{entry_only:?}");
    // ...and bob saves lib v3 before the approval arrives.
    save(
        &app,
        &bob,
        "lib",
        "def one():\n    return 3\n",
        Some(&hash(lib_2)),
    )
    .await
    .expect("bob's lib v3");
    let late = refused(
        flows
            .set_settings(&Caller::Host, "own", "deliver", approve(&read.review_hash))
            .await,
    );
    assert!(matches!(late, Refusal::Conflict(_)), "{late:?}");
    let unchanged = settings(&app, "deliver").await.expect("settings");
    assert_eq!(
        (unchanged.mode, unchanged.approval),
        (FlowMode::Off, FlowApproval::Pending)
    );

    // Approving what is saved now works.
    let approved = flows
        .set_settings(
            &Caller::Host,
            "own",
            "deliver",
            approve(&review(&app, "deliver").await),
        )
        .await
        .expect("approved");
    assert_eq!(
        (approved.settings.mode, approved.settings.approval),
        (FlowMode::On, FlowApproval::Approved)
    );
}

#[tokio::test]
async fn agents_reach_flows_by_their_permission() {
    let app = app();
    let flows = Flows::new(&app);
    save(&app, &Caller::Host, "users", FLOW, None)
        .await
        .expect("user flow");
    let (bob, dan) = (caller(&app, "bob").await, caller(&app, "dan").await);

    // deny: nothing.
    assert!(flows.list(&dan, None).await.expect("list").is_empty());
    assert!(matches!(
        refused(flows.read(&dan, "own", "users", None).await),
        Refusal::Forbidden(_)
    ));
    assert!(matches!(
        refused(save(&app, &dan, "mine", FLOW, None).await),
        Refusal::Forbidden(_)
    ));

    // project: reads, changes and deletes every flow of its project.
    assert_eq!(flows.list(&bob, None).await.expect("list").len(), 1);
    flows.read(&bob, "own", "users", None).await.expect("reads");
    let view = save(&app, &bob, "users", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("bob edits");
    assert_eq!(view.settings.approval, FlowApproval::Pending);
    save(&app, &bob, "mine", FLOW, None).await.expect("creates");
    flows.delete(&bob, "own", "mine").await.expect("deletes");

    // Never another project's.
    let mut elsewhere = save_request("x", FLOW, None);
    elsewhere.project = "other".into();
    assert!(matches!(
        refused(flows.save(&bob, elsewhere).await),
        Refusal::Forbidden(_)
    ));
    assert!(
        flows
            .list(&bob, Some("other"))
            .await
            .expect("list")
            .is_empty()
    );
    assert!(
        flows
            .list(&bob, Some("nowhere"))
            .await
            .expect("list")
            .is_empty()
    );
    assert_eq!(
        flows
            .list(&Caller::Host, Some(OWN))
            .await
            .expect("list")
            .len(),
        1
    );
}

#[tokio::test]
async fn invalid_flows_do_not_turn_on() {
    let app = app();
    save(&app, &Caller::Host, "bad", "def main(:\n", None)
        .await
        .expect("saving never refuses");
    let refusal = refused(
        Flows::new(&app)
            .set_settings(
                &Caller::Host,
                "own",
                "bad",
                SettingsChange {
                    mode: Some(FlowMode::DryRun),
                    ..SettingsChange::default()
                },
            )
            .await,
    );
    assert!(matches!(refusal, Refusal::Conflict(_)), "{refusal:?}");
}

async fn start_run(app: &Application, flow: &str) -> String {
    start_run_with(app, flow, BTreeMap::new()).await
}

/// A live run of `flow` pinning `FLOW` as its entry and `loads` ({path: hash}).
async fn start_run_with(app: &Application, flow: &str, loads: BTreeMap<String, String>) -> String {
    let files = Flows::new(app).files();
    let entry = files
        .keep_source(OWN, &flow_file(flow), FLOW)
        .await
        .expect("source");
    start_run_at(app, flow, entry, loads).await
}

/// A live run of `flow` pinning kept sources: `entry` by hash, `loads` ({path: hash}).
async fn start_run_at(
    app: &Application,
    flow: &str,
    entry: String,
    loads: BTreeMap<String, String>,
) -> String {
    let id = new_run_id();
    let run = NewRun {
        id: id.clone(),
        project: OWN.into(),
        flow: flow.into(),
        entry,
        loads,
        inputs: serde_json::json!({}),
        trigger: RunTrigger::Start { by: Actor::Host },
        key: None,
        subject: None,
        mode: FlowMode::On,
        parent: None,
        depth: 1,
        now_ms: crate::clock::unix_ms(),
    };
    let path = app.services.flows.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let mut db = crate::flows::store::open(&path)?;
        create_run(&mut db, &run)
    })
    .await
    .unwrap()
    .map(|created| assert!(matches!(created, Created::Run), "{created:?}"))
    .expect("run");
    id
}

#[tokio::test]
async fn deleting_is_refused_while_runs_are_live() {
    let app = app();
    let flows = Flows::new(&app);
    let mut request = save_request("m", FLOW, None);
    request.test_text = Some(TESTS.into());
    flows.save(&Caller::Host, request).await.expect("saved");
    let run = start_run(&app, "m").await;
    let summary = flows
        .read(&Caller::Host, "own", "m", None)
        .await
        .expect("read");
    assert_eq!(summary.live.live, 1);

    let refusal = refused(flows.delete(&Caller::Host, "own", "m").await);
    assert!(
        matches!(&refusal, Refusal::Conflict(message) if message.contains(&run)),
        "{refusal:?}"
    );
    let path = app.services.flows.db_path.clone();
    let ended = run.clone();
    tokio::task::spawn_blocking(move || {
        let mut db = crate::flows::store::open(&path)?;
        finish_run(
            &mut db,
            &ended,
            &Finish::Cancelled("test".into()),
            crate::flows::engine::runs::Settle::Outside,
            crate::clock::unix_ms(),
        )
    })
    .await
    .unwrap()
    .expect("finished");

    flows
        .delete(&Caller::Host, "own", "m")
        .await
        .expect("deleted");
    assert!(!flow_dir(&app).join("m.star").exists());
    assert!(!flow_dir(&app).join("m_test.star").exists());
    assert_eq!(settings(&app, "m").await, None);
    assert!(matches!(
        flows.read(&Caller::Host, "own", "m", None).await,
        Err(FlowError::NotFound(_))
    ));
}

#[tokio::test]
async fn pinned_versions_read_by_hash() {
    let app = app();
    let flows = Flows::new(&app);
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("v1");
    save(&app, &Caller::Host, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("v2");
    let pinned = flows
        .read(&Caller::Host, "own", "m", Some(&hash(FLOW)))
        .await
        .expect("v1 by hash");
    assert_eq!(pinned.text, FLOW);
    assert_eq!(pinned.report.summary.hash, hash(FLOW));
    assert!(matches!(
        flows
            .read(&Caller::Host, "own", "m", Some(&hash("never")))
            .await,
        Err(FlowError::NotFound(_))
    ));
    save(&app, &Caller::Host, "n", FLOW_2, None)
        .await
        .expect("n");
    assert!(
        matches!(
            flows
                .read(&Caller::Host, "own", "n", Some(&hash(FLOW)))
                .await,
            Err(FlowError::NotFound(_))
        ),
        "another flow's version"
    );
}

#[tokio::test]
async fn a_version_read_by_hash_awaits_approval_by_the_files_it_loads_itself() {
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "lib", "def one():\n    return 1\n", None)
        .await
        .expect("bob's library");
    let loads = "load(\"lib.star\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"M\", on=start(), main=main)\n";
    save(&app, &host, "m", loads, None).await.expect("v1");
    // The next version drops the load, and is approved without the library.
    save(&app, &host, "m", FLOW, Some(&hash(loads)))
        .await
        .expect("v2");
    let approve = SettingsChange {
        approved: Some(true),
        approved_hash: Some(review(&app, "m").await),
        ..SettingsChange::default()
    };
    flows
        .set_settings(&host, "own", "m", approve)
        .await
        .expect("approved");
    let read = async |hash: Option<&str>| {
        let view = flows.read(&host, "own", "m", hash).await.expect("read");
        let loaded: Vec<String> = view.loaded.into_keys().collect();
        (loaded, view.settings.approval)
    };
    assert_eq!(read(None).await, (vec![], FlowApproval::Approved));
    assert_eq!(
        read(Some(&hash(loads))).await,
        (vec!["lib.star".to_owned()], FlowApproval::Pending)
    );
}

#[tokio::test]
async fn pinned_reads_find_identical_text_kept_under_another_flow() {
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    // `a` keeps FLOW first; `b`, `c` and the library `lib` share its text.
    for name in ["a", "b", "c", "lib"] {
        save(&app, &host, name, FLOW, None).await.expect("saved");
    }
    let pinned = |name: &'static str| {
        let flows = Flows::new(&app);
        async move {
            flows
                .read(&Caller::Host, OWN, name, Some(&hash(FLOW)))
                .await
        }
    };
    assert_eq!(pinned("b").await.expect("the saved version").text, FLOW);

    // A run of `b` pinned FLOW as its entry; another run loaded `lib.star` at FLOW.
    start_run(&app, "b").await;
    start_run_with(
        &app,
        "a",
        BTreeMap::from([("lib.star".to_owned(), hash(FLOW))]),
    )
    .await;
    for name in ["b", "c", "lib"] {
        save(&app, &host, name, FLOW_2, Some(&hash(FLOW)))
            .await
            .expect("replaced");
    }
    assert_eq!(pinned("b").await.expect("b's run pinned it").text, FLOW);
    assert_eq!(pinned("lib").await.expect("a run loaded it").text, FLOW);
    // Nothing ties FLOW to `c` any more.
    assert!(matches!(pinned("c").await, Err(FlowError::NotFound(_))));
    // Nor to another project's flow of that name.
    assert!(matches!(
        flows.read(&host, OTHER, "b", Some(&hash(FLOW))).await,
        Err(FlowError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_run_is_read_with_the_files_it_pinned() {
    const LIB: &str = "def helper():\n    notify.host(\"old\")\n";
    const LIB_2: &str = "def helper():\n    x = 1\n    notify.host(\"new\")\n";
    let app = app();
    let flows = Flows::new(&app);
    let host = Caller::Host;
    let entry = "load(\"lib.star\", \"helper\")\n\ndef main():\n    helper()\n\nflow(name=\"M\", on=start(), main=main)\n";
    save(&app, &host, "lib", LIB, None).await.expect("lib");
    save(&app, &host, "m", entry, None).await.expect("m");
    let files = flows.files();
    let pinned = files.keep_source(OWN, "m.star", entry).await.expect("m");
    let id = start_run_at(
        &app,
        "m",
        pinned,
        BTreeMap::from([("lib.star".to_owned(), hash(LIB))]),
    )
    .await;
    save(&app, &host, "lib", LIB_2, Some(&hash(LIB)))
        .await
        .expect("a newer lib");

    let line = |view: &FlowView| {
        let diagram = &view.report.diagram;
        let node = diagram
            .nodes
            .iter()
            .find(|node| node.label == "notify.host");
        node.map(|node| (node.path.clone(), node.line))
    };
    let followed = flows.read_run(&host, OWN, "m", &id).await.expect("run");
    assert_eq!(followed.text, entry);
    assert_eq!(
        followed.loaded.get("lib.star").map(String::as_str),
        Some(LIB)
    );
    assert_eq!(line(&followed), Some(("lib.star".to_owned(), 2)));
    let saved = flows.read(&host, OWN, "m", None).await.expect("saved");
    assert_eq!(
        saved.loaded.get("lib.star").map(String::as_str),
        Some(LIB_2)
    );
    assert_eq!(line(&saved), Some(("lib.star".to_owned(), 3)));

    for (flow, run) in [("lib", id.as_str()), ("m", "gone")] {
        assert!(matches!(
            flows.read_run(&host, OWN, flow, run).await,
            Err(FlowError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn names_and_loads_stay_in_the_project() {
    let app = app();
    let flows = Flows::new(&app);
    for name in ["../x", "x/y", "X", "x_test", ""] {
        assert!(
            matches!(
                refused(save(&app, &Caller::Host, name, FLOW, None).await),
                Refusal::Invalid(_)
            ),
            "{name}"
        );
        assert!(matches!(
            refused(flows.read(&Caller::Host, "own", name, None).await),
            Refusal::Invalid(_)
        ));
    }
    // Another project's file is not loadable, by any spelling.
    let mut theirs = save_request("lib", "def one():\n    return 1\n", None);
    theirs.project = "other".into();
    flows.save(&Caller::Host, theirs).await.expect("other lib");
    for load in [
        "../fedcba9876543210/lib.star",
        "/etc/passwd.star",
        "lib.star",
    ] {
        let text = format!(
            "load(\"{load}\", \"one\")\n\ndef main():\n    return one()\n\nflow(name=\"L\", on=start(), main=main)\n"
        );
        let view = save(&app, &Caller::Host, "loads", &text, None)
            .await
            .expect("saved");
        assert!(!view.report.summary.valid, "{load}");
        flows
            .delete(&Caller::Host, "own", "loads")
            .await
            .expect("cleanup");
    }
}

#[tokio::test]
async fn saved_flows_get_the_live_checks() {
    let app = app();
    let text = "def main():\n    worker.spawn(template=\"ghost\", task=\"t\")\n\nflow(name=\"W\", on=start(), main=main)\n";
    let view = save(&app, &Caller::Host, "w", text, None)
        .await
        .expect("saved");
    assert!(
        view.report
            .diagnostics
            .iter()
            .any(|d| d.code == "unknown-template"),
        "{:?}",
        view.report.diagnostics
    );
    assert!(!view.report.summary.valid);
}

#[tokio::test]
async fn files_edited_on_disk_reload_as_the_users_and_keep_approval() {
    let app = app();
    let flows = Flows::new(&app);
    let alice = caller(&app, "alice").await;
    save(&app, &alice, "m", FLOW, None)
        .await
        .expect("alice's flow");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "m",
            SettingsChange {
                approved: Some(true),
                approved_hash: Some(review(&app, "m").await),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("approved");
    flows.maintain().await;
    let mut events = app.services.subscribe();

    std::fs::write(flow_dir(&app).join("m.star"), FLOW_2).unwrap();
    std::fs::write(flow_dir(&app).join("added.star"), FLOW).unwrap();
    flows.maintain().await;
    let event = events.try_recv().expect("a flows push");
    assert!(
        matches!(event.event(), crate::application::Event::FlowsChanged { projects } if projects == &[OWN.to_owned()]),
        "{:?}",
        event.event()
    );
    assert_eq!(
        flows
            .files()
            .kept_source(OWN, "m.star", &hash(FLOW_2))
            .await
            .unwrap()
            .as_deref(),
        Some(FLOW_2),
        "the edited version is kept for runs"
    );
    let view = flows
        .read(&Caller::Host, "own", "m", None)
        .await
        .expect("read");
    assert_eq!(
        (view.text.as_str(), view.settings.approval),
        (FLOW_2, FlowApproval::Approved)
    );
    let added = flows
        .read(&Caller::Host, "own", "added", None)
        .await
        .expect("added");
    assert_eq!(
        (added.settings.approval, added.settings.mode),
        (FlowApproval::NotRequired, FlowMode::Off)
    );

    // Nothing changed: no push.
    flows.maintain().await;
    assert!(events.try_recv().is_err());
}

/// Approves the saved version of `m` and turns it on.
async fn approve_on(app: &Application) {
    let approve = SettingsChange {
        mode: Some(FlowMode::On),
        approved: Some(true),
        approved_hash: Some(review(app, "m").await),
    };
    Flows::new(app)
        .set_settings(&Caller::Host, "own", "m", approve)
        .await
        .expect("approved and on");
}

#[tokio::test]
async fn an_approved_flow_outlives_the_agent_that_wrote_it() {
    let app = app();
    let flows = Flows::new(&app);
    let alice = caller(&app, "alice").await;
    save(&app, &alice, "m", FLOW, None)
        .await
        .expect("alice's flow");
    approve_on(&app).await;
    crate::application::Configuration::new(&app)
        .remove_agent_record("alice")
        .await
        .expect("alice removed");
    flows.maintain().await;
    assert_eq!(
        settings(&app, "m").await.map(|s| (s.mode, s.approval)),
        Some((FlowMode::On, FlowApproval::Approved))
    );
    entry_grant(&app, "m").await.expect("granted");
    assert_eq!(flows.active().await.expect("active").len(), 1);
}

#[tokio::test]
async fn a_save_commits_files_and_settings_together_or_neither() {
    let app = app();
    save(
        &app,
        &Caller::Host,
        "lib",
        "def one():\n    return 1\n",
        None,
    )
    .await
    .expect("lib");
    // `m.star` appears on disk after the save read the project: its create fails at commit.
    std::fs::write(flow_dir(&app).join("m.star"), "# written meanwhile\n").expect("appears");
    let changes = vec![
        FlowFiles::write(OWN, "lib.star", "def one():\n    return 2\n"),
        FlowFiles::create(OWN, "m.star", FLOW),
    ];
    let committed = crate::application::Configuration::new(&app)
        .update_cfg_with_files(
            ConfigMutation::Projects,
            |cfg| {
                project_mut(cfg, OWN)?
                    .flows
                    .insert("m".into(), FlowSettingsCfg::default());
                Ok(())
            },
            changes,
        )
        .await;
    committed.unwrap_err();
    assert_eq!(settings(&app, "m").await, None, "settings rolled back");
    assert_eq!(
        std::fs::read_to_string(flow_dir(&app).join("lib.star")).unwrap(),
        "def one():\n    return 1\n",
        "the other file rolled back"
    );
    assert_eq!(
        std::fs::read_to_string(flow_dir(&app).join("m.star")).unwrap(),
        "# written meanwhile\n"
    );
    let journal = app
        .workspace
        .configuration
        .records
        .binding
        .journal()
        .expect("journal path");
    assert!(!journal.exists(), "no recovery left pending");
}

#[tokio::test]
async fn saved_flows_carry_the_declaration_their_check_read() {
    let app = app();
    let flows = Flows::new(&app);
    let text = "def main():\n    return 1\n\nflow(name=\"L\", on=start(), main=main, limits=limits(board=\"read\"))\n";
    save(&app, &Caller::Host, "l", text, None)
        .await
        .expect("saved");
    save(
        &app,
        &Caller::Host,
        "lib",
        "def one():\n    return 1\n",
        None,
    )
    .await
    .expect("library");
    // Checked, then the cache emptied (another read filled it): the declaration is the
    // check's own.
    flows
        .read(&Caller::Host, OWN, "l", None)
        .await
        .expect("read");
    app.services.flows.checks.lock().unwrap().clear();
    let saved = flows.saved(OWN, "l").await.expect("saved").expect("exists");
    assert!(saved.valid);
    assert_eq!(
        saved
            .declaration
            .as_ref()
            .and_then(|decl| decl.limits.board.as_deref()),
        Some("read")
    );
    let grant = entry_grant(&app, "l").await.expect("present");
    assert_eq!(
        grant.permissions.board_access,
        crate::config::BoardAccess::Read
    );

    // A library declares no flow: not valid to run, and no permissions to run with.
    let library = flows
        .saved(OWN, "lib")
        .await
        .expect("saved")
        .expect("exists");
    assert!(library.declaration.is_none() && !library.valid);
    let gone = library.grant.expect_err("no grant");
    assert_eq!(gone, Gone::Undeclared);
    assert!(!gone.message().contains("deleted"), "{}", gone.message());
}

#[tokio::test]
async fn runs_act_with_the_projects_grant_whoever_wrote_the_flow() {
    let app = app();
    let text = "def main():\n    host.run(\"vm-live\", [\"status\"])\n\nflow(name=\"H\", on=start(), main=main, limits=limits(host_commands=[\"vm-live\", \"rm\"], board=\"read\"))\n";
    for (who, name) in [
        (Caller::Host, "users"),
        (caller(&app, "bob").await, "agents"),
    ] {
        let view = save(&app, &who, name, text, None).await.expect("saved");
        assert!(view.report.summary.valid, "{:?}", view.report.diagnostics);
        let saved = Flows::new(&app)
            .saved("own", name)
            .await
            .expect("read")
            .expect("exists");
        assert_eq!(saved.entry(), format!("{name}.star"));
        assert_eq!(
            saved.sources.get(&saved.entry()).map(String::as_str),
            Some(text)
        );
        assert_eq!(saved.approval_pending, who != Caller::Host);
        let grant = saved.grant.expect("granted");
        assert_eq!(grant.host_commands, ["vm-live", "rm"], "every declared one");
        assert_eq!(
            grant.permissions.board_access,
            crate::config::BoardAccess::Read
        );
        assert!(grant.permissions.land.allowed());
    }
}

/// Polls `check` every 20 ms for a minute; the engine's loop runs on its own task.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    for _ in 0..3_000 {
        if check().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn an_enabled_flow_with_an_event_trigger_starts_a_run_through_the_store() {
    use crate::flows::engine::runs::{RunFilter, saved_position};
    use crate::flows::events::{EventKind, NewEvent, Outbox};
    let app = app();
    let flows = Flows::new(&app);
    let text = "def main(event):\n    return event.seq\n\nflow(name=\"OnTask\", on=task.finished(), main=main)\n";
    save(&app, &Caller::Host, "on_task", text, None)
        .await
        .expect("saved");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "on_task",
            SettingsChange {
                mode: Some(FlowMode::On),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("turned on");

    let looping = crate::flows::engine::daemon::spawn(&app);
    let engine = std::sync::Arc::clone(app.services.flow_engine.get().expect("registered"));
    // A fresh engine starts at the outbox's end: append only once it has read there.
    eventually("the engine's first read", || async {
        engine
            .db(|db| saved_position(db, Outbox::Workspace))
            .await
            .expect("position")
            .is_some()
    })
    .await;
    app.services
        .flow_events
        .workspace
        .record_async(NewEvent {
            project: OWN.to_owned(),
            actor: Actor::Host,
            cause: None,
            at_ms: crate::clock::unix_ms(),
            kind: EventKind::TaskFinished {
                task: "t1".to_owned(),
                status: "done".to_owned(),
            },
        })
        .await;

    let runs = || async {
        engine
            .runs(RunFilter {
                project: Some(OWN.to_owned()),
                flow: Some("on_task".to_owned()),
                live: false,
                limit: 10,
            })
            .await
            .expect("runs")
    };
    eventually("a run of the event's flow", || async {
        !runs().await.is_empty()
    })
    .await;
    let started = runs().await;
    assert_eq!(started.len(), 1, "one event, one run");
    let run = &started[0].row;
    assert!(
        matches!(run.trigger, RunTrigger::Event { .. }),
        "{:?}",
        run.trigger
    );
    assert_eq!(run.mode, FlowMode::On);
    assert_eq!(run.entry, hash(text));

    engine.shutdown().await;
    looping.abort();
}

pub(super) fn children_unavailable(app: &Application, unavailable: bool) {
    app.services
        .flows
        .children_unavailable
        .store(unavailable, std::sync::atomic::Ordering::SeqCst);
    app.services.flows.checks.lock().unwrap().clear();
}

#[tokio::test]
async fn a_check_without_a_free_child_is_a_retry_for_the_engine_never_a_verdict() {
    let app = app();
    let flows = Flows::new(&app);
    let text = "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n";
    // With tests: a check whose tests could not run settles nothing either.
    flows
        .save(
            &Caller::Host,
            SaveRequest {
                test_text: Some("def test_m():\n    pass\n".to_owned()),
                ..save_request("m", text, None)
            },
        )
        .await
        .expect("saved");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "m",
            SettingsChange {
                mode: Some(FlowMode::On),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("turned on");

    // A restart: the cache is empty and every child slot is taken.
    children_unavailable(&app, true);
    // A run's guard reads the declaration of its flow's cached check: none settled, so it
    // retries, never fails the run as undeclared.
    let limits = LimitsSpec::default();
    let run = RunGrant {
        project: OWN,
        flow: "m",
        limits: &limits,
    };
    let error = flows
        .run_grant(run)
        .await
        .expect_err("a run's guard retries");
    assert!(format!("{error:#}").contains("try again"), "{error:#}");
    flows.saved(OWN, "m").await.expect_err("no invalid entry");
    flows.active().await.expect_err("no flow left out");
    // Nothing unsettled was kept: the slots free up and the same reads succeed.
    children_unavailable(&app, false);
    flows.run_grant(run).await.expect("read").expect("granted");
    let saved = flows.saved(OWN, "m").await.expect("read").expect("exists");
    assert!(saved.valid && saved.declaration.is_some());
    assert_eq!(flows.active().await.expect("read").len(), 1);

    // A settled check stays served from the cache while children are busy.
    app.services
        .flows
        .children_unavailable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        flows
            .saved(OWN, "m")
            .await
            .expect("cached")
            .expect("exists")
            .valid
    );
}

#[tokio::test]
async fn an_event_while_checks_cannot_run_starts_its_run_once_they_can() {
    use crate::flows::engine::runs::{RunFilter, saved_position};
    use crate::flows::events::{EventKind, NewEvent, Outbox};
    let app = app();
    let flows = Flows::new(&app);
    let text = "def main(event):\n    return event.seq\n\nflow(name=\"OnTask\", on=task.finished(), main=main)\n";
    save(&app, &Caller::Host, "on_task", text, None)
        .await
        .expect("saved");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "on_task",
            SettingsChange {
                mode: Some(FlowMode::On),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("turned on");
    let looping = crate::flows::engine::daemon::spawn(&app);
    let engine = std::sync::Arc::clone(app.services.flow_engine.get().expect("registered"));
    let position = || async {
        engine
            .db(|db| saved_position(db, Outbox::Workspace))
            .await
            .expect("position")
    };
    eventually("the engine's first read", || async {
        position().await.is_some()
    })
    .await;
    let before = position().await;

    children_unavailable(&app, true);
    app.services
        .flow_events
        .workspace
        .record_async(NewEvent {
            project: OWN.to_owned(),
            actor: Actor::Host,
            cause: None,
            at_ms: crate::clock::unix_ms(),
            kind: EventKind::TaskFinished {
                task: "t1".to_owned(),
                status: "done".to_owned(),
            },
        })
        .await;
    let runs = || async {
        engine
            .runs(RunFilter {
                project: Some(OWN.to_owned()),
                flow: Some("on_task".to_owned()),
                live: false,
                limit: 10,
            })
            .await
            .expect("runs")
    };
    // Past a few of the engine's one-second ticks: nothing started, and the event is not
    // passed over.
    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    assert!(runs().await.is_empty());
    assert_eq!(position().await, before, "the event is read again");

    children_unavailable(&app, false);
    eventually("the held event's run", || async {
        !runs().await.is_empty()
    })
    .await;
    let started = runs().await;
    assert_eq!(started.len(), 1, "one event, one run");
    assert!(matches!(started[0].row.trigger, RunTrigger::Event { .. }));

    engine.shutdown().await;
    looping.abort();
}

/// Writes `count` library files `lNNNN.star` into the project's directory, as on disk.
pub(super) fn fill_on_disk(app: &Application, from: usize, count: usize) {
    let dir = flow_dir(app);
    std::fs::create_dir_all(&dir).expect("dir");
    for n in from..from + count {
        std::fs::write(dir.join(format!("l{n:04}.star")), "x = 1\n").expect("file");
    }
}

#[tokio::test]
async fn saves_keep_a_project_within_its_file_count_and_deletes_recover_an_overfull_one() {
    let app = app();
    let flows = Flows::new(&app);
    // The flow and its tests take the directory to the limit exactly.
    fill_on_disk(&app, 0, MAX_FILES - 2);
    let mut request = save_request("m", FLOW, None);
    request.test_text = Some(TESTS.into());
    flows
        .save(&Caller::Host, request)
        .await
        .expect("saved at the limit");
    let refusal = refused(save(&app, &Caller::Host, "n", FLOW, None).await);
    assert!(
        matches!(&refusal, Refusal::Invalid(message) if message.contains("at most")),
        "{refusal:?}"
    );
    assert!(!flow_dir(&app).join("n.star").exists());
    // A replace adds no file.
    let edited = format!("{FLOW}# edited\n");
    save(&app, &Caller::Host, "m", &edited, Some(&hash(FLOW)))
        .await
        .expect("replaced at the limit");
    flows
        .set_settings(
            &Caller::Host,
            "own",
            "m",
            SettingsChange {
                mode: Some(FlowMode::DryRun),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("dry run");
    let mut other = save_request("o", FLOW, None);
    other.project = "other".into();
    flows
        .save(&Caller::Host, other)
        .await
        .expect("other's flow");
    flows
        .set_settings(
            &Caller::Host,
            "other",
            "o",
            SettingsChange {
                mode: Some(FlowMode::DryRun),
                ..SettingsChange::default()
            },
        )
        .await
        .expect("dry run");

    // Grown past it on disk: the project reads as overfull, the others still run.
    fill_on_disk(&app, MAX_FILES, 1);
    flows
        .read(&Caller::Host, "own", "m", None)
        .await
        .expect_err("overfull");
    let active = flows.active().await.expect("the other project's flows");
    let names: Vec<&str> = active.iter().map(|flow| flow.name.as_str()).collect();
    assert_eq!(names, ["o"]);
    let listed = flows.list(&Caller::Host, None).await.expect("listed");
    assert!(listed.iter().all(|view| view.project == OTHER));
    flows
        .list(&Caller::Host, Some("own"))
        .await
        .expect_err("asked for by name");

    // An edit on disk in either project is still announced, once.
    let mut events = app.services.subscribe();
    flows.maintain().await;
    let event = events.try_recv().expect("a flows push");
    assert!(
        matches!(event.event(), crate::application::Event::FlowsChanged { projects } if projects.iter().any(|p| p == OTHER)),
        "{:?}",
        event.event()
    );
    flows.maintain().await;
    assert!(events.try_recv().is_err(), "the revision was recorded");

    // Deleting needs no whole read, and brings it back within the limit.
    flows
        .delete(&Caller::Host, "own", "m")
        .await
        .expect("deleted in an overfull directory");
    assert!(!flow_dir(&app).join("m.star").exists());
    assert!(!flow_dir(&app).join("m_test.star").exists());
    assert_eq!(
        flows.files().read(OWN).await.expect("readable").on_disk(),
        MAX_FILES - 1
    );
}

#[tokio::test]
async fn an_unapproved_flow_never_runs_on_whatever_its_mode_says() {
    let app = app();
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("saved");
    // A project file edited by hand may say so; no route commits it.
    app.config_authority
        .write()
        .await
        .projects
        .iter_mut()
        .find(|project| project.id == OWN)
        .expect("project")
        .flows
        .insert(
            "m".into(),
            FlowSettingsCfg {
                mode: FlowMode::On,
                approval: FlowApproval::Pending,
                approval_request: None,
            },
        );
    let flows = Flows::new(&app);
    let entry = flows.saved(OWN, "m").await.expect("read").expect("exists");
    assert_eq!(entry.mode, FlowMode::On);
    assert!(entry.approval_pending, "every start waits for approval");
    assert!(flows.active().await.expect("active").is_empty());
}

#[tokio::test]
async fn a_live_runs_grant_keeps_its_pinned_limits_when_an_agent_replaces_the_flow() {
    let app = app();
    let alice = caller(&app, "alice").await;
    save(&app, &alice, "m", FLOW, None)
        .await
        .expect("alice's flow");
    approve_on(&app).await;
    let flows = Flows::new(&app);
    let pinned = LimitsSpec {
        board: Some("read".to_owned()),
        host_commands: vec!["deploy".to_owned()],
        ..LimitsSpec::default()
    };
    let run = RunGrant {
        project: OWN,
        flow: "m",
        limits: &pinned,
    };
    let bob = caller(&app, "bob").await;
    save(&app, &bob, "m", FLOW_2, Some(&hash(FLOW)))
        .await
        .expect("bob's version");
    let granted = flows.run_grant(run).await.expect("read").expect("granted");
    assert_eq!(granted.host_commands, ["deploy"]);
    assert_eq!(
        granted.permissions.board_access,
        crate::config::BoardAccess::Read
    );
    flows
        .delete(&Caller::Host, "own", "m")
        .await
        .expect("deleted");
    assert_eq!(
        flows.run_grant(run).await.expect("read").expect_err("gone"),
        Gone::Flow
    );
}

#[tokio::test]
async fn a_delete_and_a_starts_commit_never_pass_each_other() {
    let app = app();
    let flows = Flows::new(&app);
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("saved");
    // A start holds the store for its commit: the delete waits for it, then sees the run.
    let held = flows.hold(OWN, "m").await.expect("held").expect("exists");
    let deleting = tokio::spawn({
        let flows = flows.clone();
        async move { flows.delete(&Caller::Host, "own", "m").await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!deleting.is_finished(), "the delete waits for the commit");
    let run = start_run(&app, "m").await;
    drop(held);
    let refusal = refused(deleting.await.expect("joined"));
    assert!(
        matches!(&refusal, Refusal::Conflict(message) if message.contains(&run)),
        "{refusal:?}"
    );

    // A start whose flow was deleted since its snapshot finds nothing to commit to.
    save(&app, &Caller::Host, "n", FLOW, None)
        .await
        .expect("saved");
    flows
        .delete(&Caller::Host, "own", "n")
        .await
        .expect("deleted");
    assert!(flows.hold(OWN, "n").await.expect("read").is_none());
}

#[tokio::test]
async fn a_snapshot_waits_for_a_save_under_way() {
    let app = app();
    let flows = Flows::new(&app);
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("saved");
    // Settings and files are read under the lock a save holds through its commit.
    let held = flows.hold(OWN, "m").await.expect("held").expect("exists");
    let reading = tokio::spawn({
        let flows = flows.clone();
        async move { flows.saved(OWN, "m").await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        !reading.is_finished(),
        "no snapshot between a save's reads and commit"
    );
    drop(held);
    let entry = reading
        .await
        .expect("joined")
        .expect("read")
        .expect("exists");
    assert_eq!(entry.sources.get("m.star").map(String::as_str), Some(FLOW));
}

/// Brings an approval settlement to its pause, then, under the shared boundary as a start's request holds it, lets it go on and reads a
/// start's snapshot. The change waits for the exclusive boundary before the write lock, so
/// the snapshot is read and the request ends; the change then commits.
async fn a_snapshot_under_a_shared_request_passes(app: &Application, path: &str) {
    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *app.services.flows.change_pause.lock().unwrap() = Some((reached.clone(), release.clone()));
    let maintaining = tokio::spawn({
        let app = app.clone();
        async move { Flows::new(&app).maintain().await }
    });
    reached.notified().await;
    let configuration = crate::application::Configuration::new(app);
    let request = configuration.session_read_request(async {
        release.notify_one();
        // The change queues for the exclusive boundary meanwhile.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        Flows::new(app).saved(OWN, "m").await
    });
    let entry = Box::pin(tokio::time::timeout(
        std::time::Duration::from_secs(20),
        request,
    ))
    .await
    .unwrap_or_else(|_| panic!("{path}: the start's snapshot deadlocked"))
    .expect("read")
    .expect("exists");
    assert_eq!(entry.sources.get("m.star").map(String::as_str), Some(FLOW));
    tokio::time::timeout(std::time::Duration::from_secs(20), maintaining)
        .await
        .unwrap_or_else(|_| panic!("{path}: the change never committed"))
        .expect("joined");
}

#[tokio::test]
async fn a_starts_snapshot_under_a_shared_request_never_deadlocks_with_settling() {
    // Settling: an open request whose decision is gone is cleared.
    let app = app();
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("saved");
    crate::application::Configuration::new(&app)
        .update_cfg(ConfigMutation::Projects, |cfg| {
            project_mut(cfg, OWN)?
                .flows
                .get_mut("m")
                .ok_or_else(|| anyhow::anyhow!("no settings"))?
                .approval_request = Some(crate::config::ApprovalRequestCfg {
                decision: "gone".into(),
                hash: "h".into(),
                mode: FlowMode::On,
            });
            Ok(())
        })
        .await
        .expect("request recorded");
    Box::pin(a_snapshot_under_a_shared_request_passes(&app, "settling")).await;
    assert!(
        settings(&app, "m")
            .await
            .is_some_and(|s| s.approval_request.is_none())
    );
}

#[tokio::test]
async fn a_cancelled_save_keeps_the_store_until_its_commit_is_published() {
    let app = app();
    save(&app, &Caller::Host, "m", FLOW, None)
        .await
        .expect("saved");
    // The save stops after its files are on disk, before the configuration is published.
    let committed = Arc::new(tokio::sync::Barrier::new(2));
    let release = Arc::new(tokio::sync::Notify::new());
    *app.workspace.configuration.commit_pause.lock().unwrap() =
        Some((committed.clone(), release.clone()));
    let saving = tokio::spawn({
        let app = app.clone();
        async move { save(&app, &Caller::Host, "m", FLOW_2, Some(&hash(FLOW))).await }
    });
    committed.wait().await;
    eprintln!(
        "held before abort: {}",
        app.services.flows.writes.try_lock().is_err()
    );
    saving.abort();
    assert!(saving.await.expect_err("cancelled").is_cancelled());

    // The commit owns the write lock: no snapshot pairs the new files with the old settings.
    assert!(
        app.services.flows.writes.try_lock().is_err(),
        "the store is held through publication"
    );
    let reading = tokio::spawn({
        let app = app.clone();
        async move { Flows::new(&app).saved(OWN, "m").await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!reading.is_finished(), "the snapshot waits for the commit");
    release.notify_one();
    let entry = reading
        .await
        .expect("joined")
        .expect("read")
        .expect("exists");
    assert_eq!(
        entry.sources.get("m.star").map(String::as_str),
        Some(FLOW_2)
    );
}

#[tokio::test]
async fn a_save_fails_before_its_commit_or_answers_the_committed_version() {
    let app = app();
    // Texts no other test saves, so whether their loads are known is this test's alone.
    let first =
        "def main():\n    return 'reply-first'\n\nflow(name=\"M\", on=start(), main=main)\n";
    let known =
        "def main():\n    return 'reply-known'\n\nflow(name=\"M\", on=start(), main=main)\n";
    let unknown =
        "def main():\n    return 'reply-unknown'\n\nflow(name=\"M\", on=start(), main=main)\n";
    save(&app, &Caller::Host, "m", first, None)
        .await
        .expect("saved");
    save(&app, &Caller::Host, "k", known, None)
        .await
        .expect("its loads are known now");
    app.services
        .flows
        .children_unavailable
        .store(true, std::sync::atomic::Ordering::SeqCst);

    // A text whose loads no child can read is refused before anything is written.
    let busy = save(&app, &Caller::Host, "m", unknown, Some(&hash(first))).await;
    assert!(matches!(&busy, Err(FlowError::Unavailable(_))), "{busy:?}");
    assert_eq!(
        std::fs::read_to_string(flow_dir(&app).join("m.star")).expect("on disk"),
        first
    );

    // One whose loads are known commits, and its reply is the prepared version, unchecked.
    let view = save(&app, &Caller::Host, "m", known, Some(&hash(first)))
        .await
        .expect("committed and answered");
    assert_eq!(view.text, known);
    assert!(!view.settled, "no child checked it");
    assert_eq!(
        std::fs::read_to_string(flow_dir(&app).join("m.star")).expect("on disk"),
        known
    );
}

#[tokio::test]
async fn a_save_runs_its_check_and_tests_before_taking_the_boundary_or_the_store() {
    let app = app();
    let tests =
        "def test_slow():\n    r = run_flow(inputs={}, script=[])\n    assert_eq(r.value, 1)\n";
    // The save's check waits here, as tests that spin would keep their child running.
    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *app.services.flows.check_pause.lock().unwrap() = Some((reached.clone(), release.clone()));
    let saving = tokio::spawn({
        let app = app.clone();
        async move {
            let mut request = save_request("m", FLOW, None);
            request.test_text = Some(tests.to_owned());
            Flows::new(&app).save(&Caller::Host, request).await
        }
    });
    reached.notified().await;
    // Meanwhile every other request is admitted, exclusive ones too, and the store is free.
    tokio::time::timeout(
        std::time::Duration::from_secs(20),
        app.sessions.session_operation(async {}),
    )
    .await
    .expect("the exclusive boundary is free while the save's tests run");
    assert!(
        app.services.flows.writes.try_lock().is_ok(),
        "the store is free while the save's tests run"
    );
    release.notify_one();
    let view = saving.await.expect("joined").expect("saved");
    assert_eq!(view.test_text, tests);
    assert!(view.settled, "the reply is the check run before the commit");
}
