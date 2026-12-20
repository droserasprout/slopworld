//! Task events from the real task store: sending, status changes, finishing, reopening
//! and removal, each attributed to whoever made it; and a log that cannot append never
//! fails the task change.
use super::*;
use crate::flows::events::{Cause, EventSource, WorkspaceEvent};
use crate::tasks::{Participant, Tasks};
use std::sync::Arc;

struct Fixture {
    _dir: tempfile::TempDir,
    tasks: Tasks,
    log: Arc<WorkspaceLog>,
}

fn fixture(log_path: Option<std::path::PathBuf>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = log_path.unwrap_or_else(|| dir.path().join("events.sqlite3"));
    let log = Arc::new(WorkspaceLog::new(path, Arc::default()));
    let mut tasks = Tasks::load_records(&dir.path().join("data")).unwrap();
    tasks.observe(log.clone());
    Fixture {
        _dir: dir,
        tasks,
        log,
    }
}

fn participant(name: &str, identity: &str) -> Participant {
    Participant {
        name: name.into(),
        identity: identity.into(),
    }
}

fn agent(name: &str, id: &str) -> Actor {
    Actor::Agent {
        id: id.into(),
        name: name.into(),
    }
}

impl Fixture {
    fn send(&mut self, from: Participant) -> String {
        self.tasks
            .create_owned(from, participant("worker", "w-id"), "Do it".into(), None)
            .unwrap()
            .id
    }

    fn events(&self) -> Vec<WorkspaceEvent> {
        self.log.read_after(0, 100).unwrap()
    }

    fn kinds(&self) -> Vec<(Actor, EventKind)> {
        self.events()
            .into_iter()
            .map(|event| (event.actor, event.kind))
            .collect()
    }
}

#[test]
fn a_tasks_life_writes_sent_status_finished_and_removed() {
    let mut f = fixture(None);
    let id = f.send(participant("lead", "l-id"));
    let update = |f: &mut Fixture, status: Status, note: Option<&str>| {
        f.tasks
            .update("w-id", "worker", &id, status, note.map(str::to_owned))
            .unwrap();
    };
    update(&mut f, Status::Accepted, None);
    update(&mut f, Status::Working, Some("progress"));
    // A progress note that keeps the status is no event.
    update(&mut f, Status::Working, Some("more progress"));
    update(&mut f, Status::Done, Some("result"));
    // A revised result keeps the status too.
    update(&mut f, Status::Done, Some("revised"));
    f.tasks.remove("l-id", &id, false).unwrap();
    let worker = agent("worker", "w-id");
    assert_eq!(
        f.kinds(),
        [
            (
                agent("lead", "l-id"),
                EventKind::TaskSent {
                    task: id.clone(),
                    from: "lead".into(),
                    to: "worker".into()
                }
            ),
            (
                worker.clone(),
                EventKind::TaskStatus {
                    task: id.clone(),
                    status: "accepted".into()
                }
            ),
            (
                worker.clone(),
                EventKind::TaskStatus {
                    task: id.clone(),
                    status: "working".into()
                }
            ),
            (
                worker,
                EventKind::TaskFinished {
                    task: id.clone(),
                    status: "done".into()
                }
            ),
            (agent("lead", "l-id"), EventKind::TaskRemoved { task: id }),
        ]
    );
    let events = f.events();
    assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    // Task bodies and notes never reach the log.
    for event in events {
        let payload = serde_json::to_string(&event.kind).unwrap();
        assert!(!payload.contains("Do it") && !payload.contains("result"));
    }
}

#[test]
fn reopening_cancelling_and_forced_removal_name_their_actors() {
    let mut f = fixture(None);
    let id = f.send(participant("host", "host"));
    f.tasks
        .update("w-id", "worker", &id, Status::Failed, Some("no".into()))
        .unwrap();
    f.tasks
        .reopen_for_followup(&id, "w-id", "host")
        .unwrap()
        .unwrap();
    f.tasks
        .update("w-id", "worker", &id, Status::Canceled, None)
        .unwrap();
    f.tasks.remove("host", &id, true).unwrap();
    let kinds = f.kinds();
    let tail: Vec<_> = kinds.iter().skip(1).cloned().collect();
    assert_eq!(kinds[0].0, Actor::Host);
    assert_eq!(
        tail,
        [
            (
                agent("worker", "w-id"),
                EventKind::TaskFinished {
                    task: id.clone(),
                    status: "failed".into()
                }
            ),
            (
                Actor::Host,
                EventKind::TaskStatus {
                    task: id.clone(),
                    status: "queued".into()
                }
            ),
            (
                agent("worker", "w-id"),
                EventKind::TaskFinished {
                    task: id.clone(),
                    status: "canceled".into()
                }
            ),
            (Actor::Host, EventKind::TaskRemoved { task: id }),
        ]
    );
}

#[test]
fn a_run_senders_tasks_carry_the_run_as_their_cause() {
    let mut f = fixture(None);
    f.send(participant("flow:deliver#r3", "flow:deliver#r3"));
    let events = f.events();
    assert_eq!(
        events[0].actor,
        Actor::Run {
            flow: "deliver".into(),
            run: "r3".into()
        }
    );
    assert_eq!(
        events[0].cause,
        Some(Cause {
            flow: "deliver".into(),
            run: "r3".into()
        })
    );
}

#[test]
fn the_finish_gates_daemon_verdict_and_project_are_recorded() {
    let mut f = fixture(None);
    let id = f.send(participant("lead", "l-id"));
    let gate = crate::tasks::Gate {
        project_id: "p-id".into(),
        ..Default::default()
    };
    f.tasks
        .update_gated("w-id", "slopd", &id, Status::Checking, None, Some(gate))
        .unwrap();
    let events = f.events();
    let last = events.last().unwrap();
    assert_eq!(last.actor, Actor::Daemon);
    assert_eq!(last.project, "p-id");
    assert_eq!(events[0].project, "");
}

#[test]
fn a_log_that_cannot_append_does_not_fail_the_task_change() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, "a file, not a directory").unwrap();
    let mut f = fixture(Some(blocked.join("events.sqlite3")));
    let id = f.send(participant("lead", "l-id"));
    f.tasks
        .update("w-id", "worker", &id, Status::Done, None)
        .unwrap();
    assert_eq!(f.tasks.get_any(&id).unwrap().status, Status::Done);
    f.tasks.remove("l-id", &id, false).unwrap();
    assert!(f.tasks.get_any(&id).is_none());
}
