use super::*;
use crate::config::{Config, NotificationSettings, ProjectCfg};
use crate::flows::store::{CommentRule, DecisionChoice};
use crate::shared::wire::BoardEdit;

/// Project IDs are storage IDs.
const P1: &str = "0123456789abcdef";

fn app() -> Application {
    crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("one", "/tmp").with_id(P1)],
        ..Default::default()
    })
}

fn question(title: &str) -> AskRequest {
    AskRequest {
        project: P1.into(),
        asker: Actor::Host,
        run: None,
        idx: None,
        thread: None,
        title: title.into(),
        body: "Ready to land.".into(),
        about: Vec::new(),
        choices: vec![
            DecisionChoice {
                key: "land".into(),
                label: "Land it".into(),
                comment: CommentRule::Optional,
            },
            DecisionChoice {
                key: "wait".into(),
                label: "Wait".into(),
                comment: CommentRule::None,
            },
        ],
        comment: CommentRule::None,
        items: Vec::new(),
        deadline_ms: None,
        default_choice: None,
    }
}

fn decision_notices(app: &Application) -> Vec<String> {
    app.services
        .notifications
        .pending()
        .into_iter()
        .filter(|view| view.kind == NotificationKind::Decision)
        .filter_map(|view| view.decision)
        .collect()
}

/// The open counts of the `InboxChanged` pushes received so far.
fn inbox_pushes(
    events: &mut tokio::sync::broadcast::Receiver<Arc<super::super::EventMessage>>,
) -> Vec<u32> {
    let mut counts = Vec::new();
    while let Ok(message) = events.try_recv() {
        if let Event::InboxChanged { open_decisions } = message.event() {
            counts.push(*open_decisions);
        }
    }
    counts
}

/// A card on the project's board; returns its key.
async fn card(app: &Application, title: &str) -> String {
    let boards = &app.services.boards;
    let projects = vec![(P1.to_owned(), "one".to_owned())];
    let enable = BoardEdit {
        board: P1.into(),
        text: "one".into(),
        action: "enable-board".into(),
        ..Default::default()
    };
    boards
        .run(projects.clone(), Some((enable, "host".into())))
        .await
        .unwrap();
    let catalog = boards.run(projects.clone(), None).await.unwrap();
    let add = BoardEdit {
        action: "add-card".into(),
        board: P1.into(),
        column: catalog.boards[0].columns[0].id.clone(),
        text: title.into(),
        ..Default::default()
    };
    let catalog = boards
        .run(projects, Some((add, "host".into())))
        .await
        .unwrap();
    catalog.boards[0].columns[0].cards[0].key.clone()
}

async fn card_activity(app: &Application, key: &str) -> Vec<(String, String)> {
    let catalog = app
        .services
        .boards
        .read(
            vec![(P1.to_owned(), "one".to_owned())],
            crate::application::boards::Read {
                cards: vec![key.to_owned()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    catalog.boards[0].columns[0].cards[0]
        .activity
        .iter()
        .map(|entry| (entry.author.clone(), entry.text.clone()))
        .collect()
}

#[tokio::test]
async fn a_decision_notice_stays_until_the_decision_leaves_the_inbox() {
    let app = app();
    let mut events = app.services.subscribe();
    let inbox = Inbox::new(&app);
    let asked = inbox.ask(question("Deploy?"), Viewer::Any).await.unwrap();
    assert_eq!(decision_notices(&app), vec![asked.id.clone()]);
    assert!(inbox_pushes(&mut events).contains(&1));

    // Attendance and session dismissal leave it; only its own id dismisses it.
    app.services.notifications.dismiss(&[], Some(""));
    assert_eq!(decision_notices(&app), vec![asked.id.clone()]);

    let answered = inbox
        .answer(
            &asked.id,
            Reply {
                choice: "land".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(answered.state, DecisionState::Answered);
    assert!(decision_notices(&app).is_empty());
    assert_eq!(inbox_pushes(&mut events).last(), Some(&0));

    // A refused second answer changes nothing and pushes nothing.
    let again = inbox
        .answer(
            &asked.id,
            Reply {
                choice: "wait".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await;
    assert!(matches!(again, Err(DecisionError::Closed(_))));
    assert!(inbox_pushes(&mut events).is_empty());
}

#[tokio::test]
async fn the_decision_switch_in_settings_silences_the_notice_only() {
    let mut config = Config {
        projects: vec![ProjectCfg::at("one", "/tmp").with_id(P1)],
        ..Default::default()
    };
    config.daemon.notifications.decision = crate::config::NotifyChannels {
        in_app: false,
        os: false,
    };
    let app = crate::application::test_application(config);
    let asked = Inbox::new(&app)
        .ask(question("Deploy?"), Viewer::Any)
        .await
        .unwrap();
    assert!(decision_notices(&app).is_empty());
    let read = Inbox::new(&app).read(None).await.unwrap();
    assert_eq!(read.content.unwrap().decisions[0].id, asked.id);
}

#[tokio::test]
async fn inbox_reads_are_conditional_and_list_alerts_newest_first() {
    let app = app();
    let inbox = Inbox::new(&app);
    let notifications = &app.services.notifications;
    let settings = NotificationSettings::default();
    let raise = |kind, session: &str| {
        notifications
            .raise(
                &settings,
                NotificationDraft {
                    kind,
                    session: session.into(),
                    title: String::new(),
                    body: String::new(),
                    task_id: String::new(),
                    decision: None,
                    about: Vec::new(),
                    project: String::new(),
                },
            )
            .unwrap()
    };
    raise(NotificationKind::NeedsInput, "a");
    raise(NotificationKind::SessionDied, "b");
    // Completions are not alerts.
    raise(NotificationKind::TaskDone, "c");
    let asked = inbox.ask(question("Deploy?"), Viewer::Any).await.unwrap();

    let first = inbox.read(None).await.unwrap();
    let content = first.content.unwrap();
    assert_eq!(content.decisions.len(), 1);
    assert_eq!(content.decisions[0].id, asked.id);
    let alerts: Vec<(NotificationKind, &str)> = content
        .alerts
        .iter()
        .map(|view| (view.kind, view.session.as_str()))
        .collect();
    assert_eq!(
        alerts,
        vec![
            (NotificationKind::SessionDied, "b"),
            (NotificationKind::NeedsInput, "a"),
        ]
    );

    let unchanged = inbox.read(Some(&first.revision)).await.unwrap();
    assert!(unchanged.content.is_none());
    assert_eq!(unchanged.revision, first.revision);

    // An alert change is an Inbox change.
    notifications.clear_kinds("a", &[NotificationKind::NeedsInput]);
    let changed = inbox.read(Some(&first.revision)).await.unwrap();
    assert_ne!(changed.revision, first.revision);
    assert_eq!(changed.content.unwrap().alerts.len(), 1);
    // So is a decision change.
    inbox.withdraw(&asked.id, Actor::Host).await.unwrap();
    let after = inbox.read(Some(&changed.revision)).await.unwrap();
    assert!(after.content.unwrap().decisions.is_empty());
}

#[tokio::test]
async fn references_are_checked_in_the_project_and_answers_land_on_their_cards() {
    let app = app();
    let key = card(&app, "Ship the Inbox").await;
    let inbox = Inbox::new(&app);
    for missing in ["card:XX-9", "worktree:nope", "run:nope", "task:nope"] {
        let request = AskRequest {
            about: vec![Reference::parse(missing).unwrap()],
            ..question("Deploy?")
        };
        let refused = inbox.ask(request, Viewer::Any).await;
        assert!(
            matches!(&refused, Err(DecisionError::Invalid(message)) if message.contains("No ")),
            "{missing}: {refused:?}"
        );
    }
    let request = AskRequest {
        about: vec![Reference::parse(&format!("card:{key}")).unwrap()],
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    assert_eq!(asked.about[0].label, "Ship the Inbox");

    inbox
        .answer(
            &asked.id,
            Reply {
                choice: "land".into(),
                comment: "Looks good".into(),
                items: Vec::new(),
            },
        )
        .await
        .unwrap();
    let activity = card_activity(&app, &key).await;
    assert_eq!(
        activity.last().unwrap(),
        &(
            "host".to_owned(),
            "Answered “Deploy?”: Land it (Looks good)".to_owned()
        )
    );

    // Unknown project.
    let elsewhere = AskRequest {
        project: "p9".into(),
        ..question("Deploy?")
    };
    assert!(matches!(
        inbox.ask(elsewhere, Viewer::Any).await,
        Err(DecisionError::Invalid(_))
    ));
}

#[tokio::test]
async fn an_agent_may_name_only_tasks_it_takes_part_in() {
    let app = app();
    let task = app
        .sessions
        .task_store()
        .create_task("x".into(), "y".into(), "Port the parser\nmore".into())
        .await
        .unwrap();
    let request = || AskRequest {
        about: vec![Reference::new(RefKind::Task, task.id.clone())],
        ..question("Deploy?")
    };
    let inbox = Inbox::new(&app);
    let permissions = crate::config::AgentPermissions::default();
    let agent = |identity| Viewer::Agent {
        identity,
        permissions: &permissions,
        project: P1,
    };
    assert!(matches!(
        inbox.ask(request(), agent("z")).await,
        Err(DecisionError::Invalid(_))
    ));
    let asked = inbox.ask(request(), agent("x")).await.unwrap();
    assert_eq!(asked.about[0].label, "Port the parser");
}

#[tokio::test]
async fn an_expired_decision_answers_with_its_default_and_leaves_the_inbox() {
    let app = app();
    let key = card(&app, "Ship").await;
    let inbox = Inbox::new(&app);
    let now = unix_ms();
    let request = AskRequest {
        about: vec![Reference::parse(&format!("card:{key}")).unwrap()],
        deadline_ms: Some(now + 60_000),
        default_choice: Some("wait".into()),
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    assert!(inbox.expire_due(now).await.unwrap().is_empty());
    let expired = inbox.expire_due(now + 61_000).await.unwrap();
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].id, asked.id);
    assert!(decision_notices(&app).is_empty());
    assert_eq!(
        card_activity(&app, &key).await.last().unwrap(),
        &(
            "slopd".to_owned(),
            "Decision “Deploy?” expired; the default answered: Wait".to_owned()
        )
    );
    // Repeated ticks find nothing more.
    assert!(inbox.expire_due(now + 120_000).await.unwrap().is_empty());
}

#[tokio::test]
async fn decision_changes_are_journaled_in_the_workspace_outbox() {
    use crate::flows::events::{EventKind, EventSource};
    let app = app();
    let inbox = Inbox::new(&app);
    let answered = inbox.ask(question("Deploy?"), Viewer::Any).await.unwrap();
    let land = Reply {
        choice: "land".into(),
        comment: String::new(),
        items: Vec::new(),
    };
    inbox.answer(&answered.id, land).await.unwrap();
    let withdrawn = inbox.ask(question("Rebase?"), Viewer::Any).await.unwrap();
    inbox.withdraw(&withdrawn.id, Actor::Host).await.unwrap();
    let now = unix_ms();
    let timed = AskRequest {
        deadline_ms: Some(now + 60_000),
        default_choice: Some("wait".into()),
        ..question("Merge?")
    };
    let expired = inbox.ask(timed, Viewer::Any).await.unwrap();
    inbox.expire_due(now + 61_000).await.unwrap();
    // A refused second answer journals nothing.
    let late = Reply {
        choice: "wait".into(),
        comment: String::new(),
        items: Vec::new(),
    };
    assert!(matches!(
        inbox.answer(&answered.id, late).await,
        Err(DecisionError::Closed(_))
    ));

    let journal = app
        .services
        .flow_events
        .workspace
        .read_after(0, 100)
        .unwrap();
    let recorded: Vec<_> = journal
        .into_iter()
        .map(|event| (event.project, event.actor, event.cause, event.kind))
        .collect();
    let entry = |actor, kind| (P1.to_owned(), actor, None, kind);
    let asked = |decision: &Decision| EventKind::DecisionAsked {
        decision: decision.id.clone(),
    };
    assert_eq!(
        recorded,
        [
            entry(Actor::Host, asked(&answered)),
            entry(
                Actor::Host,
                EventKind::DecisionAnswered {
                    decision: answered.id.clone(),
                    choice: "land".into(),
                    by: "host".into(),
                }
            ),
            entry(Actor::Host, asked(&withdrawn)),
            entry(
                Actor::Host,
                EventKind::DecisionWithdrawn {
                    decision: withdrawn.id.clone(),
                }
            ),
            entry(Actor::Host, asked(&expired)),
            entry(
                Actor::Daemon,
                EventKind::DecisionAnswered {
                    decision: expired.id.clone(),
                    choice: "wait".into(),
                    by: "deadline".into(),
                }
            ),
        ]
    );
}

/// A task of `host` to `worker`, failed by the worker, with its alert raised.
async fn failed_task(app: &Application, body: &str) -> String {
    let tasks = || app.sessions.task_store();
    let task = tasks()
        .create_task("host".into(), "worker".into(), body.into())
        .await
        .unwrap();
    fail_task(app, &task.id).await;
    task.id
}

async fn fail_task(app: &Application, id: &str) {
    let tasks = || app.sessions.task_store();
    tasks()
        .update_task_async("worker", "worker", id, crate::tasks::Status::Failed, None)
        .await
        .unwrap();
    let task = tasks().task_any_async(id).await.unwrap().unwrap();
    app.sessions.notify_task(&task).await;
}

async fn reopen_task(app: &Application, id: &str) {
    let id = id.to_owned();
    app.sessions
        .task_store()
        .run(move |tasks| tasks.reopen_for_followup(&id, "worker", "host"))
        .await
        .unwrap();
}

fn failed_alert_tasks(app: &Application) -> Vec<String> {
    let mut tasks: Vec<String> = app
        .services
        .notifications
        .failed_task_alerts()
        .into_iter()
        .map(|(_, task)| task)
        .collect();
    tasks.sort();
    tasks
}

#[tokio::test]
async fn failed_task_alerts_resolve_when_the_task_is_reopened_or_removed() {
    let app = app();
    let first = failed_task(&app, "one").await;
    let second = failed_task(&app, "two").await;
    let mut both = vec![first.clone(), second.clone()];
    both.sort();
    assert_eq!(failed_alert_tasks(&app), both, "one alert per failed task");
    let inbox = Inbox::new(&app);

    // Still failed: the alerts stay, tick after tick.
    inbox.resolve_task_alerts().await;
    inbox.resolve_task_alerts().await;
    assert_eq!(failed_alert_tasks(&app), both);

    // Reopening the newer failure leaves the older one's alert.
    reopen_task(&app, &second).await;
    inbox.resolve_task_alerts().await;
    assert_eq!(failed_alert_tasks(&app), vec![first.clone()]);

    // Removed by its sender.
    app.sessions
        .task_store()
        .remove_task_async("host", &first, false)
        .await
        .unwrap();
    inbox.resolve_task_alerts().await;
    assert!(failed_alert_tasks(&app).is_empty());
}

#[tokio::test]
async fn alerts_raised_while_tasks_are_read_survive_the_resolution() {
    let app = app();
    let flaky = failed_task(&app, "flaky").await;
    let notifications = &app.services.notifications;
    let snapshot = notifications.failed_task_alerts();
    reopen_task(&app, &flaky).await;
    let inbox = Inbox::new(&app);
    let cleared = inbox.cleared_task_alerts(snapshot).await;
    assert_eq!(cleared.len(), 1);

    // Between the reads and the resolution: the task fails again, and another fails anew.
    fail_task(&app, &flaky).await;
    let fresh = failed_task(&app, "fresh").await;
    notifications.resolve_ids(&cleared);
    let mut expected = vec![flaky, fresh];
    expected.sort();
    assert_eq!(failed_alert_tasks(&app), expected);
}

#[tokio::test]
async fn cancelling_a_run_withdraws_its_questions_and_their_notices() {
    let app = app();
    {
        // The engine owns runs; seed one the way it writes them.
        let db = crate::flows::store::open(app.services.decisions.path()).unwrap();
        db.execute_batch(
            "INSERT INTO sources VALUES ('h', '0123456789abcdef', 'deliver.star', '', 0);
             INSERT INTO runs (id, project, flow, entry, inputs, trigger, mode, status,
                 started_ms, updated_ms)
             VALUES ('r1', '0123456789abcdef', 'deliver', 'h', '{}', '{}', 'on', 'needs_you', 0, 0);",
        )
        .unwrap();
    }
    let inbox = Inbox::new(&app);
    let run = Actor::Run {
        flow: "deliver".into(),
        run: "r1".into(),
    };
    let request = AskRequest {
        asker: run.clone(),
        run: Some("r1".into()),
        idx: Some(3),
        thread: Some("run:r1:40".into()),
        about: vec![Reference::new(RefKind::Run, "r1")],
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    assert_eq!(asked.about[0].label, "flow:deliver#r1");
    assert_eq!(decision_notices(&app), vec![asked.id.clone()]);

    let withdrawn = inbox.withdraw_for_run("r1", Actor::Daemon).await.unwrap();
    assert_eq!(withdrawn.len(), 1);
    assert!(decision_notices(&app).is_empty());
    assert!(
        inbox
            .withdraw_for_run("r1", Actor::Daemon)
            .await
            .unwrap()
            .is_empty()
    );
}

/// Wait for a condition the owned change brings about in its own task.
async fn eventually(mut done: impl FnMut() -> bool) {
    for _ in 0..30_000 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    panic!("the condition never held");
}

#[tokio::test]
async fn an_answer_racing_a_delayed_ask_publication_leaves_no_stale_notice() {
    let app = app();
    let (reached, release) = crate::test_support::pause(&app.services.inbox.ask_pause);
    let asking = tokio::spawn({
        let app = app.clone();
        async move { Inbox::new(&app).ask(question("Deploy?"), Viewer::Any).await }
    });
    // Committed, its effects not yet published.
    reached.notified().await;
    let id = app.services.decisions.open().await.unwrap()[0].id.clone();
    let answering = tokio::spawn({
        let app = app.clone();
        async move {
            Inbox::new(&app)
                .answer(
                    &id,
                    Reply {
                        choice: "wait".into(),
                        comment: String::new(),
                        items: Vec::new(),
                    },
                )
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(
        !answering.is_finished(),
        "the answer waits for the ask's effects"
    );
    release.notify_one();
    asking.await.unwrap().unwrap();
    answering.await.unwrap().unwrap();
    assert!(decision_notices(&app).is_empty());
}

#[tokio::test]
async fn a_dropped_ask_request_still_publishes_its_effects() {
    let app = app();
    let (reached, release) = crate::test_support::pause(&app.services.inbox.ask_pause);
    let revision = app.services.inbox.signal.revision();
    let asking = tokio::spawn({
        let app = app.clone();
        async move { Inbox::new(&app).ask(question("Deploy?"), Viewer::Any).await }
    });
    reached.notified().await;
    // The request goes away after the commit, before the notice and push.
    asking.abort();
    assert!(asking.await.unwrap_err().is_cancelled());
    release.notify_one();
    eventually(|| decision_notices(&app).len() == 1).await;
    eventually(|| app.services.inbox.signal.revision() != revision).await;
}

#[tokio::test]
async fn startup_reconciles_persisted_notices_with_the_store() {
    let app = app();
    let notifications = &app.services.notifications;
    // A notice left in notifications.json for a decision that closed while it was saved.
    notifications.raise(
        &NotificationSettings::default(),
        NotificationDraft {
            kind: NotificationKind::Decision,
            session: String::new(),
            title: "stale".into(),
            body: String::new(),
            task_id: String::new(),
            decision: Some("0000000000000000".into()),
            about: Vec::new(),
            project: String::new(),
        },
    );
    // An open decision whose notice was never raised (a crash after the commit).
    let open = app
        .services
        .decisions
        .ask(question("Deploy?"), unix_ms())
        .await
        .value
        .unwrap();
    Inbox::new(&app).reconcile_notices().await.unwrap();
    assert_eq!(decision_notices(&app), vec![open.id.clone()]);
    // Repeating it changes nothing.
    Inbox::new(&app).reconcile_notices().await.unwrap();
    assert_eq!(decision_notices(&app), vec![open.id]);
}

#[tokio::test]
async fn questions_of_departed_agents_are_withdrawn_and_others_stay() {
    let identity = "aaaaaaaaaaaaaaaa";
    let app = crate::application::test_application(Config {
        projects: vec![ProjectCfg::at("one", "/tmp").with_id(P1)],
        // Stopped, under a new name: the identity is what counts.
        sessions: vec![crate::config::SessionCfg {
            name: "renamed".into(),
            project: "one".into(),
            state_id: identity.into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let asked_by = |id: &str| AskRequest {
        asker: Actor::Agent {
            id: id.into(),
            name: "old-name".into(),
        },
        ..question("Deploy?")
    };
    let inbox = Inbox::new(&app);
    let kept = inbox.ask(asked_by(identity), Viewer::Any).await.unwrap();
    let gone = inbox
        .ask(asked_by("bbbbbbbbbbbbbbbb"), Viewer::Any)
        .await
        .unwrap();
    let host = inbox.ask(question("Host's"), Viewer::Any).await.unwrap();
    // Each shows the name its agent has now, or had last. So does a notice raised late.
    let shown = |app: &Application| -> Vec<String> {
        let mut titles: Vec<String> = app
            .services
            .notifications
            .pending()
            .into_iter()
            .map(|view| view.title)
            .collect();
        titles.sort();
        titles
    };
    let titles = [
        "host asks: Host's",
        "old-name asks: Deploy?",
        "renamed asks: Deploy?",
    ];
    assert_eq!(shown(&app), titles);
    let content = inbox.read(None).await.unwrap().content.unwrap();
    let mut askers: Vec<String> = content.decisions.iter().map(|d| d.asker.label()).collect();
    askers.sort();
    assert_eq!(askers, ["host", "old-name", "renamed"]);

    // The first tick checks; later ticks check only after a departure, a config change
    // or an agent's ask.
    let first = inbox.asker_check_due().await.unwrap();
    inbox.asker_checked(first);
    assert!(inbox.asker_check_due().await.is_none());
    app.services.inbox.departures.mark();
    assert!(inbox.asker_check_due().await.is_some());

    let withdrawn = inbox.withdraw_orphans().await.unwrap();
    let ids: Vec<&str> = withdrawn.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, vec![gone.id.as_str()]);
    let mut open: Vec<String> = app
        .services
        .decisions
        .open()
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    open.sort();
    let mut expected = vec![kept.id, host.id];
    expected.sort();
    assert_eq!(open, expected);
    assert!(!decision_notices(&app).contains(&gone.id));
    // Repeated checks find nothing more.
    assert!(inbox.withdraw_orphans().await.unwrap().is_empty());
}

#[tokio::test]
async fn too_many_references_are_refused_before_any_lookup() {
    let app = app();
    let request = AskRequest {
        about: (0..=MAX_ABOUT)
            .map(|index| Reference::new(RefKind::Card, format!("XX-{index}")))
            .collect(),
        ..question("Deploy?")
    };
    let refused = Inbox::new(&app).ask(request, Viewer::Any).await;
    assert!(
        matches!(&refused, Err(DecisionError::Invalid(message)) if message.contains("at most")),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_late_answer_publishes_the_expiry_it_lost_to() {
    let app = app();
    let key = card(&app, "Ship").await;
    let inbox = Inbox::new(&app);
    let request = AskRequest {
        about: vec![Reference::parse(&format!("card:{key}")).unwrap()],
        deadline_ms: Some(unix_ms() + 1_500),
        default_choice: Some("wait".into()),
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1_600)).await;
    let late = inbox
        .answer(
            &asked.id,
            Reply {
                choice: "land".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await;
    assert!(matches!(
        late,
        Err(DecisionError::Closed(DecisionState::Expired))
    ));
    assert!(decision_notices(&app).is_empty());
    assert_eq!(
        card_activity(&app, &key).await.last().unwrap().1,
        "Decision “Deploy?” expired; the default answered: Wait"
    );
}

/// An agent ask in the inbox tests' project, as `identity`.
fn asked_by(identity: &str) -> AskRequest {
    AskRequest {
        asker: Actor::Agent {
            id: identity.into(),
            name: "gone".into(),
        },
        ..question("Deploy?")
    }
}

fn open_ids(decisions: Vec<Decision>) -> Vec<String> {
    decisions.into_iter().map(|decision| decision.id).collect()
}

#[tokio::test]
async fn an_ask_committed_after_its_agent_departed_is_withdrawn_on_the_next_tick() {
    let app = app();
    let inbox = Inbox::new(&app);
    // The agent is forgotten and a tick consumes the departure: nothing to withdraw yet.
    app.services.inbox.departures.mark();
    inbox.maintain(unix_ms()).await;
    // Its ask, delayed in reference lookup or behind the change lock, commits only now.
    let late = inbox
        .ask(asked_by("bbbbbbbbbbbbbbbb"), Viewer::Any)
        .await
        .unwrap();
    assert_eq!(
        open_ids(app.services.decisions.open().await.unwrap()),
        vec![late.id.clone()]
    );
    // No departure and no config change since, yet the next tick checks it.
    inbox.maintain(unix_ms()).await;
    assert!(app.services.decisions.open().await.unwrap().is_empty());
    assert!(decision_notices(&app).is_empty());
    // Host asks never make the check due.
    inbox.ask(question("Host's"), Viewer::Any).await.unwrap();
    assert!(inbox.asker_check_due().await.is_none());
}

#[tokio::test]
async fn failed_reconciliation_and_asker_checks_are_retried_on_later_ticks() {
    let app = app();
    let inbox = Inbox::new(&app);
    // An orphan, and an open decision whose notice was never raised (both committed
    // straight to the store, as before a crash).
    let orphan = app
        .services
        .decisions
        .ask(asked_by("bbbbbbbbbbbbbbbb"), unix_ms())
        .await
        .value
        .unwrap();
    // A notice persisted for a decision that is no longer open.
    app.services.notifications.raise(
        &NotificationSettings::default(),
        NotificationDraft {
            kind: NotificationKind::Decision,
            session: String::new(),
            title: "stale".into(),
            body: String::new(),
            task_id: String::new(),
            decision: Some("0000000000000000".into()),
            about: Vec::new(),
            project: String::new(),
        },
    );

    // The first tick's reconciliation and asker check both fail to read the store.
    app.services
        .decisions
        .failing_reads
        .store(2, std::sync::atomic::Ordering::Release);
    inbox.maintain(unix_ms()).await;
    assert_eq!(decision_notices(&app), vec!["0000000000000000".to_owned()]);
    assert_eq!(
        open_ids(app.services.decisions.open().await.unwrap()),
        vec![orphan.id.clone()]
    );

    // The next tick retries both, with no departure or config change in between.
    inbox.maintain(unix_ms()).await;
    assert!(decision_notices(&app).is_empty());
    assert!(app.services.decisions.open().await.unwrap().is_empty());
    // Done: later ticks neither reconcile nor check again.
    assert!(inbox.asker_check_due().await.is_none());
}

#[tokio::test]
async fn agents_name_cards_only_on_boards_they_may_read() {
    let app = app();
    let key = card(&app, "Secret plan").await;
    let inbox = Inbox::new(&app);
    let request = || AskRequest {
        about: vec![Reference::new(RefKind::Card, key.clone())],
        ..question("Deploy?")
    };
    const OTHER: &str = "fedcba9876543210";
    let ask_as = |permissions: crate::config::AgentPermissions, project: &'static str| {
        let request = request();
        let inbox = &inbox;
        async move {
            inbox
                .ask(
                    request,
                    Viewer::Agent {
                        identity: "x",
                        permissions: &permissions,
                        project,
                    },
                )
                .await
        }
    };
    let defaults = crate::config::AgentPermissions::default;
    let off = crate::config::AgentPermissions {
        board_access: crate::config::BoardAccess::Off,
        ..defaults()
    };
    // Board access off, or another project's board: the card answers as missing, title unread.
    for (denied, project) in [(off, P1), (defaults(), OTHER)] {
        let refused = ask_as(denied, project).await;
        assert!(
            matches!(&refused, Err(DecisionError::Invalid(message))
                if message == &format!("No card `{key}` in this project.")),
            "{refused:?}"
        );
    }
    assert!(app.services.decisions.open().await.unwrap().is_empty());
    // Reading every board, or the default own board, shows it.
    let granted = crate::config::AgentPermissions {
        board_access: crate::config::BoardAccess::Read,
        boards: crate::config::BoardScope::All,
        ..defaults()
    };
    for (allowed, project) in [(granted, OTHER), (defaults(), P1)] {
        let asked = ask_as(allowed, project).await.unwrap();
        assert_eq!(asked.about[0].label, "Secret plan");
    }
}

#[tokio::test]
async fn answers_whose_card_activity_was_lost_are_replayed_once_after_a_restart() {
    let app = app();
    let key = card(&app, "Ship").await;
    let inbox = Inbox::new(&app);
    // The same card twice: one row per answer all the same.
    let about = || AskRequest {
        about: vec![
            Reference::new(RefKind::Card, key.clone()),
            Reference::new(RefKind::Card, key.clone()),
        ],
        ..question("Deploy?")
    };
    let land = || Reply {
        choice: "land".into(),
        comment: String::new(),
        items: Vec::new(),
    };
    let lost = inbox.ask(about(), Viewer::Any).await.unwrap();
    let kept = inbox.ask(about(), Viewer::Any).await.unwrap();
    // One answer is recorded normally; the other commits and the daemon dies before its
    // card write (a failed board write leaves the same state).
    inbox.answer(&kept.id, land()).await.unwrap();
    app.services
        .decisions
        .answer(&lost.id, land(), unix_ms())
        .await
        .value
        .unwrap();
    let answers = |activity: Vec<(String, String)>| {
        activity
            .into_iter()
            .filter(|(_, text)| text == "Answered “Deploy?”: Land it")
            .count()
    };
    assert_eq!(answers(card_activity(&app, &key).await), 1);

    // The first tick after the restart replays both; only the lost one writes.
    inbox.maintain(unix_ms()).await;
    assert_eq!(answers(card_activity(&app, &key).await), 2);
    assert!(decision_notices(&app).is_empty());
    // Replaying again writes nothing.
    inbox.reconcile().await.unwrap();
    assert_eq!(answers(card_activity(&app, &key).await), 2);
}

#[tokio::test]
async fn an_answer_reaches_its_card_after_two_prefix_changes() {
    let app = app();
    let key = card(&app, "Ship").await;
    let inbox = Inbox::new(&app);
    let request = AskRequest {
        about: vec![Reference::new(RefKind::Card, key)],
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    let projects = vec![(P1.to_owned(), "one".to_owned())];
    for prefix in ["AA", "BB"] {
        let rename = BoardEdit {
            board: P1.into(),
            action: "set-prefix".into(),
            text: prefix.into(),
            ..Default::default()
        };
        app.services
            .boards
            .run(projects.clone(), Some((rename, "host".into())))
            .await
            .unwrap();
    }
    // The board now knows the card as BB-n, and only AA-n besides: not the asked key.
    let catalog = app.services.boards.run(projects, None).await.unwrap();
    let current = catalog.boards[0].columns[0].cards[0].key.clone();
    assert!(current.starts_with("BB-"), "{current}");
    inbox
        .answer(
            &asked.id,
            Reply {
                choice: "land".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        card_activity(&app, &current).await.last().unwrap().1,
        "Answered “Deploy?”: Land it"
    );
}

#[tokio::test]
async fn a_card_write_failing_during_a_replay_is_retried_on_the_next_tick() {
    let app = app();
    let key = card(&app, "Ship").await;
    let request = AskRequest {
        about: vec![Reference::new(RefKind::Card, key.clone())],
        ..question("Deploy?")
    };
    let asked = Inbox::new(&app).ask(request, Viewer::Any).await.unwrap();
    let answered = |activity: Vec<(String, String)>| {
        activity
            .iter()
            .filter(|(_, text)| text == "Answered “Deploy?”: Land it")
            .count()
    };

    // The startup replay reads its page (nothing answered yet) and waits.
    let (reached, release) = crate::test_support::pause(&app.services.inbox.replay_pause);
    let tick = tokio::spawn({
        let app = app.clone();
        async move { Inbox::new(&app).maintain(unix_ms()).await }
    });
    reached.notified().await;
    // Meanwhile the answer commits and its card write fails.
    app.services
        .boards
        .failing_decision_writes
        .store(1, std::sync::atomic::Ordering::Release);
    Inbox::new(&app)
        .answer(
            &asked.id,
            Reply {
                choice: "land".into(),
                comment: String::new(),
                items: Vec::new(),
            },
        )
        .await
        .unwrap();
    release.notify_one();
    tick.await.unwrap();
    assert_eq!(answered(card_activity(&app, &key).await), 0);

    // The replay succeeded, but on a snapshot from before the answer: the next tick
    // replays again and writes it once.
    Inbox::new(&app).maintain(unix_ms()).await;
    assert_eq!(answered(card_activity(&app, &key).await), 1);
    Inbox::new(&app).maintain(unix_ms()).await;
    assert_eq!(answered(card_activity(&app, &key).await), 1);
}

#[tokio::test]
async fn a_flow_or_run_an_agent_may_not_read_answers_like_a_missing_one() {
    use crate::config::{AgentPermissions, ProjectScope};
    const OTHER: &str = "fedcba9876543210";
    let app = crate::application::test_application(Config {
        projects: vec![
            ProjectCfg::at("one", "/tmp").with_id(P1),
            ProjectCfg::at("two", "/tmp").with_id(OTHER),
        ],
        ..Default::default()
    });
    crate::application::flows::Flows::new(&app)
        .save(
            &crate::flows::access::Caller::Host,
            crate::application::flows::SaveRequest {
                project: "one".into(),
                name: "deliver".into(),
                text: "def main():\n    return 1\n\nflow(name=\"M\", on=start(), main=main)\n"
                    .into(),
                test_text: None,
                base_hash: None,
                base_tests_hash: None,
            },
        )
        .await
        .unwrap();
    {
        // The engine owns runs; seed one the way it writes them.
        let db = crate::flows::store::open(app.services.decisions.path()).unwrap();
        db.execute_batch(
            "INSERT INTO sources VALUES ('h', '0123456789abcdef', 'deliver.star', '', 0);
             INSERT INTO runs (id, project, flow, entry, inputs, trigger, mode, status,
                 started_ms, updated_ms)
             VALUES ('r1', '0123456789abcdef', 'deliver', 'h', '{}', '{}', 'on', 'running', 0, 0);",
        )
        .unwrap();
    }
    let inbox = Inbox::new(&app);
    async fn ask(
        inbox: &Inbox<'_>,
        reference: &str,
        viewer: Viewer<'_>,
    ) -> Result<Decision, DecisionError> {
        let request = AskRequest {
            // `flow:` is not a wire reference (flow approvals name flows), so build it.
            about: vec![match reference.split_once(':').unwrap() {
                ("flow", id) => Reference::new(RefKind::Flow, id),
                _ => Reference::parse(reference).unwrap(),
            }],
            ..question("Deploy?")
        };
        inbox.ask(request, viewer).await
    }
    let refusal = |result: Result<Decision, DecisionError>| match result {
        Err(DecisionError::Invalid(message)) => message,
        other => panic!("not refused as missing: {other:?}"),
    };
    let with = |flows| AgentPermissions {
        flows,
        ..Default::default()
    };
    let (deny, allow) = (with(ProjectScope::Deny), with(ProjectScope::Project));
    let agent = |permissions, project| Viewer::Agent {
        identity: "a",
        permissions,
        project,
    };
    let flow = format!("flow:{P1}/deliver");

    // Denied: the saved flow and the known run answer word for word like missing ones.
    for (present, absent) in [
        (flow.as_str(), "flow:0123456789abcdef/nope"),
        ("run:r1", "run:nope"),
    ] {
        assert_eq!(
            refusal(ask(&inbox, present, agent(&deny, P1)).await)
                .replace(present.split_once(':').unwrap().1, "ID"),
            refusal(ask(&inbox, absent, agent(&deny, P1)).await)
                .replace(absent.split_once(':').unwrap().1, "ID"),
            "{present}"
        );
        // An agent of another project reads nothing here either.
        refusal(ask(&inbox, present, agent(&allow, OTHER)).await);
    }

    // Allowed: it reads its project's flows and runs.
    let asked = ask(&inbox, &flow, agent(&allow, P1)).await.unwrap();
    assert_eq!(asked.about[0].label, "deliver");
    let asked = ask(&inbox, "run:r1", agent(&allow, P1)).await.unwrap();
    assert_eq!(asked.about[0].label, "flow:deliver#r1");
}

/// The time of the card's activity row with `text`.
async fn activity_time(app: &Application, key: &str, text: &str) -> Option<i64> {
    let catalog = app
        .services
        .boards
        .read(
            vec![(P1.to_owned(), "one".to_owned())],
            crate::application::boards::Read {
                cards: vec![key.to_owned()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    catalog.boards[0].columns[0].cards[0]
        .activity
        .iter()
        .find(|entry| entry.text == text)
        .map(|entry| entry.timestamp_ms)
}

#[tokio::test]
async fn card_activity_is_dated_when_the_answer_took_effect() {
    let app = app();
    let key = card(&app, "Ship").await;
    let inbox = Inbox::new(&app);

    // A deadline that passed long before the tick that notices it (the daemon was down).
    let now = unix_ms();
    let timed = AskRequest {
        about: vec![Reference::new(RefKind::Card, key.clone())],
        deadline_ms: Some(now + 60_000),
        default_choice: Some("wait".into()),
        ..question("Merge?")
    };
    inbox.ask(timed, Viewer::Any).await.unwrap();
    inbox.expire_due(now + 3_600_000).await.unwrap();
    assert_eq!(
        activity_time(
            &app,
            &key,
            "Decision “Merge?” expired; the default answered: Wait"
        )
        .await,
        Some(i64::try_from(now + 60_000).unwrap())
    );

    // An answer whose card write failed, replayed by a later tick.
    let request = AskRequest {
        about: vec![Reference::new(RefKind::Card, key.clone())],
        ..question("Deploy?")
    };
    let asked = inbox.ask(request, Viewer::Any).await.unwrap();
    app.services
        .boards
        .failing_decision_writes
        .store(1, std::sync::atomic::Ordering::Release);
    let land = Reply {
        choice: "land".into(),
        comment: String::new(),
        items: Vec::new(),
    };
    let answered = inbox.answer(&asked.id, land).await.unwrap();
    let at_ms = answered.answer.unwrap().at_ms;
    assert_eq!(
        activity_time(&app, &key, "Answered “Deploy?”: Land it").await,
        None
    );
    // Later: the replay is written well after the answer.
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    inbox.maintain(unix_ms()).await;
    assert_eq!(
        activity_time(&app, &key, "Answered “Deploy?”: Land it").await,
        Some(i64::try_from(at_ms).unwrap())
    );
}
