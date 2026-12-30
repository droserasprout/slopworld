use super::*;
use tokio::sync::broadcast::Receiver;

fn draft(kind: NotificationKind, session: &str) -> NotificationDraft {
    NotificationDraft {
        kind,
        session: session.into(),
        title: format!("{session} title"),
        body: String::new(),
        task_id: String::new(),
        decision: None,
        about: Vec::new(),
        project: String::new(),
    }
}

fn drain(events: &mut Receiver<Arc<super::super::EventMessage>>) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv().ok())
        .map(|message| message.event().clone())
        .collect()
}

fn pending_sessions(events: &[Event]) -> Option<Vec<(String, NotificationKind)>> {
    events.iter().rev().find_map(|event| match event {
        Event::Attention { pending } => Some(
            pending
                .iter()
                .map(|view| (view.session.clone(), view.kind))
                .collect(),
        ),
        _ => None,
    })
}

#[test]
fn completions_are_shown_without_persisting() {
    let publisher = EventPublisher::new(16);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    let settings = NotificationSettings::default();

    notifications.raise(&settings, draft(NotificationKind::TurnEnded, "a"));
    notifications.raise(&settings, draft(NotificationKind::TaskDone, "a"));

    let events = drain(&mut events);
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| matches!(
        event,
        Event::Notification { notification } if !notification.persistent && notification.in_app && notification.os
    )));
    assert!(notifications.pending().is_empty());
}

#[test]
fn waiting_events_persist_and_replace_their_own_kind_per_session() {
    let publisher = EventPublisher::new(16);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    let settings = NotificationSettings::default();

    let first = notifications.raise(&settings, draft(NotificationKind::NeedsInput, "a"));
    notifications.raise(&settings, draft(NotificationKind::SessionDied, "a"));
    let newer = notifications.raise(&settings, draft(NotificationKind::NeedsInput, "a"));
    notifications.raise(&settings, draft(NotificationKind::TaskFailed, "b"));

    assert_ne!(first, newer);
    let events = drain(&mut events);
    assert_eq!(
        pending_sessions(&events).unwrap(),
        vec![
            ("a".into(), NotificationKind::SessionDied),
            ("a".into(), NotificationKind::NeedsInput),
            ("b".into(), NotificationKind::TaskFailed),
        ]
    );
    assert_eq!(notifications.pending()[1].id, newer.unwrap());
}

#[test]
fn settings_choose_channels_and_disable_events() {
    let publisher = EventPublisher::new(16);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    let settings = NotificationSettings {
        needs_input: NotifyChannels {
            in_app: false,
            os: true,
        },
        session_died: NotifyChannels {
            in_app: false,
            os: false,
        },
        ..NotificationSettings::default()
    };

    assert!(
        notifications
            .raise(&settings, draft(NotificationKind::SessionDied, "a"))
            .is_none()
    );
    assert!(
        notifications
            .raise(&settings, draft(NotificationKind::NeedsInput, "a"))
            .is_some()
    );

    // Without the in-app channel there is no badge, so nothing persists.
    let events = drain(&mut events);
    assert!(pending_sessions(&events).is_none());
    assert!(matches!(
        events.as_slice(),
        [Event::Notification { notification }] if !notification.in_app && notification.os && !notification.persistent
    ));
}

#[test]
fn dismissal_and_session_clearing_publish_only_real_changes() {
    let publisher = EventPublisher::new(16);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    let settings = NotificationSettings::default();
    let input = notifications
        .raise(&settings, draft(NotificationKind::NeedsInput, "a"))
        .unwrap();
    notifications.raise(&settings, draft(NotificationKind::SessionDied, "a"));
    notifications.raise(&settings, draft(NotificationKind::TaskFailed, "b"));
    drain(&mut events);

    notifications.dismiss(&[input], None);
    assert_eq!(
        pending_sessions(&drain(&mut events)).unwrap(),
        vec![
            ("a".into(), NotificationKind::SessionDied),
            ("b".into(), NotificationKind::TaskFailed),
        ]
    );

    notifications.dismiss(&[input], Some("missing"));
    assert!(drain(&mut events).is_empty());

    notifications.clear_kinds("b", &[NotificationKind::NeedsInput]);
    assert!(drain(&mut events).is_empty());

    let removed = notifications.dismiss(&[], Some("a"));
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].kind, NotificationKind::SessionDied);
    assert_eq!(
        pending_sessions(&drain(&mut events)).unwrap(),
        vec![("b".into(), NotificationKind::TaskFailed)]
    );
}

#[test]
fn open_inbox_entries_are_never_evicted() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let settings = NotificationSettings::default();
    for index in 0..70 {
        notifications.raise(
            &settings,
            draft(NotificationKind::NeedsInput, &format!("s{index}")),
        );
        notifications.raise(
            &settings,
            NotificationDraft {
                decision: Some(format!("d{index}")),
                about: Vec::new(),
                project: String::new(),
                ..draft(NotificationKind::Decision, "")
            },
        );
    }
    let pending = notifications.pending();
    assert_eq!(pending.len(), 140);
    assert_eq!(pending[0].session, "s0");
    assert_eq!(pending[1].decision.as_deref(), Some("d0"));
}

#[test]
fn the_last_focused_connection_owns_system_notifications_until_it_leaves() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let (a, b) = (ConnectionId::next(), ConnectionId::next());
    assert!(notifications.delivers_os(a) && notifications.delivers_os(b));

    notifications.focus(a, true, true);
    assert!(notifications.delivers_os(a) && !notifications.delivers_os(b));

    // Blurring keeps ownership: the user left the window, which is when alerts matter.
    notifications.focus(a, false, true);
    assert!(notifications.delivers_os(a));

    notifications.focus(b, true, true);
    notifications.disconnected(a);
    assert!(!notifications.delivers_os(a) && notifications.delivers_os(b));

    notifications.disconnected(b);
    assert!(notifications.delivers_os(a) && notifications.delivers_os(b));
}

#[test]
fn a_client_that_cannot_show_system_notifications_never_takes_them_from_one_that_can() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let (desktop, phone) = (ConnectionId::next(), ConnectionId::next());
    notifications.focus(desktop, true, true);
    notifications.focus(desktop, false, true);

    // The phone is focused later, but it would drop every system notification.
    notifications.focus(phone, true, false);
    assert!(notifications.delivers_os(desktop) && !notifications.delivers_os(phone));

    // Repeated reports and the owner's own blur change nothing.
    notifications.focus(phone, true, false);
    notifications.focus(desktop, false, true);
    assert!(notifications.delivers_os(desktop) && !notifications.delivers_os(phone));
}

#[test]
fn an_owner_that_loses_permission_hands_ownership_back() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let (a, b, c) = (
        ConnectionId::next(),
        ConnectionId::next(),
        ConnectionId::next(),
    );
    // b can notify but was never focused; it is kept as the last resort.
    notifications.focus(b, false, true);
    notifications.focus(a, true, true);
    notifications.focus(c, true, true);
    assert!(notifications.delivers_os(c) && !notifications.delivers_os(a));

    notifications.focus(c, true, false);
    assert!(notifications.delivers_os(a) && !notifications.delivers_os(c));
    notifications.focus(a, false, false);
    assert!(notifications.delivers_os(b) && !notifications.delivers_os(a));

    // With nobody able to notify, every client may try.
    notifications.focus(b, false, false);
    assert!(notifications.delivers_os(a) && notifications.delivers_os(c));
}

#[test]
fn only_the_owner_leaving_releases_system_notifications() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let (a, b, c) = (
        ConnectionId::next(),
        ConnectionId::next(),
        ConnectionId::next(),
    );
    notifications.focus(a, true, true);
    notifications.focus(b, true, true);

    // Another connection leaving, twice, or one never seen, changes nothing.
    notifications.disconnected(a);
    notifications.disconnected(a);
    notifications.disconnected(c);
    assert!(notifications.delivers_os(b) && !notifications.delivers_os(c));

    notifications.disconnected(b);
    assert!(notifications.delivers_os(c));
}

#[test]
fn an_owner_that_reconnects_blurred_keeps_system_notifications_from_a_stale_tab() {
    let notifications = Notifications::new(EventPublisher::new(4));
    let (stale_tab, desktop) = (ConnectionId::next(), ConnectionId::next());
    notifications.focus(stale_tab, true, true);
    notifications.focus(stale_tab, false, true);
    notifications.focus(desktop, true, true);
    notifications.focus(desktop, false, true);

    // Suspend, a network blip or a daemon restart: the owner's socket goes away and
    // comes back under a new id, still blurred, repeating its last state.
    notifications.disconnected(desktop);
    assert!(notifications.delivers_os(stale_tab));
    let resumed = ConnectionId::next();
    notifications.focus(resumed, false, true);
    assert!(notifications.delivers_os(resumed) && !notifications.delivers_os(stale_tab));
}

#[test]
fn pending_notifications_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notifications.json");
    let settings = NotificationSettings::default();

    let first = persisted(path.clone());
    let input = first
        .raise(&settings, draft(NotificationKind::NeedsInput, "a"))
        .unwrap();
    first.raise(&settings, draft(NotificationKind::TaskFailed, "b"));
    // Shown-only notifications are not kept.
    first.raise(&settings, draft(NotificationKind::TurnEnded, "c"));
    first.dismiss(&[input], None);
    assert!(first.flush(std::time::Duration::from_secs(10)));

    let restarted = persisted(path.clone());
    let pending = restarted.pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, NotificationKind::TaskFailed);
    // Ids continue past the stored ones, so a client never confuses old and new.
    let next = restarted
        .raise(&settings, draft(NotificationKind::NeedsInput, "a"))
        .unwrap();
    assert!(next > pending[0].id);
    // Settled first, so this save cannot replace the broken file below.
    assert!(restarted.flush(std::time::Duration::from_secs(10)));

    std::fs::write(&path, "not json").unwrap();
    assert!(persisted(path).pending().is_empty());
}

fn persisted(path: std::path::PathBuf) -> Notifications {
    let events = EventPublisher::new(4);
    let inbox = Arc::new(InboxSignal::new(events.clone(), Arc::default()));
    Notifications::persisted(path, events, inbox)
}

fn decision_draft(decision: &str, session: &str) -> NotificationDraft {
    NotificationDraft {
        decision: Some(decision.into()),
        about: Vec::new(),
        project: String::new(),
        ..draft(NotificationKind::Decision, session)
    }
}

#[test]
fn a_rename_changes_the_inbox_even_without_a_notice() {
    let publisher = EventPublisher::new(8);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    // The user turned decision notices off; the question itself still names its asker.
    notifications.rename_session("alice", "carol");
    assert!(
        drain(&mut events)
            .iter()
            .any(|event| matches!(event, Event::InboxChanged { .. }))
    );
}

#[test]
fn decision_notices_are_one_per_decision_and_leave_only_with_it() {
    let publisher = EventPublisher::new(32);
    let mut events = publisher.subscribe();
    let notifications = Notifications::new(publisher);
    let settings = NotificationSettings::default();
    // Two decisions of one asker both stay pending.
    notifications.raise(&settings, decision_draft("d1", "alice"));
    notifications.raise(&settings, decision_draft("d2", "alice"));
    notifications.raise(&settings, draft(NotificationKind::NeedsInput, "alice"));
    assert_eq!(notifications.pending().len(), 3);
    assert!(
        drain(&mut events)
            .iter()
            .any(|event| matches!(event, Event::InboxChanged { .. })),
        "a pending change is an Inbox change"
    );

    // Dismissing the session (what attendance sends today) leaves decision notices.
    notifications.dismiss(&[], Some("alice"));
    let kinds: Vec<(NotificationKind, Option<String>)> = notifications
        .pending()
        .into_iter()
        .map(|view| (view.kind, view.decision))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (NotificationKind::Decision, Some("d1".to_owned())),
            (NotificationKind::Decision, Some("d2".to_owned())),
        ]
    );
    notifications.resolve_decision("d1");
    assert_eq!(notifications.pending().len(), 1);
    // Its own id does not dismiss it either; an alert's id beside it still does.
    let decision = notifications.pending()[0].id;
    let alert = notifications
        .raise(&settings, draft(NotificationKind::NeedsInput, "bob"))
        .unwrap();
    let removed = notifications.dismiss(&[decision, alert], None);
    assert_eq!(
        removed.iter().map(|view| view.id).collect::<Vec<_>>(),
        vec![alert]
    );
    assert_eq!(
        notifications
            .pending()
            .into_iter()
            .map(|view| view.decision)
            .collect::<Vec<_>>(),
        vec![Some("d2".to_owned())]
    );
    notifications.resolve_decision("d2");
    assert!(notifications.pending().is_empty());
}

#[test]
fn a_renamed_sessions_entries_follow_it() {
    let notifications = Notifications::new(EventPublisher::new(16));
    let settings = NotificationSettings::default();
    notifications.raise(&settings, draft(NotificationKind::SessionDied, "old"));
    notifications.raise(&settings, draft(NotificationKind::NeedsInput, "other"));
    notifications.rename_session("old", "new");
    // A new session under the old name clears nothing of the renamed one's.
    notifications.clear_kinds("old", &[NotificationKind::SessionDied]);
    let sessions = || {
        notifications
            .pending()
            .into_iter()
            .map(|view| view.session)
            .collect::<Vec<_>>()
    };
    assert_eq!(sessions(), vec!["new".to_owned(), "other".to_owned()]);
    notifications.clear_kinds("new", &[NotificationKind::SessionDied]);
    assert_eq!(sessions(), vec!["other".to_owned()]);
}

#[test]
fn failed_task_alerts_are_one_per_task_and_resolve_by_entry() {
    let notifications = Notifications::new(EventPublisher::new(16));
    let settings = NotificationSettings::default();
    let fail = |session: &str, task: &str| {
        notifications
            .raise(
                &settings,
                NotificationDraft {
                    task_id: task.into(),
                    ..draft(NotificationKind::TaskFailed, session)
                },
            )
            .unwrap()
    };
    // Two failures of one worker session stay two alerts.
    let first = fail("a", "t1");
    let second = fail("a", "t2");
    fail("c", "");
    assert_eq!(
        notifications.failed_task_alerts(),
        vec![(first, "t1".to_owned()), (second, "t2".to_owned())]
    );
    // The same task failing again replaces its own alert under a new id.
    let again = fail("a", "t2");
    notifications.resolve_ids(&[second]);
    let left: Vec<(String, u64)> = notifications
        .pending()
        .into_iter()
        .map(|view| (view.task_id, view.id))
        .collect();
    assert_eq!(
        left,
        vec![
            ("t1".into(), first),
            (String::new(), left[1].1),
            ("t2".into(), again)
        ],
        "an entry raised after the check survives its resolution"
    );
    notifications.resolve_ids(&[first]);
    assert_eq!(
        notifications.failed_task_alerts(),
        vec![(again, "t2".to_owned())]
    );
}

#[test]
fn what_flows_report_stays_until_dismissed_and_only_the_oldest_past_the_cap_leave() {
    let notifications = Notifications::new(EventPublisher::new(16));
    let settings = NotificationSettings::default();
    let failed = notifications
        .raise(&settings, draft(NotificationKind::SessionDied, "a"))
        .unwrap();
    let raise_past_cap = |kind| -> Vec<u64> {
        (0..MAX_FROM_FLOWS + 2)
            .map(|_| notifications.raise(&settings, draft(kind, "")).unwrap())
            .collect()
    };
    let notices = raise_past_cap(NotificationKind::FlowNotice);
    let failures = raise_past_cap(NotificationKind::FlowFailed);
    let pending: Vec<u64> = notifications.pending().iter().map(|view| view.id).collect();
    assert_eq!(pending[0], failed, "no other alert is evicted");
    // Each kind has its own cap: failures do not push notices out.
    assert_eq!(pending[1..], [&notices[2..], &failures[2..]].concat());

    notifications.dismiss(&[failures[2]], None);
    assert!(!notifications.pending().iter().any(|v| v.id == failures[2]));
}
