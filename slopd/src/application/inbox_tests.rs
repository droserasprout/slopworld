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
    assert!(matches!(
        inbox.ask(request(), Viewer::Agent("z")).await,
        Err(DecisionError::Invalid(_))
    ));
    let asked = inbox.ask(request(), Viewer::Agent("x")).await.unwrap();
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
async fn failed_task_alerts_resolve_when_the_task_is_reopened_or_removed() {
    let app = app();
    let tasks = || app.sessions.task_store();
    let mut failed = Vec::new();
    for body in ["one", "two"] {
        let task = tasks()
            .create_task("host".into(), "worker".into(), body.into())
            .await
            .unwrap();
        tasks()
            .update_task_async(
                "worker",
                "worker",
                &task.id,
                crate::tasks::Status::Failed,
                None,
            )
            .await
            .unwrap();
        app.sessions
            .notify_task(&tasks().task_any_async(&task.id).await.unwrap().unwrap())
            .await;
        failed.push(task.id);
    }
    let alerts = || app.services.notifications.failed_task_alerts();
    assert_eq!(alerts().len(), 1, "one pending entry per session and kind");
    let pending = alerts().remove(0);
    let inbox = Inbox::new(&app);

    // Still failed: the alert stays, tick after tick.
    inbox.resolve_task_alerts().await;
    inbox.resolve_task_alerts().await;
    assert_eq!(alerts(), vec![pending.clone()]);

    // Reopened by a follow-up.
    let reopened = pending.clone();
    tasks()
        .run(move |tasks| tasks.reopen_for_followup(&reopened, "worker", "host"))
        .await
        .unwrap();
    inbox.resolve_task_alerts().await;
    assert!(alerts().is_empty());

    // Removed by its sender.
    let other = failed.iter().find(|id| **id != pending).unwrap().clone();
    app.sessions
        .notify_task(&tasks().task_any_async(&other).await.unwrap().unwrap())
        .await;
    assert_eq!(alerts(), vec![other.clone()]);
    tasks()
        .remove_task_async("host", &other, false)
        .await
        .unwrap();
    inbox.resolve_task_alerts().await;
    assert!(alerts().is_empty());
}

#[tokio::test]
async fn cancelling_a_run_withdraws_its_questions_and_their_notices() {
    let app = app();
    {
        // The engine owns runs; seed one the way it writes them.
        let db = crate::flows::store::open(app.services.decisions.path()).unwrap();
        db.execute_batch(
            "INSERT INTO sources VALUES ('h', '0123456789abcdef', 'deliver.star', '', 0);
             INSERT INTO runs (id, project, flow, entry, inputs, trigger, owner, mode, status,
                 started_ms, updated_ms)
             VALUES ('r1', '0123456789abcdef', 'deliver', 'h', '{}', '{}', '{}', 'on', 'needs_you', 0, 0);",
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
