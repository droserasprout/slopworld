use super::*;

fn sessions() -> Arc<EventMessage> {
    EventMessage::new(Event::Sessions { sessions: vec![] })
}

fn projects() -> Arc<EventMessage> {
    EventMessage::new(Event::Projects {
        projects: vec![],
        checkouts: vec![],
        revision: 0,
    })
}

async fn next_control(outbox: &Outbox) -> Arc<EventMessage> {
    let next = tokio::time::timeout(Duration::from_secs(20), outbox.next(Instant::now()))
        .await
        .unwrap();
    match next {
        Outgoing::Control(event) => event,
        Outgoing::Frames(_) => panic!("expected a control event"),
    }
}

#[tokio::test]
async fn a_behind_socket_keeps_only_the_latest_session_list_and_never_closes_for_lists() {
    let outbox = Outbox::default();
    let mut latest = sessions();
    for _ in 0..=QUEUED_CONTROL_EVENTS * 2 {
        latest = sessions();
        assert!(outbox.control(Arc::clone(&latest)));
    }
    {
        let queue = outbox.queue();
        assert_eq!(queue.items.len(), 1);
        assert_eq!(queue.controls, 1);
    }
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &latest));
    assert!(outbox.queue().items.is_empty());
    assert_eq!(outbox.queue().controls, 0);
}

#[tokio::test]
async fn a_newer_session_list_takes_the_waiting_ones_place_ahead_of_later_events() {
    let outbox = Outbox::default();
    let catalog = projects();
    let newer = sessions();
    assert!(outbox.control(sessions()));
    assert!(outbox.control(Arc::clone(&catalog)));
    assert!(outbox.control(Arc::clone(&newer)));
    assert_eq!(outbox.queue().controls, 2);
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &newer));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &catalog));
}

#[tokio::test]
async fn a_session_list_already_taken_by_the_writer_is_not_replaced() {
    let outbox = Outbox::default();
    let first = sessions();
    let second = sessions();
    assert!(outbox.control(Arc::clone(&first)));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &first));
    assert!(outbox.control(Arc::clone(&second)));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &second));
}

#[tokio::test]
async fn other_control_events_still_queue_in_order_up_to_the_limit() {
    let outbox = Outbox::default();
    for _ in 0..QUEUED_CONTROL_EVENTS {
        assert!(outbox.control(projects()));
    }
    assert!(!outbox.control(projects()));
    // With no list waiting to absorb it, a list counts against the limit like any event.
    assert!(!outbox.control(sessions()));
}

fn titles(moved: &[(&str, &str)]) -> Arc<EventMessage> {
    EventMessage::new(Event::SessionTitles {
        titles: moved
            .iter()
            .map(|(name, title)| crate::session::SessionTitle {
                name: (*name).into(),
                run_id: 1,
                title: (*title).into(),
                host: false,
            })
            .collect(),
    })
}

fn title_pairs(event: &EventMessage) -> Vec<(String, String)> {
    match event.event() {
        Event::SessionTitles { titles } => titles
            .iter()
            .map(|t| (t.name.clone(), t.title.clone()))
            .collect(),
        other => panic!("expected a title delta, got {other:?}"),
    }
}

#[tokio::test]
async fn a_behind_socket_merges_title_deltas_into_one_with_the_newest_title_per_session() {
    let outbox = Outbox::default();
    for step in 0..=QUEUED_CONTROL_EVENTS * 2 {
        assert!(outbox.control(titles(&[("a", &format!("a{step}"))])));
    }
    assert!(outbox.control(titles(&[("b", "b0")])));
    assert_eq!(outbox.queue().controls, 1);
    let last = format!("a{}", QUEUED_CONTROL_EVENTS * 2);
    assert_eq!(
        title_pairs(&*next_control(&outbox).await),
        [("a".into(), last), ("b".into(), "b0".into())]
    );
    assert_eq!(outbox.queue().controls, 0);
}

#[tokio::test]
async fn a_session_list_drops_the_title_deltas_queued_after_the_list_it_replaces() {
    let outbox = Outbox::default();
    let earlier = titles(&[("a", "before")]);
    let catalog = projects();
    let newer = sessions();
    // A delta waiting before the list survives it: a newer list takes the older one's
    // place and drops only what follows it.
    assert!(outbox.control(Arc::clone(&earlier)));
    assert!(outbox.control(sessions()));
    assert!(outbox.control(Arc::clone(&catalog)));
    assert!(outbox.control(Arc::clone(&newer)));
    assert_eq!(outbox.queue().controls, 3);
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &earlier));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &newer));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &catalog));
    assert_eq!(outbox.queue().controls, 0);

    // A delta queued after the older list is older than the newer list, which
    // carries every title.
    assert!(outbox.control(sessions()));
    assert!(outbox.control(titles(&[("a", "stale")])));
    assert!(outbox.control(Arc::clone(&catalog)));
    assert!(outbox.control(Arc::clone(&newer)));
    assert_eq!(outbox.queue().controls, 2);
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &newer));
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &catalog));
    assert_eq!(outbox.queue().controls, 0);
}

#[tokio::test]
async fn a_title_delta_never_merges_ahead_of_a_waiting_list() {
    let outbox = Outbox::default();
    let list = sessions();
    assert!(outbox.control(titles(&[("a", "old"), ("b", "old")])));
    assert!(outbox.control(Arc::clone(&list)));
    assert!(outbox.control(titles(&[("a", "new")])));
    // The list supersedes the earlier delta; the newer one follows the list.
    assert_eq!(outbox.queue().controls, 2);
    assert!(Arc::ptr_eq(&next_control(&outbox).await, &list));
    assert_eq!(
        title_pairs(&*next_control(&outbox).await),
        [("a".into(), "new".into())]
    );
}
