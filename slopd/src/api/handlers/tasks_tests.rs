use super::*;

use axum::http::HeaderValue;

#[test]
fn root_worker_requests_use_the_explicit_session_caller() {
    let mut headers = HeaderMap::new();
    headers.insert(SESSION_HEADER, HeaderValue::from_static("caller"));

    assert_eq!(task_principal(&Cap::Root, &headers).unwrap(), "caller");
}

#[tokio::test]
async fn missing_template_worker_requests_are_rejected_before_task_creation() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut headers = HeaderMap::new();
    headers.insert(SESSION_HEADER, HeaderValue::from_static(crate::tasks::HOST));
    let result = Box::pin(spawn_worker(
        axum::extract::State(manager.clone()),
        Extension(Cap::Root),
        None,
        headers,
        Proto(wire::SpawnWorkerReq {
            body: Some("missing template".into()),
            ..Default::default()
        }),
    ))
    .await;
    let Err((status, Proto(body))) = result else {
        panic!("missing template request unexpectedly succeeded");
    };
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body.error.contains("template"));
    assert!(
        manager
            .sessions
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
}
fn caller(name: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(SESSION_HEADER, name.parse().unwrap());
    headers
}

#[test]
fn task_identity_rejects_missing_headers_and_host_impersonation() {
    for headers in [HeaderMap::new(), caller("   ")] {
        assert_eq!(
            task_principal(&Cap::Root, &headers).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
    }
    let mut invalid = HeaderMap::new();
    invalid.insert(SESSION_HEADER, HeaderValue::from_bytes(&[0xff]).unwrap());
    assert_eq!(
        task_principal(&Cap::Root, &invalid).unwrap_err().0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        task_principal(&Cap::scoped("alice"), &caller("host")).unwrap(),
        "alice"
    );
    assert_eq!(
        task_principal(&Cap::scoped("host"), &caller("alice"))
            .unwrap_err()
            .0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn host_can_open_agent_tasks_but_agent_visibility_and_missing_tasks_stay_restricted() {
    let app = mailbox_manager();
    let task = mailbox_task(&app, "alice", "bob", "Agent work")
        .await
        .unwrap();
    let Proto(reply) = one_task(
        State(app.clone()),
        Extension(Cap::Root),
        caller(crate::tasks::HOST),
        Path(task.id.clone()),
    )
    .await
    .unwrap();
    assert_eq!(reply.task.unwrap().id, task.id);
    for (cap, headers) in [
        (Cap::scoped("carol"), caller(crate::tasks::HOST)),
        (Cap::Root, caller("carol")),
    ] {
        assert_eq!(
            one_task(
                State(app.clone()),
                Extension(cap),
                headers,
                Path(task.id.clone())
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        one_task(
            State(app),
            Extension(Cap::Root),
            caller(crate::tasks::HOST),
            Path("missing-task".into())
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::NOT_FOUND
    );
}

/// Create a raw worker's task and register its idle worker under the same name.
async fn idle_worker_task(app: &App, name: &str, turn: crate::tasks::WorkerTurn) -> String {
    use crate::tasks::{Participant, TaskOptions, WorkerTask};
    let who = Participant::named(name.into());
    let worker = WorkerTask {
        session: name.into(),
        parent: crate::tasks::HOST.into(),
        durable: true,
    };
    let options = TaskOptions {
        raw: true,
        ..Default::default()
    };
    let host = Participant::named(crate::tasks::HOST.into());
    let store = app.sessions.task_store();
    let id = store
        .run(move |tasks| {
            let task = tasks.create_with(host, who, "work".into(), Some(worker), options)?;
            tasks.bind_turn(&task.id, turn)?;
            Ok(task.id)
        })
        .await
        .unwrap();
    let mut session = crate::config::SessionCfg::named(name);
    session.worker = true;
    session.state_id = name.into();
    session.task_id.clone_from(&id);
    app.sessions.register_temporary_worker(&session).await;
    app.sessions.mark_running_for_test(name).await;
    id
}

#[tokio::test]
async fn a_task_read_by_id_says_whether_its_wait_can_still_end() {
    use crate::tasks::WorkerTurn;
    let app = mailbox_manager();
    let open = WorkerTurn {
        id: "turn".into(),
        ..Default::default()
    };
    let failed = WorkerTurn {
        error: Some("rate_limit".into()),
        ..open.clone()
    };
    let paused = WorkerTurn {
        pending: Some("so far".into()),
        ..open.clone()
    };
    for (name, turn, dialog, stalled, warning) in [
        ("limited", failed, false, true, Some("rate_limit")),
        ("paused", paused.clone(), false, false, Some("paused")),
        ("paused-dialog", paused, true, false, Some("paused")),
        ("dialog", open.clone(), true, true, None),
        ("busy", open, false, false, None),
    ] {
        let id = idle_worker_task(&app, name, turn).await;
        if dialog {
            app.sessions.show_dialog_for_test(name, true).await;
        }
        let Proto(reply) = one_task(
            State(app.clone()),
            Extension(Cap::Root),
            caller(crate::tasks::HOST),
            Path(id),
        )
        .await
        .unwrap();
        let task = reply.task.unwrap();
        assert_eq!(task.stalled, stalled, "{name}");
        assert_eq!(task.recipient_held.is_some(), dialog, "{name}");
        match warning {
            Some(part) => assert!(task.worker_warning.unwrap().contains(part), "{name}"),
            None => assert_eq!(task.worker_warning, None, "{name}"),
        }
    }
}

#[tokio::test]
async fn completed_assignment_is_read_through_its_card_link_and_reverse_lookup() {
    use crate::api::handlers::{BoardFilter, edit_board, get_boards};
    let app = mailbox_manager();
    let task = mailbox_task(&app, "alice", "bob", "private assignment")
        .await
        .unwrap();
    for status in [crate::tasks::Status::Accepted, crate::tasks::Status::Done] {
        app.sessions
            .task_store()
            .update_task_async(
                &mailbox_identity("bob"),
                "bob",
                &task.id,
                status,
                Some("test result".into()),
            )
            .await
            .unwrap();
    }
    let root_edit = |edit| edit_board(State(app.clone()), Extension(Cap::Root), Proto(edit));
    let catalog = root_edit(wire::BoardEdit {
        action: "enable-board".into(),
        board: "0000000000000001".into(),
        text: "Plan".into(),
        ..Default::default()
    })
    .await
    .unwrap()
    .0;
    let mut edit = wire::BoardEdit {
        action: "add-card".into(),
        board: "0000000000000001".into(),
        column: catalog.boards[0].columns[0].id.clone(),
        text: "plan".into(),
        ..Default::default()
    };
    let catalog = root_edit(edit.clone()).await.unwrap().0;
    edit.card = catalog.boards[0].columns[0].cards[0].key.clone();
    edit.action = "link".into();
    edit.kind = "task".into();
    edit.text = task.id.clone();
    let catalog = root_edit(edit.clone()).await.unwrap().0;
    let target = &catalog.boards[0].columns[0].cards[0].links[0].target;
    let task_read = |cap, who| {
        one_task(
            State(app.clone()),
            Extension(cap),
            caller(who),
            Path(target.clone()),
        )
    };
    assert_eq!(
        task_read(Cap::Root, "host")
            .await
            .unwrap()
            .0
            .task
            .unwrap()
            .note
            .as_deref(),
        Some("test result")
    );
    assert_eq!(
        task_read(Cap::scoped("carol"), "carol")
            .await
            .unwrap_err()
            .0,
        StatusCode::NOT_FOUND
    );
    let catalog = get_boards(
        State(app.clone()),
        Extension(Cap::Root),
        Query(BoardFilter {
            task: Some(task.id.clone()),
            since: None,
            archived: false,
            ..Default::default()
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(catalog.boards[0].columns.len(), 1);
    assert_eq!(catalog.boards[0].columns[0].cards[0].key, edit.card);
    app.sessions
        .task_store()
        .remove_task_async(&mailbox_identity("alice"), target, false)
        .await
        .unwrap();
    assert_eq!(
        task_read(Cap::Root, "host").await.unwrap_err().0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn mailbox_visibility_and_global_operations_respect_principal() {
    let m = mailbox_manager();
    let visible = mailbox_task(&m, "alice", "bob", "visible").await.unwrap();
    let hidden = mailbox_task(&m, "carol", "dave", "private").await.unwrap();
    let Proto(reply) = list_tasks(
        State(m.clone()),
        Extension(Cap::scoped("alice")),
        caller("carol"),
        Query(ListTasksQuery {
            all: false,
            since: None,
            summary: false,
            direction: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(reply.tasks.len(), 1);
    assert_eq!(reply.tasks[0].id, visible.id);
    assert_eq!(
        one_task(
            State(m.clone()),
            Extension(Cap::scoped("alice")),
            caller("carol"),
            Path(hidden.id.clone())
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::NOT_FOUND
    );
    let Proto(reply) = one_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(visible.id),
    )
    .await
    .unwrap();
    assert_eq!(reply.task.unwrap().body, "visible");
    assert_eq!(
        list_tasks(
            State(m.clone()),
            Extension(Cap::scoped("alice")),
            HeaderMap::new(),
            Query(ListTasksQuery {
                all: true,
                since: None,
                summary: false,
                direction: None,
            })
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        prune_tasks(
            State(m.clone()),
            Extension(Cap::scoped("alice")),
            HeaderMap::new(),
            Query(PruneTasksQuery { all: true })
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    let Proto(reply) = list_tasks(
        State(m),
        Extension(Cap::Root),
        caller("host"),
        Query(ListTasksQuery {
            all: true,
            since: None,
            summary: false,
            direction: None,
        }),
    )
    .await
    .unwrap();
    assert_eq!(reply.tasks.len(), 2);
}

#[tokio::test]
async fn complete_list_answers_unchanged_for_its_current_revision_only() {
    let m = mailbox_manager();
    mailbox_task(&m, "alice", "bob", "first").await.unwrap();
    let list = |all: bool, since: Option<String>| {
        let m = m.clone();
        async move {
            list_tasks(
                State(m),
                Extension(Cap::Root),
                caller("host"),
                Query(ListTasksQuery {
                    all,
                    since,
                    summary: false,
                    direction: None,
                }),
            )
            .await
            .unwrap()
            .0
        }
    };
    let first = list(true, None).await;
    assert!(!first.unchanged && first.tasks.len() == 1);
    let same = list(true, Some(first.revision.clone())).await;
    assert!(same.unchanged && same.tasks.is_empty());
    assert_eq!(same.revision, first.revision);

    mailbox_task(&m, "carol", "dave", "second").await.unwrap();
    let changed = list(true, Some(first.revision.clone())).await;
    assert!(!changed.unchanged);
    assert_eq!(changed.tasks.len(), 2);
    assert_ne!(changed.revision, first.revision);
    // A mailbox depends on the caller, so it is never conditional.
    let mailbox = list(false, Some(changed.revision)).await;
    assert!(!mailbox.unchanged && mailbox.revision.is_empty());
}

/// The host list carries rows, not texts: a long body arrives on one line and cut,
/// without the note or history, under the same revision as the full list.
#[tokio::test]
async fn summary_list_cuts_bodies_and_leaves_out_notes_and_history() {
    let m = mailbox_manager();
    let body = format!("first line\n\n  {}", "word ".repeat(500));
    let task = mailbox_task(&m, "alice", "bob", &body).await.unwrap();
    m.sessions
        .task_store()
        .update_task_async(
            &mailbox_identity("bob"),
            "bob",
            &task.id,
            crate::tasks::Status::Accepted,
            Some("x".repeat(4096)),
        )
        .await
        .unwrap();
    let list = |summary: bool| {
        let m = m.clone();
        async move {
            list_tasks(
                State(m),
                Extension(Cap::Root),
                caller("host"),
                Query(ListTasksQuery {
                    all: true,
                    since: None,
                    summary,
                    direction: None,
                }),
            )
            .await
            .unwrap()
            .0
        }
    };
    let full = list(false).await;
    assert_eq!(full.tasks[0].body, body);
    assert_eq!(full.tasks[0].history.len(), 1);
    let rows = list(true).await;
    assert_eq!(rows.revision, full.revision);
    let row = &rows.tasks[0];
    assert_eq!(row.id, task.id);
    assert!(row.body.starts_with("first line word word"));
    assert_eq!(row.body.chars().count(), 161);
    assert!(row.history.is_empty() && row.note.is_none());
    assert_eq!(row.status, full.tasks[0].status);
    assert_eq!(row.updated_ms, full.tasks[0].updated_ms);
}

#[tokio::test]
async fn renamed_recipient_updates_use_current_label_without_changing_authority() {
    let m = crate::application::test_application(crate::config::Config {
        projects: vec![
            crate::config::ProjectCfg::at(
                "repo",
                std::env::temp_dir().to_string_lossy().into_owned(),
            )
            .with_id(crate::storage_id::draft_identity()),
        ],
        sessions: ["alice", "bob", "carol"]
            .into_iter()
            .map(|name| {
                crate::config::SessionCfg::named(name)
                    .in_project("repo")
                    .with_state_id(mailbox_identity(name))
            })
            .collect(),
        ..Default::default()
    });
    let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
    let canceled = mailbox_task(&m, "alice", "bob", "cancel").await.unwrap();
    update_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(task.id.clone()),
        Proto(wire::UpdateTaskReq {
            status: Some("accepted".into()),
            note: None,
            skip_checks: None,
            fields: std::collections::HashMap::new(),
        }),
    )
    .await
    .unwrap();
    // Rename the original recipient and reuse its old label for another identity.
    for (old, new) in [("bob", "renamed"), ("carol", "bob")] {
        let mut session = m.sessions.config().await.session(old).unwrap().clone();
        session.name = new.into();
        m.sessions.edits().update(old, session).await.unwrap();
    }
    let update = || {
        Proto(wire::UpdateTaskReq {
            status: Some("working".into()),
            note: Some("reviewing".into()),
            skip_checks: None,
            fields: std::collections::HashMap::new(),
        })
    };
    update_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(task.id.clone()),
        update(),
    )
    .await
    .unwrap_err();
    let Proto(reply) = update_task(
        State(m.clone()),
        Extension(Cap::scoped("renamed")),
        HeaderMap::new(),
        Path(task.id.clone()),
        update(),
    )
    .await
    .unwrap();
    let history = reply.task.unwrap().history;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].sender, "bob");
    assert_eq!(history[1].sender, "renamed");

    let Proto(reply) = cancel_tasks(
        State(m.clone()),
        Extension(Cap::scoped("renamed")),
        HeaderMap::new(),
        Proto(wire::RemoveTasksReq {
            ids: vec![canceled.id.clone()],
        }),
    )
    .await
    .unwrap();
    assert_eq!(reply.tasks[0].history[0].sender, "renamed");
    let reloaded = crate::tasks::Tasks::load(m.sessions.cfg_path()).unwrap();
    assert_eq!(
        reloaded
            .get(&mailbox_identity("bob"), &task.id)
            .unwrap()
            .history[1]
            .sender,
        "renamed"
    );
    assert_eq!(
        reloaded
            .get(&mailbox_identity("bob"), &canceled.id)
            .unwrap()
            .history[0]
            .sender,
        "renamed"
    );
}

#[tokio::test]
async fn recipient_updates_and_removal_preserve_task_lifecycle() {
    let m = mailbox_manager();
    let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
    let update = || {
        Proto(wire::UpdateTaskReq {
            status: Some("done".into()),
            note: Some("verified".into()),
            skip_checks: None,
            fields: std::collections::HashMap::new(),
        })
    };
    assert_eq!(
        update_task(
            State(m.clone()),
            Extension(Cap::scoped("alice")),
            HeaderMap::new(),
            Path(task.id.clone()),
            update()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        remove_task(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Path(task.id.clone())
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    let Proto(reply) = update_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(task.id.clone()),
        update(),
    )
    .await
    .unwrap();
    let updated = reply.task.unwrap();
    assert_eq!(updated.status, "done");
    assert_eq!(updated.note.as_deref(), Some("verified"));
    assert_eq!(updated.history.len(), 1);
    assert_eq!(updated.history[0].sender, "bob");
    assert_eq!(updated.history[0].status, "done");
    assert_eq!(updated.history[0].note.as_deref(), Some("verified"));
    assert_eq!(updated.history[0].timestamp_ms, updated.updated_ms);
    assert_eq!(
        remove_task(
            State(m.clone()),
            Extension(Cap::scoped("carol")),
            HeaderMap::new(),
            Path(task.id.clone()),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    let Proto(reply) = remove_task(
        State(m.clone()),
        Extension(Cap::scoped("alice")),
        HeaderMap::new(),
        Path(task.id.clone()),
    )
    .await
    .unwrap();
    assert_eq!(reply.task.unwrap().id, task.id);
    assert!(
        m.sessions
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn bulk_cancel_remove_and_prune_enforce_scope() {
    let m = mailbox_manager();
    let store = || m.sessions.task_store();
    let a = mailbox_task(&m, "alice", "bob", "first").await.unwrap();
    let b = mailbox_task(&m, "carol", "dave", "second").await.unwrap();
    let ids = || {
        Proto(wire::RemoveTasksReq {
            ids: vec![a.id.clone(), b.id.clone()],
        })
    };
    assert_eq!(
        cancel_tasks(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            ids()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    assert!(
        store()
            .all_tasks_async()
            .await
            .unwrap()
            .iter()
            .all(|t| t.status == crate::tasks::Status::Queued)
    );
    let Proto(reply) = cancel_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        ids(),
    )
    .await
    .unwrap();
    assert_eq!(reply.tasks.len(), 2);
    assert!(reply.tasks.iter().all(|t| t.status == "canceled"));
    assert_eq!(
        remove_tasks(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            ids()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(store().all_tasks_async().await.unwrap().len(), 2);
    assert_eq!(
        remove_tasks(
            State(m.clone()),
            Extension(Cap::scoped("alice")),
            HeaderMap::new(),
            ids(),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    let Proto(reply) = prune_tasks(
        State(m.clone()),
        Extension(Cap::scoped("alice")),
        HeaderMap::new(),
        Query(PruneTasksQuery { all: false }),
    )
    .await
    .unwrap();
    assert_eq!(reply.removed, 1);
    assert_eq!(store().all_tasks_async().await.unwrap()[0].id, b.id);
    let Proto(reply) = remove_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        Proto(wire::RemoveTasksReq { ids: vec![b.id] }),
    )
    .await
    .unwrap();
    assert_eq!(reply.removed, 1);
    let Proto(reply) = prune_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        Query(PruneTasksQuery { all: true }),
    )
    .await
    .unwrap();
    assert_eq!(reply.removed, 0);
    assert!(store().all_tasks_async().await.unwrap().is_empty());
}
#[tokio::test]
async fn unknown_task_endpoints_fail_before_persistence() {
    let m = mailbox_manager();
    for (from, to) in [("missing", "host"), ("host", "missing")] {
        let result = create_task(
            State(m.clone()),
            Extension(Cap::Root),
            caller(from),
            Proto(wire::CreateTaskReq {
                to: Some(to.into()),
                body: Some("work".into()),
                result: Vec::new(),
            }),
        )
        .await;
        let (status, Proto(error)) = result.unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error.error.contains("Session missing does not exist."));
        assert!(
            m.sessions
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn a_flow_run_label_is_no_task_endpoint() {
    let m = mailbox_manager();
    for (from, to) in [("host", "flow:deliver#r1"), ("flow:deliver#r1", "alice")] {
        let result = create_task(
            State(m.clone()),
            Extension(Cap::Root),
            caller(from),
            Proto(wire::CreateTaskReq {
                to: Some(to.into()),
                body: Some("work".into()),
                result: Vec::new(),
            }),
        )
        .await;
        let (status, _) = result.unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{from} -> {to}");
    }
    assert!(
        m.sessions
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );
    // Only the executor's sender paths take a run's label as an identity.
    assert!(
        m.sessions
            .task_participant("flow:deliver#r1")
            .await
            .is_err()
    );
    let run = m
        .sessions
        .sender_participant("flow:deliver#r1")
        .await
        .unwrap();
    assert_eq!(run.identity, "flow:deliver#r1");
    let alice = m.sessions.sender_participant("alice").await.unwrap();
    assert_eq!(alice.identity, mailbox_identity("alice"));
}

fn mailbox_manager() -> App {
    crate::application::test_application(crate::config::Config {
        projects: vec![crate::config::ProjectCfg {
            id: "0000000000000001".into(),
            name: "Plan".into(),
            temp: true,
            ..Default::default()
        }],
        sessions: ["alice", "bob", "carol", "dave"]
            .into_iter()
            .map(|name| {
                crate::config::SessionCfg::named(name).with_state_id(mailbox_identity(name))
            })
            .collect(),
        ..Default::default()
    })
}

#[tokio::test]
async fn batch_response_reports_partial_record_commits_and_idempotent_retry() {
    let m = mailbox_manager();
    let data = m.sessions.cfg_path().parent().unwrap().join("data");
    let a = mailbox_task(&m, "alice", "bob", "first").await.unwrap();
    let b = mailbox_task(&m, "alice", "bob", "second").await.unwrap();
    let c = mailbox_task(&m, "alice", "bob", "third").await.unwrap();
    let request = || {
        Proto(wire::RemoveTasksReq {
            ids: vec![c.id.clone(), b.id.clone(), a.id.clone()],
        })
    };
    let fault = crate::paths::fail_writes(&data.join("tasks").join(format!("{}.toml", b.id)));
    let Proto(result) = cancel_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        request(),
    )
    .await
    .unwrap();
    assert_eq!(result.committed, std::slice::from_ref(&a.id));
    assert_eq!(result.failed[0].id, b.id);
    assert_eq!(result.unattempted, std::slice::from_ref(&c.id));
    drop(fault);
    let Proto(result) = cancel_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        request(),
    )
    .await
    .unwrap();
    assert_eq!(result.unchanged, std::slice::from_ref(&a.id));
    assert_eq!(result.committed, [b.id.clone(), c.id.clone()]);
    let Proto(result) = remove_tasks(
        State(m.clone()),
        Extension(Cap::Root),
        caller("host"),
        request(),
    )
    .await
    .unwrap();
    assert_eq!(result.removed, 3);
    let Proto(result) = remove_tasks(State(m), Extension(Cap::Root), caller("host"), request())
        .await
        .unwrap();
    assert_eq!(result.absent.len(), 3);
    assert!(result.failed.is_empty());
    assert_eq!(result.removed, 0);
}

fn mailbox_identity(name: &str) -> String {
    let at = ["alice", "bob", "carol", "dave"]
        .iter()
        .position(|value| *value == name)
        .unwrap();
    format!("{at:016x}")
}

async fn mailbox_task(
    m: &App,
    from: &str,
    to: &str,
    body: &str,
) -> anyhow::Result<crate::tasks::Task> {
    m.sessions
        .create_task_owned(
            crate::tasks::Participant {
                name: from.into(),
                identity: mailbox_identity(from),
            },
            crate::tasks::Participant {
                name: to.into(),
                identity: mailbox_identity(to),
            },
            body.into(),
            None,
        )
        .await
}

#[tokio::test]
async fn worker_checkout_options_are_rejected_without_creating_tasks() {
    for (new_worktree, worktree, base, name, message) in [
        (true, "existing", "", "", "Choose an existing worktree"),
        (false, "", "HEAD", "", "Set new_worktree"),
        (false, "", "", "branch", "Set new_worktree"),
    ] {
        let manager = crate::application::test_application(crate::config::Config::default());
        let result = spawn_worker(
            State(manager.clone()),
            Extension(Cap::Root),
            None,
            caller(crate::tasks::HOST),
            Proto(wire::SpawnWorkerReq {
                template: Some("review".into()),
                body: Some("inspect".into()),
                new_worktree: Some(new_worktree),
                worktree: Some(worktree.into()),
                base: Some(base.into()),
                worktree_name: Some(name.into()),
                ..Default::default()
            }),
        )
        .await;
        let Err((status, Proto(error))) = result else {
            panic!("invalid options accepted")
        };
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error.error.contains(message), "{}", error.error);
        assert!(
            manager
                .sessions
                .task_store()
                .all_tasks_async()
                .await
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn worker_api_maps_checkouts_and_returns_committed_identity() {
    let Some(_) = crate::test_support::isolated_worker_runtime() else {
        return;
    };
    for durable in [false, true] {
        let (runtime, root, _) = crate::application::workers::tests::allocation_fixture();
        runtime.application.templates.store_for_test().write().await.templates = vec![serde_json::from_value(serde_json::json!({
            "name": "review", "defaults": { "cmd": "/bin/sleep 60", "network": "host", "persistent_tmp": false }
        })).unwrap()];
        let manager = crate::application::Application::from_runtime(&runtime);
        let existing = crate::application::worktrees::Worktrees::new(&manager)
            .create_worktree(crate::application::worktrees::WorktreeRequest {
                project: "repo".into(),
                name: "existing".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        for new_worktree in [false, true] {
            let Proto(reply) = spawn_worker(
                State(manager.clone()),
                Extension(Cap::Root),
                None,
                caller(crate::tasks::HOST),
                Proto(wire::SpawnWorkerReq {
                    template: Some("review".into()),
                    project: Some("repo".into()),
                    body: Some("inspect API wiring".into()),
                    name: new_worktree.then(|| "custom-review".into()),
                    durable: Some(durable),
                    new_worktree: Some(new_worktree),
                    worktree: Some(if new_worktree {
                        String::new()
                    } else {
                        existing.id.clone()
                    }),
                    base: Some(if new_worktree {
                        "HEAD".into()
                    } else {
                        String::new()
                    }),
                    worktree_name: Some(if new_worktree {
                        "api-checkout".into()
                    } else {
                        String::new()
                    }),
                    card_text: None,
                    result: Vec::new(),
                }),
            )
            .await
            .unwrap();
            let worker = reply.worker.unwrap();
            let task = reply.task.unwrap();
            assert_eq!(worker.name, worker.session);
            assert_eq!(
                worker.name,
                if new_worktree {
                    "custom-review"
                } else {
                    "repo-worker"
                }
            );
            assert_eq!(worker.parent, crate::tasks::HOST);
            assert_eq!(worker.durable, durable);
            let session = runtime.session_cfg(&worker.session).await.unwrap();
            assert_eq!(session.task_id, task.id);
            let tasks = runtime.task_store().all_tasks_async().await.unwrap();
            assert_eq!(
                tasks.iter().find(|row| row.id == task.id).unwrap().body,
                "inspect API wiring"
            );
            let records = runtime.worktree_records();
            let checkout = records
                .worktrees
                .iter()
                .find(|row| row.id == session.worktree)
                .unwrap();
            assert_eq!(
                checkout.name,
                if new_worktree {
                    "api-checkout"
                } else {
                    "existing"
                }
            );
            if !new_worktree {
                assert_eq!(checkout.id, existing.id);
            }
            assert!(runtime.tmux.exists(&worker.session).await);
            runtime.stop(&worker.session).await.unwrap();
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn parent_worker_cancellation_requires_supervision_and_preserves_recipient_updates() {
    use crate::config::{Config, SessionCfg, WorkerAccess};
    use crate::tasks::{Status, WorkerTask};
    for bits in 0..16 {
        let access = WorkerAccess {
            followup: bits & 1 != 0,
            cancel: bits & 2 != 0,
            terminal: bits & 4 != 0,
            lifecycle: bits & 8 != 0,
        };
        let manager = crate::application::test_application(Config {
            sessions: vec![
                SessionCfg {
                    name: "parent".into(),
                    permissions: access.into(),
                    ..Default::default()
                },
                SessionCfg {
                    name: "worker".into(),
                    worker: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        let parent = manager.sessions.task_participant("parent").await.unwrap();
        let worker = manager.sessions.task_participant("worker").await.unwrap();
        let parent_id = parent.identity.clone();
        let worker_id = worker.identity.clone();
        let task = manager
            .sessions
            .create_task_owned(
                parent,
                worker,
                "work".into(),
                Some(WorkerTask {
                    session: "worker".into(),
                    parent: "parent".into(),
                    durable: true,
                }),
            )
            .await
            .unwrap();
        {
            let mut cfg = manager.config_authority.write().await;
            cfg.sessions[1].parent_id = parent_id;
            cfg.sessions[1].task_id = task.id.clone();
        }
        manager.sessions.sync_from_config().await;
        manager
            .sessions
            .task_store()
            .update_task_async(
                &worker_id,
                "worker",
                &task.id,
                Status::Working,
                Some("progress".into()),
            )
            .await
            .unwrap();
        assert_eq!(
            worker_tasks::followup_target(&manager, &Cap::scoped("parent"), "parent", &task.id)
                .await
                .is_ok(),
            access.followup
        );
        let result = cancel_tasks(
            State(manager.clone()),
            Extension(Cap::scoped("parent")),
            caller("parent"),
            Proto(wire::RemoveTasksReq {
                ids: vec![task.id.clone()],
            }),
        )
        .await;
        if !access.cancel {
            assert_eq!(result.unwrap_err().0, StatusCode::FORBIDDEN);
        } else {
            let result = result.unwrap().0;
            assert_eq!(result.tasks[0].status, "canceled");
            assert_eq!(result.tasks[0].note.as_deref(), Some("progress"));
            let rejected =
                worker_tasks::followup_target(&manager, &Cap::scoped("parent"), "parent", &task.id)
                    .await
                    .unwrap_err();
            assert_eq!(
                operation_error(rejected).0,
                if access.followup {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::FORBIDDEN
                }
            );
        }
    }
}

#[tokio::test]
async fn relationship_edits_persist_without_changing_parent_policy_and_reject_legacy_binding() {
    use crate::config::{AgentPermissions, Config, SessionCfg};
    let manager = crate::application::test_application(Config {
        sessions: vec![
            SessionCfg::named("parent").with_state_id("1111111111111111"),
            SessionCfg {
                name: "child".into(),
                task_id: "child-task".into(),
                worker: true,
                parent_id: "1111111111111111".into(),
                ..Default::default()
            },
            SessionCfg {
                name: "legacy".into(),
                worker: true,
                parent: "parent".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let workers = Workers::new(&manager);
    assert!(
        workers
            .set_access("child", "previous-task", AgentPermissions::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("relationship changed")
    );
    workers
        .set_access(
            "child",
            "child-task",
            AgentPermissions {
                worktrees: crate::config::ProjectScope::Project,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let cfg = crate::config::Config::load(manager.sessions.cfg_path())
        .await
        .unwrap();
    assert!(
        cfg.session("child")
            .unwrap()
            .permissions
            .worktrees
            .allowed()
    );
    assert_eq!(
        cfg.session("parent").unwrap().permissions,
        AgentPermissions::default()
    );
    assert!(
        workers
            .set_access("legacy", "legacy-task", AgentPermissions::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("relationship changed")
    );
    assert!(
        manager
            .sessions
            .session_cfg("legacy")
            .await
            .unwrap()
            .parent_id
            .is_empty()
    );
}

#[tokio::test]
async fn followup_rejects_missing_or_stale_root_generation_before_preparing_delivery() {
    let manager = crate::application::test_application(crate::config::Config::default());
    for generation in [
        None,
        Some(Extension(crate::api::RootGeneration(
            manager.config_authority.root_generation().wrapping_add(1),
        ))),
    ] {
        let result = followup_task(
            State(manager.clone()),
            Extension(Cap::Root),
            generation,
            caller(crate::tasks::HOST),
            Path("missing".into()),
            Proto(wire::WorkerFollowupReq {
                body: "hello".into(),
            }),
        )
        .await;
        assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn followup_destination_preserves_identity_and_missing_worker_errors() {
    use crate::config::{Config, SessionCfg};
    use crate::tasks::WorkerTask;
    let manager = crate::application::test_application(Config {
        sessions: vec![
            SessionCfg::named("parent"),
            SessionCfg {
                name: "worker".into(),
                worker: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let parent = manager.sessions.task_participant("parent").await.unwrap();
    let worker = manager.sessions.task_participant("worker").await.unwrap();
    let parent_id = parent.identity.clone();
    let task = manager
        .sessions
        .create_task_owned(
            parent,
            worker,
            "work".into(),
            Some(WorkerTask {
                session: "worker".into(),
                parent: "parent".into(),
                durable: true,
            }),
        )
        .await
        .unwrap();
    {
        let mut cfg = manager.config_authority.write().await;
        cfg.sessions[1].parent_id = parent_id;
        cfg.sessions[1].task_id = task.id.clone();
    }
    manager.sessions.sync_from_config().await;
    {
        let mut cfg = manager.config_authority.write().await;
        cfg.sessions[1].state_id = "replacement-worker".into();
    }
    manager.sessions.sync_from_config().await;
    let changed = worker_tasks::followup_target(&manager, &Cap::Root, "parent", &task.id)
        .await
        .unwrap_err();
    assert_eq!(changed.message, "Worker no longer exists.");
    assert_eq!(operation_error(changed).0, StatusCode::NOT_FOUND);
    {
        let mut cfg = manager.config_authority.write().await;
        cfg.sessions[1].task_id.clear();
    }
    manager.sessions.sync_from_config().await;
    // Scoped parents lose permission before missing-destination details are exposed.
    let scoped_error =
        worker_tasks::followup_target(&manager, &Cap::scoped("parent"), "parent", &task.id)
            .await
            .unwrap_err();
    let unknown =
        worker_tasks::followup_target(&manager, &Cap::scoped("parent"), "parent", "no-such-task")
            .await
            .unwrap_err();
    assert_eq!(unknown.message, scoped_error.message);
    assert_eq!(operation_error(scoped_error).0, StatusCode::FORBIDDEN);
    assert_eq!(operation_error(unknown).0, StatusCode::FORBIDDEN);
    let root_error = worker_tasks::followup_target(&manager, &Cap::Root, "parent", &task.id)
        .await
        .unwrap_err();
    assert_eq!(root_error.message, "Worker no longer exists.");
    assert_eq!(operation_error(root_error).0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn generic_task_updates_obey_cancellation_policy() {
    let m = crate::application::test_application(crate::config::Config {
        sessions: ["alice", "bob"]
            .into_iter()
            .map(|name| {
                crate::config::SessionCfg::named(name).with_state_id(mailbox_identity(name))
            })
            .collect(),
        ..Default::default()
    });
    for status in ["accepted", "working", "done", "failed"] {
        let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
        update_task(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Path(task.id.clone()),
            Proto(wire::UpdateTaskReq {
                status: Some(status.into()),
                note: Some("latest result".into()),
                skip_checks: None,
                fields: std::collections::HashMap::new(),
            }),
        )
        .await
        .unwrap();
        let result = update_task(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Path(task.id.clone()),
            Proto(wire::UpdateTaskReq {
                status: Some("canceled".into()),
                note: None,
                skip_checks: None,
                fields: std::collections::HashMap::new(),
            }),
        )
        .await;
        if status == "accepted" {
            let Proto(reply) = result.unwrap();
            assert_eq!(reply.task.unwrap().note.as_deref(), Some("latest result"));
        } else {
            assert_eq!(result.unwrap_err().0, StatusCode::BAD_REQUEST);
        }
    }
}

#[tokio::test]
async fn only_the_sender_or_root_may_reopen_a_finished_task_with_a_followup() {
    let m = mailbox_manager();
    {
        let mut cfg = m.config_authority.write().await;
        for session in &mut cfg.sessions {
            session.project = "repo".into();
            session.permissions =
                serde_json::from_value(serde_json::json!({"followup":"project_agents"})).unwrap();
        }
    }
    m.sessions.sync_from_config().await;
    let task = mailbox_task(&m, "alice", "bob", "project work")
        .await
        .unwrap();
    let other = worker_tasks::followup_destination(&m, &Cap::scoped("carol"), "carol", &task.id)
        .await
        .unwrap();
    assert!(!other.may_reopen);
    let sender = worker_tasks::followup_destination(&m, &Cap::scoped("alice"), "alice", &task.id)
        .await
        .unwrap();
    assert!(sender.may_reopen);
    let root = worker_tasks::followup_destination(&m, &Cap::Root, "host", &task.id)
        .await
        .unwrap();
    assert!(root.may_reopen);
}

#[tokio::test]
async fn project_task_actions_use_current_policy_and_preserve_recipient_transition_rules() {
    let m = mailbox_manager();
    {
        let mut cfg = m.config_authority.write().await;
        for session in &mut cfg.sessions {
            session.project = if session.name == "dave" {
                "outside"
            } else {
                "repo"
            }
            .into();
        }
    }
    m.sessions.sync_from_config().await;
    let task = mailbox_task(&m, "alice", "bob", "project work")
        .await
        .unwrap();
    let outside = mailbox_task(&m, "alice", "dave", "outside work")
        .await
        .unwrap();
    for (scope, allowed) in [
        ("deny", false),
        ("own_workers", false),
        ("project_agents", true),
        ("deny", false),
    ] {
        m.config_authority.write().await.sessions[2].permissions =
            serde_json::from_value(serde_json::json!({"followup":scope, "cancel":scope})).unwrap();
        let result =
            worker_tasks::followup_target(&m, &Cap::scoped("carol"), "carol", &task.id).await;
        assert_eq!(result.is_ok(), allowed);
        let error = worker_tasks::followup_target(&m, &Cap::scoped("carol"), "carol", &outside.id)
            .await
            .unwrap_err();
        assert_eq!(operation_error(error).0, StatusCode::FORBIDDEN);
    }
    m.sessions
        .task_store()
        .update_task_async(
            &mailbox_identity("bob"),
            "bob",
            &task.id,
            crate::tasks::Status::Working,
            None,
        )
        .await
        .unwrap();
    let request = || {
        Proto(wire::RemoveTasksReq {
            ids: vec![task.id.clone()],
        })
    };
    assert_eq!(
        cancel_tasks(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            request()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        cancel_tasks(
            State(m.clone()),
            Extension(Cap::scoped("carol")),
            HeaderMap::new(),
            request()
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::FORBIDDEN
    );
    m.config_authority.write().await.sessions[2].permissions =
        serde_json::from_value(serde_json::json!({"cancel":"project_agents"})).unwrap();
    let result = cancel_tasks(
        State(m.clone()),
        Extension(Cap::scoped("carol")),
        HeaderMap::new(),
        request(),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(result.committed, vec![task.id]);
}

#[tokio::test]
async fn only_the_recipient_may_revise_a_final_result() {
    let m = mailbox_manager();
    {
        let mut cfg = m.config_authority.write().await;
        for session in &mut cfg.sessions {
            session.project = "repo".into();
            session.permissions = serde_json::from_value(serde_json::json!({
                "followup": "project_agents",
                "cancel": "project_agents",
                "lifecycle": "project_agents",
            }))
            .unwrap();
        }
    }
    m.sessions.sync_from_config().await;
    let update = |cap: Cap, headers: HeaderMap, id: String, status: &str| {
        update_task(
            State(m.clone()),
            Extension(cap),
            headers,
            Path(id),
            Proto(wire::UpdateTaskReq {
                status: Some(status.into()),
                note: Some(status.into()),
                skip_checks: None,
                fields: std::collections::HashMap::new(),
            }),
        )
    };
    let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
    update(
        Cap::scoped("bob"),
        HeaderMap::new(),
        task.id.clone(),
        "done",
    )
    .await
    .unwrap();
    for (cap, headers) in [
        (Cap::scoped("carol"), HeaderMap::new()),
        (Cap::scoped("alice"), HeaderMap::new()),
        (Cap::Root, caller("host")),
    ] {
        let refused = update(cap, headers, task.id.clone(), "failed").await;
        assert_eq!(refused.unwrap_err().0, StatusCode::BAD_REQUEST);
    }
    let Proto(revised) = update(
        Cap::scoped("bob"),
        HeaderMap::new(),
        task.id.clone(),
        "failed",
    )
    .await
    .unwrap();
    assert_eq!(revised.task.unwrap().status, "failed");
    let Proto(revised) = update(Cap::Root, caller("bob"), task.id.clone(), "done")
        .await
        .unwrap();
    assert_eq!(revised.task.unwrap().status, "done");

    let own = mailbox_task(&m, "alice", "alice", "self").await.unwrap();
    update(
        Cap::scoped("alice"),
        HeaderMap::new(),
        own.id.clone(),
        "done",
    )
    .await
    .unwrap();
    let Proto(revised) = update(Cap::scoped("alice"), HeaderMap::new(), own.id, "failed")
        .await
        .unwrap();
    assert_eq!(revised.task.unwrap().status, "failed");
}

#[tokio::test]
async fn mailbox_direction_follows_identities_after_a_rename() {
    let m = mailbox_manager();
    // The labels were captured before bob was renamed; the identities stay bob's.
    let received = m
        .sessions
        .create_task_owned(
            crate::tasks::Participant {
                name: "alice".into(),
                identity: mailbox_identity("alice"),
            },
            crate::tasks::Participant {
                name: "old-bob".into(),
                identity: mailbox_identity("bob"),
            },
            "received".into(),
            None,
        )
        .await
        .unwrap();
    let sent = mailbox_task(&m, "bob", "carol", "sent").await.unwrap();
    let list = |direction| {
        list_tasks(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Query(ListTasksQuery {
                all: false,
                since: None,
                summary: false,
                direction,
            }),
        )
    };
    let ids = |reply: wire::TasksReply| {
        reply
            .tasks
            .into_iter()
            .map(|task| task.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(list(Some(TaskDirection::Received)).await.unwrap().0),
        std::slice::from_ref(&received.id)
    );
    assert_eq!(
        ids(list(Some(TaskDirection::Sent)).await.unwrap().0),
        std::slice::from_ref(&sent.id)
    );
    assert_eq!(ids(list(None).await.unwrap().0).len(), 2);
    assert_eq!(
        list_tasks(
            State(m.clone()),
            Extension(Cap::Root),
            caller("host"),
            Query(ListTasksQuery {
                all: true,
                since: None,
                summary: false,
                direction: Some(TaskDirection::Sent),
            }),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn a_recipient_cannot_remove_or_prune_the_result_its_sender_reads() {
    let m = mailbox_manager();
    let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
    m.sessions
        .task_store()
        .update_task_async(
            &mailbox_identity("bob"),
            "bob",
            &task.id,
            crate::tasks::Status::Done,
            Some("result".into()),
        )
        .await
        .unwrap();
    assert_eq!(
        remove_task(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Path(task.id.clone()),
        )
        .await
        .unwrap_err()
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        prune_tasks(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Query(PruneTasksQuery { all: false }),
        )
        .await
        .unwrap()
        .0
        .removed,
        0
    );
    let Proto(reply) = one_task(
        State(m.clone()),
        Extension(Cap::scoped("alice")),
        HeaderMap::new(),
        Path(task.id.clone()),
    )
    .await
    .unwrap();
    assert_eq!(reply.task.unwrap().note.as_deref(), Some("result"));
}

#[tokio::test]
async fn only_the_finish_gate_sets_checking_and_only_a_finish_skips_it() {
    let m = crate::application::test_application(crate::config::Config {
        sessions: ["alice", "bob"]
            .into_iter()
            .map(|name| {
                crate::config::SessionCfg::named(name).with_state_id(mailbox_identity(name))
            })
            .collect(),
        ..Default::default()
    });
    let task = mailbox_task(&m, "alice", "bob", "work").await.unwrap();
    for (status, skip) in [("checking", None), ("working", Some("docs only"))] {
        let error = update_task(
            State(m.clone()),
            Extension(Cap::scoped("bob")),
            HeaderMap::new(),
            Path(task.id.clone()),
            Proto(wire::UpdateTaskReq {
                status: Some(status.into()),
                note: None,
                skip_checks: skip.map(Into::into),
                fields: std::collections::HashMap::new(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.0, StatusCode::BAD_REQUEST, "{status}");
    }
    // Without a gated project, a finish that skips the checks is an ordinary finish.
    let Proto(reply) = update_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(task.id.clone()),
        Proto(wire::UpdateTaskReq {
            status: Some("done".into()),
            note: Some("result".into()),
            skip_checks: Some("docs only".into()),
            fields: std::collections::HashMap::new(),
        }),
    )
    .await
    .unwrap();
    let task = reply.task.unwrap();
    assert_eq!(task.status, "done");
    assert_eq!(task.note.as_deref(), Some("result"));
}

fn result_field(name: &str, kind: &str, choices: &[&str]) -> wire::TaskResultField {
    wire::TaskResultField {
        name: name.into(),
        kind: kind.into(),
        choices: choices.iter().map(|c| (*c).to_owned()).collect(),
    }
}

async fn finish_with(
    m: &App,
    id: &str,
    fields: &[(&str, &str)],
) -> Result<wire::Task, crate::api::protobuf::ApiError> {
    finish_as(m, "bob", id, fields).await
}

async fn finish_as(
    m: &App,
    who: &str,
    id: &str,
    fields: &[(&str, &str)],
) -> Result<wire::Task, crate::api::protobuf::ApiError> {
    update_task(
        State(m.clone()),
        Extension(Cap::scoped(who)),
        HeaderMap::new(),
        Path(id.to_owned()),
        Proto(wire::UpdateTaskReq {
            status: Some("done".into()),
            note: Some("reviewed".into()),
            skip_checks: None,
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }),
    )
    .await
    .map(|Proto(reply)| reply.task.unwrap())
}

#[tokio::test]
async fn declared_results_are_kept_and_a_finish_is_checked_against_them() {
    let m = mailbox_manager();
    let create = |result: Vec<wire::TaskResultField>| {
        create_task(
            State(m.clone()),
            Extension(Cap::Root),
            caller("alice"),
            Proto(wire::CreateTaskReq {
                to: Some("bob".into()),
                body: Some("review it".into()),
                result,
            }),
        )
    };
    // A malformed declaration creates nothing.
    let (status, _) = create(vec![result_field("verdict", "choice", &["only"])])
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        m.sessions
            .task_store()
            .all_tasks_async()
            .await
            .unwrap()
            .is_empty()
    );

    let Proto(created) = create(vec![
        result_field("verdict", "choice", &["approve", "changes"]),
        result_field("notes", "text", &[]),
    ])
    .await
    .unwrap();
    let task = created.task.unwrap();
    assert_eq!(task.result.len(), 2);
    assert_eq!(task.result[0].kind, "choice");
    assert_eq!(task.fields_json, None);

    for (fields, named) in [
        (vec![("verdict", "approve")], "notes is missing"),
        (
            vec![("verdict", "maybe"), ("notes", "x")],
            "verdict must be one of",
        ),
        (
            vec![("verdict", "approve"), ("notes", "x"), ("extra", "y")],
            "extra is not declared",
        ),
    ] {
        let (status, error) = finish_with(&m, &task.id, &fields).await.unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error.0.error.contains(named), "{}", error.0.error);
    }
    // A refused finish leaves the task open.
    let open = m
        .sessions
        .task_store()
        .task_any_async(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(open.status, crate::tasks::Status::Queued);

    let done = finish_with(
        &m,
        &task.id,
        &[("verdict", "changes"), ("notes", "rename it")],
    )
    .await
    .unwrap();
    assert_eq!(done.status, "done");
    let fields: serde_json::Value =
        serde_json::from_str(done.fields_json.as_deref().unwrap()).unwrap();
    assert_eq!(
        fields,
        serde_json::json!({"verdict": "changes", "notes": "rename it"})
    );
    // Persisted: a reread keeps the declaration and the values.
    let stored = m
        .sessions
        .task_store()
        .task_any_async(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.result.len(), 2);
    assert!(stored.fields.is_some());
}

#[tokio::test]
async fn a_finish_with_fields_by_anyone_but_the_recipient_shows_nothing_of_the_declaration() {
    let m = mailbox_manager();
    let Proto(created) = create_task(
        State(m.clone()),
        Extension(Cap::Root),
        caller("alice"),
        Proto(wire::CreateTaskReq {
            to: Some("bob".into()),
            body: Some("review it".into()),
            result: vec![result_field("verdict", "choice", &["approve", "changes"])],
        }),
    )
    .await
    .unwrap();
    let task = created.task.unwrap();
    let (unknown, _) = finish_as(&m, "carol", "0000000000000000", &[("extra", "y")])
        .await
        .unwrap_err();
    let (plain, plain_error) = finish_as(&m, "carol", &task.id, &[]).await.unwrap_err();
    for fields in [vec![("extra", "y")], vec![("verdict", "maybe")]] {
        for who in ["carol", "alice"] {
            let (status, error) = finish_as(&m, who, &task.id, &fields).await.unwrap_err();
            assert_eq!(status, unknown);
            assert_eq!(status, plain);
            // The same refusal as a finish without fields: no field names, no choices.
            assert_eq!(error.0.error, plain_error.0.error);
            assert!(!error.0.error.contains("verdict"), "{}", error.0.error);
        }
    }
    let open = m
        .sessions
        .task_store()
        .task_any_async(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(open.status, crate::tasks::Status::Queued);
}

#[tokio::test]
async fn fields_are_refused_on_tasks_without_a_declaration_and_on_other_updates() {
    let m = mailbox_manager();
    let task = mailbox_task(&m, "alice", "bob", "plain").await.unwrap();
    let (status, error) = finish_with(&m, &task.id, &[("x", "1")]).await.unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error.0.error.contains("declares no result fields"),
        "{}",
        error.0.error
    );
    let (status, error) = update_task(
        State(m.clone()),
        Extension(Cap::scoped("bob")),
        HeaderMap::new(),
        Path(task.id.clone()),
        Proto(wire::UpdateTaskReq {
            status: Some("failed".into()),
            note: None,
            skip_checks: None,
            fields: [("x".to_owned(), "1".to_owned())].into(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(error.0.error.contains("Only a finish"), "{}", error.0.error);
    finish_with(&m, &task.id, &[]).await.unwrap();
}
