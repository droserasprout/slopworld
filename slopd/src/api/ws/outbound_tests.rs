use super::*;

fn sessions() -> Arc<EventMessage> {
    EventMessage::new(Event::Sessions { sessions: vec![] })
}

fn projects() -> Arc<EventMessage> {
    EventMessage::new(Event::Projects {
        projects: vec![],
        checkouts: vec![],
    })
}

async fn next_control(outbox: &Outbox) -> Arc<EventMessage> {
    let next = tokio::time::timeout(Duration::from_secs(1), outbox.next(Instant::now()))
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
