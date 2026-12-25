use super::*;
use std::future::Future;

fn entries(count: u64) -> Vec<crate::sandbox::StoredState> {
    (0..count)
        .map(|index| crate::sandbox::StoredState {
            kind: "orphan".into(),
            key: index.to_string(),
            session: None,
            project: None,
            path: String::new(),
            bytes: 0,
            modified: 0,
        })
        .collect()
}

#[tokio::test]
async fn measurements_overlap_with_bounded_workers_and_preserve_order() {
    let (started, mut starts) = tokio::sync::mpsc::unbounded_channel();
    let (release, released) = std::sync::mpsc::channel();
    let released = std::sync::Arc::new(std::sync::Mutex::new(released));
    let task = tokio::spawn(measure_entries(entries(8), move |mut entry| {
        let index: u64 = entry.key.parse().unwrap();
        started.send(index).unwrap();
        if index < 4 {
            released
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap();
        }
        entry.bytes = index + 1;
        entry
    }));
    let mut admitted = Vec::new();
    for _ in 0..4 {
        admitted.push(
            tokio::time::timeout(std::time::Duration::from_secs(20), starts.recv())
                .await
                .unwrap()
                .unwrap(),
        );
    }
    admitted.sort_unstable();
    assert_eq!(admitted, vec![0, 1, 2, 3]);
    assert_eq!(
        starts.try_recv().unwrap_err(),
        tokio::sync::mpsc::error::TryRecvError::Empty
    );
    for _ in 0..4 {
        release.send(()).unwrap();
    }
    let measured = task.await.unwrap().unwrap();
    assert_eq!(
        measured.iter().map(|entry| entry.bytes).collect::<Vec<_>>(),
        (1..=8).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_slow_first_measurement_does_not_hold_back_later_ones() {
    let (started, mut starts) = tokio::sync::mpsc::unbounded_channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = std::sync::Arc::new(std::sync::Mutex::new(released));
    let task = tokio::spawn(measure_entries(entries(5), move |mut entry| {
        let index: u64 = entry.key.parse().unwrap();
        started.send(index).unwrap();
        if index == 0 {
            // A failing test drops `release`, which ends this wait too.
            released.lock().unwrap().recv().unwrap();
        }
        entry.bytes = index + 1;
        entry
    }));
    // The first entry is still held: the last one takes a slot a finished one freed.
    let mut admitted = Vec::new();
    for _ in 0..5 {
        admitted.push(
            tokio::time::timeout(std::time::Duration::from_secs(20), starts.recv())
                .await
                .expect("every entry starts while the first is held")
                .unwrap(),
        );
    }
    admitted.sort_unstable();
    assert_eq!(admitted, vec![0, 1, 2, 3, 4]);
    release.send(()).unwrap();
    let measured = task.await.unwrap().unwrap();
    assert_eq!(
        measured.iter().map(|entry| entry.bytes).collect::<Vec<_>>(),
        (1..=5).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn inventory_retains_expired_trash_for_both_size_modes() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let private = crate::sandbox::state_dir(&session).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "remember me").unwrap();
    let expired = crate::sandbox::trash_state(&session, "reset")
        .unwrap()
        .unwrap();
    std::fs::File::open(&expired)
        .unwrap()
        .set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(15 * 24 * 60 * 60),
        )
        .unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "fresh state").unwrap();
    let recent = crate::sandbox::trash_state(&session, "recent")
        .unwrap()
        .unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "current state").unwrap();

    let quick = stored_states(
        std::sync::Arc::new(cfg.clone()),
        cfg.sessions.clone(),
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        quick.iter().filter(|entry| entry.kind == "trash").count(),
        2
    );
    assert!(quick.iter().all(|entry| entry.bytes == 0));
    assert!(expired.exists());

    // Inventory remains read-only, including repeated measured scans.
    for _ in 0..2 {
        let measured = stored_states(std::sync::Arc::new(cfg.clone()), cfg.sessions.clone(), true)
            .await
            .unwrap();
        assert_eq!(
            measured
                .iter()
                .filter(|entry| entry.kind == "trash")
                .count(),
            2
        );
        assert!(
            measured
                .iter()
                .any(|entry| entry.kind == "active" && entry.bytes > 0)
        );
        assert!(expired.exists());
        assert!(recent.exists() && private.exists());
    }
}

#[tokio::test]
async fn administration_protects_configured_state_and_repeated_cleanup_preserves_it() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let application = crate::application::test_application(cfg.clone());
    let private = crate::sandbox::state_dir(&session).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "retained").unwrap();
    assert!(
        delete_stored_state(
            &application,
            root(&application),
            "orphan",
            &session.state_id
        )
        .await
        .is_err()
    );
    assert!(
        delete_stored_state(&application, root(&application), "trash", "../escape")
            .await
            .is_err()
    );
    let archived = crate::sandbox::trash_state(&session, "reset")
        .unwrap()
        .unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "current").unwrap();
    for _ in 0..2 {
        empty_trash(&application, root(&application)).await.unwrap();
        assert!(!archived.exists());
        assert_eq!(
            std::fs::read_to_string(private.join("memory")).unwrap(),
            "current"
        );
    }
    let unowned = crate::application::test_application(Config::default());
    delete_stored_state(&unowned, root(&unowned), "orphan", &session.state_id)
        .await
        .unwrap();
    assert!(!private.exists());
}

/// A temporary worker or errand lives only in the live map, yet owns a private-state dir
/// while it runs: it is listed as its own and cannot be deleted as orphaned.
#[tokio::test]
async fn a_running_temporary_worker_state_is_active_and_cannot_be_deleted_as_orphaned() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let application = crate::application::test_application(Config::default());
    let worker = crate::config::SessionCfg::named("one-shot").with_state_id("fedcba9876543210");
    application
        .sessions
        .register_temporary_worker(&worker)
        .await;
    let private = crate::sandbox::state_dir(&worker).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "running").unwrap();

    let entries = stored_states(
        application.sessions.config().await,
        application.sessions.agent_owners().await,
        false,
    )
    .await
    .unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.key == worker.state_id)
        .unwrap();
    assert_eq!(entry.kind, "active");
    assert_eq!(entry.session.as_deref(), Some("one-shot"));

    delete_stored_state(&application, root(&application), "orphan", &worker.state_id)
        .await
        .unwrap_err();
    assert_eq!(
        std::fs::read_to_string(private.join("memory")).unwrap(),
        "running"
    );
}

// Isolated test processes keep this one-shot blocking-worker gate local to a test.
type CleanupPause = (
    std::sync::Arc<tokio::sync::Notify>,
    std::sync::mpsc::Receiver<()>,
);
static CLEANUP_PAUSE: std::sync::Mutex<Option<CleanupPause>> = std::sync::Mutex::new(None);

pub(super) fn pause_cleanup() {
    let pause = CLEANUP_PAUSE.lock().unwrap().take();
    if let Some((reached, release)) = pause {
        reached.notify_one();
        release
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
    }
}

static REMOVAL_PAUSE: std::sync::Mutex<Option<CleanupPause>> = std::sync::Mutex::new(None);

pub(super) fn pause_removal() {
    let pause = REMOVAL_PAUSE.lock().unwrap().take();
    if let Some((reached, release)) = pause {
        reached.notify_one();
        release
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
    }
}

#[tokio::test]
async fn deletion_removes_detached_trees_without_holding_the_session_boundary() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let application = crate::application::test_application(cfg.clone());
    let private = crate::sandbox::state_dir(&session).unwrap();
    for empty_all in [false, true] {
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("memory"), "large tree").unwrap();
        let archived = crate::sandbox::trash_state(&session, "reset")
            .unwrap()
            .unwrap();
        let key = archived.file_name().unwrap().to_str().unwrap().to_owned();
        let reached = std::sync::Arc::new(tokio::sync::Notify::new());
        let (release, receiver) = std::sync::mpsc::channel();
        *REMOVAL_PAUSE.lock().unwrap() = Some((reached.clone(), receiver));
        let owner = application.clone();
        let request = tokio::spawn(async move { delete_archive(&owner, empty_all, &key).await });
        tokio::time::timeout(std::time::Duration::from_secs(20), reached.notified())
            .await
            .unwrap();

        drop(
            application
                .sessions
                .session_boundary_fixture()
                .try_write()
                .expect("removal must run outside the session boundary"),
        );
        assert!(!archived.exists());
        assert!(
            stored_states(
                std::sync::Arc::new(cfg.clone()),
                cfg.sessions.clone(),
                false
            )
            .await
            .unwrap()
            .iter()
            .all(|entry| entry.kind != "trash")
        );
        release.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(20), request)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let detached = crate::sandbox::state_root().join(".deleting");
        assert_eq!(std::fs::read_dir(&detached).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn inventory_during_trash_metadata_publication_preserves_old_state() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let application = crate::application::test_application(cfg.clone());
    let private = crate::sandbox::state_dir(&session).unwrap();
    std::fs::create_dir_all(&private).unwrap();
    std::fs::write(private.join("memory"), "recover me").unwrap();
    std::fs::File::open(&private)
        .unwrap()
        .set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(15 * 24 * 60 * 60),
        )
        .unwrap();

    application
        .sessions
        .session_operation(async {
            // Hold the exact filesystem stage between trash_state's rename and metadata
            // write. A root inventory GET bypasses this boundary and must be harmless.
            let trash = private.parent().unwrap().join(".trash");
            std::fs::create_dir_all(&trash).unwrap();
            let archived = trash.join("pending-reset");
            std::fs::rename(&private, &archived).unwrap();
            for sizes in [false, true, true] {
                stored_states(
                    std::sync::Arc::new(cfg.clone()),
                    cfg.sessions.clone(),
                    sizes,
                )
                .await
                .unwrap();
                assert_eq!(
                    std::fs::read_to_string(archived.join("memory")).unwrap(),
                    "recover me"
                );
            }
            std::fs::write(
                archived.join(".slopworld-session.toml"),
                toml::to_string(&session).unwrap(),
            )
            .unwrap();
            crate::sandbox::restore_stored_state("pending-reset", &cfg.sessions).unwrap();
            crate::sandbox::finish_restored_state(&session).unwrap();
            assert_eq!(
                std::fs::read_to_string(private.join("memory")).unwrap(),
                "recover me"
            );
        })
        .await;
}

async fn delete_archive(owner: &Application, empty_all: bool, key: &str) -> Result<()> {
    if empty_all {
        empty_trash(owner, root(owner)).await
    } else {
        delete_stored_state(owner, root(owner), "trash", key).await
    }
}

fn root(application: &Application) -> Requester {
    Requester {
        cap: Cap::Root,
        root_generation: Some(application.config_authority.root_generation()),
    }
}

#[tokio::test]
async fn deletion_queued_behind_the_boundary_refuses_a_credential_revoked_meanwhile() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let application = crate::application::test_application(Config {
        sessions: vec![session.clone()],
        ..Default::default()
    });
    let private = crate::sandbox::state_dir(&session).unwrap();
    for (rotate, empty_all) in [(true, false), (true, true), (false, false), (false, true)] {
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("memory"), "keep me").unwrap();
        let archived = crate::sandbox::trash_state(&session, "reset")
            .unwrap()
            .unwrap();
        let key = archived.file_name().unwrap().to_str().unwrap().to_owned();
        let revoked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let requester = if rotate {
            root(&application)
        } else {
            Requester {
                cap: Cap::Scoped(crate::credentials::AgentCredential {
                    grantor: "agent".into(),
                    revoked: revoked.clone(),
                }),
                root_generation: None,
            }
        };
        let (request,) = application
            .sessions
            .session_operation(async {
                // The spawned request does not inherit this scope, so it queues for the boundary.
                let owner = application.clone();
                let request = tokio::spawn(async move {
                    if empty_all {
                        empty_trash(&owner, requester).await
                    } else {
                        delete_stored_state(&owner, requester, "trash", &key).await
                    }
                });
                if rotate {
                    Configuration::new(&application)
                        .patch_config(
                            serde_json::json!({"daemon":{"token":format!("rotated-{empty_all}")}}),
                        )
                        .await
                        .unwrap();
                } else {
                    revoked.store(true, std::sync::atomic::Ordering::Release);
                }
                (request,)
            })
            .await;
        let error = tokio::time::timeout(std::time::Duration::from_secs(20), request)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(
            error.downcast_ref::<CapabilityRevoked>().is_some(),
            "{error:#}"
        );
        assert_eq!(
            std::fs::read_to_string(archived.join("memory")).unwrap(),
            "keep me"
        );
        std::fs::remove_dir_all(&archived).unwrap();
    }
}

#[tokio::test]
async fn canceled_blocking_cleanup_excludes_restore_until_deletion_finishes() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let application = crate::application::test_application(Config {
        sessions: vec![session.clone()],
        ..Default::default()
    });
    let private = crate::sandbox::state_dir(&session).unwrap();
    for empty_all in [false, true] {
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("memory"), "archive").unwrap();
        let archived = crate::sandbox::trash_state(&session, "reset")
            .unwrap()
            .unwrap();
        let key = archived.file_name().unwrap().to_str().unwrap().to_owned();
        let reached = std::sync::Arc::new(tokio::sync::Notify::new());
        let (release, receiver) = std::sync::mpsc::channel();
        *CLEANUP_PAUSE.lock().unwrap() = Some((reached.clone(), receiver));
        let owner = application.clone();
        let delete_key = key.clone();
        let request = tokio::spawn(async move {
            // Root mutation middleware owns this outer scope. Cleanup must inherit
            // its guard and keep it after this request is aborted.
            owner
                .sessions
                .session_operation(async { delete_archive(&owner, empty_all, &delete_key).await })
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(20), reached.notified())
            .await
            .unwrap();
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        application
            .sessions
            .session_boundary_fixture()
            .try_write()
            .unwrap_err();
        assert!(archived.join("memory").exists());

        let restore = crate::application::SessionEdits::new(&application);
        let restore = restore.restore_stored_state(&key);
        tokio::pin!(restore);
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(restore.as_mut().poll(cx)))
                .await
                .is_pending()
        );
        release.send(()).unwrap();
        let result = tokio::time::timeout(std::time::Duration::from_secs(20), restore)
            .await
            .unwrap();
        assert!(result.is_err(), "restore must see the completed deletion");
        assert!(!archived.exists());
        let detached = crate::sandbox::state_root().join(".deleting");
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while std::fs::read_dir(&detached).unwrap().count() > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a cancelled deletion must still remove its detached tree");
        assert!(
            !private.exists(),
            "cleanup must not race a rename into active state"
        );
        drop(
            application
                .sessions
                .session_boundary_fixture()
                .try_write()
                .unwrap(),
        );
    }
}

#[tokio::test]
async fn cleanup_waits_for_restore_and_preserves_restored_contents() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    let session = crate::config::SessionCfg::named("agent").with_state_id("0123456789abcdef");
    let cfg = Config {
        sessions: vec![session.clone()],
        ..Default::default()
    };
    let application = crate::application::test_application(cfg.clone());
    let private = crate::sandbox::state_dir(&session).unwrap();
    for empty_all in [false, true] {
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("memory"), "restored").unwrap();
        let archived = crate::sandbox::trash_state(&session, "reset")
            .unwrap()
            .unwrap();
        let key = archived.file_name().unwrap().to_str().unwrap().to_owned();
        let (request, expected_success) = application
            .sessions
            .session_operation(async {
                let owner = application.clone();
                let delete_key = key.clone();
                let (started, admitted) = tokio::sync::oneshot::channel();
                let request = tokio::spawn(async move {
                    let operation = delete_archive(&owner, empty_all, &delete_key);
                    tokio::pin!(operation);
                    // Poll admission while the restore boundary is held, then signal
                    // only once cleanup is demonstrably waiting on that boundary.
                    std::future::poll_fn(|cx| {
                        assert!(operation.as_mut().poll(cx).is_pending());
                        std::task::Poll::Ready(())
                    })
                    .await;
                    started.send(()).unwrap();
                    operation.await
                });
                admitted.await.unwrap();
                assert!(archived.join("memory").exists());
                crate::sandbox::restore_stored_state(&key, &cfg.sessions).unwrap();
                crate::sandbox::finish_restored_state(&session).unwrap();
                (request, empty_all)
            })
            .await;
        let result = tokio::time::timeout(std::time::Duration::from_secs(20), request)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.is_ok(), expected_success);
        assert_eq!(
            std::fs::read_to_string(private.join("memory")).unwrap(),
            "restored"
        );
        std::fs::remove_dir_all(&private).unwrap();
    }
}
