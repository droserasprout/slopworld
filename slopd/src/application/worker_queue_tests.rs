use super::*;
use crate::application::workers::{WorkerCheckout, WorkerRequest};

fn queued(task: &str) -> QueuedStart {
    QueuedStart {
        key: QueuedKey {
            task: task.into(),
            session: format!("{task}-worker"),
            identity: format!("{task}-identity"),
        },
        parent: crate::tasks::HOST.into(),
        root_generation: Some(0),
        project: "repo".into(),
        template: "review".into(),
        durable: false,
        queued_ms: 1,
        request: WorkerRequest {
            name: String::new(),
            caller: crate::tasks::HOST.into(),
            project: "repo".into(),
            template: "review".into(),
            body: "inspect".into(),
            durable: false,
            checkout: WorkerCheckout::Existing(String::new()),
            options: Default::default(),
            run: None,
        },
        granted: QueuedAccess {
            permissions: Default::default(),
            workers: Default::default(),
        },
        worktree: None,
    }
}

#[test]
fn no_cap_admits_everything_and_a_cap_admits_only_free_slots() {
    let queue = WorkerQueue::default();
    assert!(queue.admits(0, 100));
    assert!(queue.admits(2, 1));
    assert!(!queue.admits(2, 2));
    assert!(!queue.admits(2, 3));
}

#[test]
fn a_free_slot_does_not_let_a_new_spawn_pass_queued_ones() {
    let queue = WorkerQueue::default();
    queue.push_back(queued("a"));
    assert!(!queue.admits(2, 0));
    // Removing the cap starts new spawns at once; dispatch drains the rest.
    assert!(queue.admits(0, 0));
}

#[test]
fn positions_count_the_spawns_that_start_first() {
    let queue = WorkerQueue::default();
    queue.push_back(queued("a"));
    queue.push_back(queued("b"));
    assert_eq!(queue.ahead("a"), Some(0));
    assert_eq!(queue.ahead("b"), Some(1));
    assert_eq!(queue.ahead("c"), None);
    let views = queue.snapshot();
    assert_eq!(
        views
            .iter()
            .map(|view| view.task.as_str())
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(views[0].session, "a-worker");
}

#[test]
fn stale_head_keys_take_nothing() {
    let queue = WorkerQueue::default();
    queue.push_back(queued("a"));
    queue.push_back(queued("b"));
    let head = queue.front().unwrap();
    let other = queued("b").key;
    assert!(queue.pop_front_if(&other).is_none());
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.pop_front_if(&head).unwrap().key.task, "a");
    assert_eq!(queue.ahead("b"), Some(0));
}

#[test]
fn one_dispatcher_at_a_time_and_the_claim_ends_on_drop() {
    let queue = WorkerQueue::default();
    let claim = queue.claim_dispatch().unwrap();
    assert!(queue.claim_dispatch().is_none());
    drop(claim);
    assert!(queue.claim_dispatch().is_some());
}

#[test]
fn entries_leave_from_anywhere_in_the_queue() {
    let queue = WorkerQueue::default();
    for task in ["a", "b", "c"] {
        queue.push_back(queued(task));
    }
    let middle = queued("b").key;
    assert_eq!(queue.take(&middle).unwrap().key.task, "b");
    assert!(queue.take(&middle).is_none());
    assert_eq!(queue.ahead("c"), Some(1));
    assert_eq!(
        queue
            .keys()
            .into_iter()
            .map(|key| key.task)
            .collect::<Vec<_>>(),
        ["a", "c"]
    );
}
