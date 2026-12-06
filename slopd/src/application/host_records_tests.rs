//! Saved host records preserve identities and publish only committed changes.
use super::*;
use crate::config::{Config, ProjectCfg, SessionCfg};

fn fixture() -> (Arc<SessionRuntime>, HostRecords) {
    let manager = crate::session::test_manager(Config {
        projects: vec![ProjectCfg {
            name: "repo".into(),
            dir: "/tmp".into(),
            ..Default::default()
        }],
        sessions: vec![SessionCfg {
            name: "agent".into(),
            project: "repo".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let records = HostRecords::new(manager.workspace.clone(), manager.config_authority.clone());
    (manager, records)
}

#[tokio::test]
async fn host_creation_serializes_identity_and_failed_save_does_not_publish() {
    let (manager, records) = fixture();
    records
        .remember(&manager, "shell", "repo", "/old")
        .await
        .unwrap();
    let (one, two) = tokio::join!(
        records.remember(&manager, "one", "repo", "/one"),
        records.remember(&manager, "two", "repo", "/two"),
    );
    one.unwrap();
    two.unwrap();
    let cfg = manager.config().await;
    let ids: std::collections::HashSet<_> = cfg.host_terminals.iter().map(|tab| &tab.id).collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|id| crate::storage_id::valid(id)));
    let before = std::fs::read(manager.cfg_path()).unwrap();
    let directory = manager
        .cfg_path()
        .parent()
        .unwrap()
        .join("data/host_shells");
    let backup = directory.with_extension("saved");
    std::fs::rename(&directory, &backup).unwrap();
    std::fs::write(&directory, "blocked").unwrap();
    records
        .remember(&manager, "failed", "repo", "/failed")
        .await
        .unwrap_err();
    assert_eq!(manager.config().await.host_terminals.len(), 3);
    assert_eq!(std::fs::read(manager.cfg_path()).unwrap(), before);
    std::fs::remove_file(&directory).unwrap();
    std::fs::rename(&backup, &directory).unwrap();
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn remembered_host_edits_preserve_labels_and_reject_agent_collisions() {
    let (manager, records) = fixture();
    records
        .remember(&manager, "shell", "repo", "/old")
        .await
        .unwrap();
    let id = manager.config().await.host_terminals[0].id.clone();
    assert!(crate::storage_id::valid(&id));
    manager.sync_from_config().await;
    manager
        .edits()
        .set_label("shell", "  My shell  ".into())
        .await
        .unwrap();
    records
        .remember(&manager, "shell", "repo", "/new")
        .await
        .unwrap();
    let cfg = manager.config().await;
    assert_eq!(cfg.host_terminals.len(), 1);
    assert_eq!(cfg.host_terminals[0].id, id);
    assert_eq!(cfg.host_terminals[0].label.as_deref(), Some("My shell"));
    assert_eq!(cfg.host_terminals[0].path, "/new");
    assert!(cfg.host_terminals[0].autostart);
    assert!(
        records
            .remember(&manager, "agent", "repo", "/collision")
            .await
            .unwrap_err()
            .to_string()
            .contains("conflicts")
    );
    assert_eq!(manager.config().await.host_terminals.len(), 1);
    std::fs::remove_dir_all(manager.cfg_path().parent().unwrap()).unwrap();
}

#[tokio::test]
async fn absent_path_updates_do_not_create_shell_records() {
    let (manager, records) = fixture();
    let saved = records
        .remember_path(&manager, "missing", "/new")
        .await
        .unwrap();
    assert!(!saved.changed);
    assert!(saved.project.is_none());
    assert!(manager.config().await.host_terminals.is_empty());
}

#[tokio::test]
async fn cancelled_registration_finishes_publication_and_releases_guard() {
    let (manager, records) = fixture();
    let committed = Arc::new(tokio::sync::Barrier::new(2));
    let release = Arc::new(tokio::sync::Notify::new());
    *manager.workspace.configuration.commit_pause.lock().unwrap() =
        Some((committed.clone(), release.clone()));
    let sessions = manager.clone();
    let caller =
        tokio::spawn(async move { records.remember(&sessions, "shell", "repo", "/saved").await });
    committed.wait().await;
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert!(manager.config().await.host_terminals.is_empty());
    release.notify_one();
    manager
        .session_operation(async {
            let cfg = manager.config().await;
            assert_eq!(cfg.host_terminals.len(), 1);
            assert_eq!(cfg.host_terminals[0].path, "/saved");
            assert_eq!(
                Config::load(manager.cfg_path())
                    .await
                    .unwrap()
                    .host_terminals[0]
                    .id,
                cfg.host_terminals[0].id
            );
        })
        .await;
}

#[tokio::test]
async fn legacy_host_tab_names_are_renamed_and_keep_their_tmux_session() {
    let (manager, records) = fixture();
    // Names the previous build saved for projects such as `~proj` or `+infra`.
    for name in ["~proj-zsh", "+infra-zsh", "shell"] {
        records
            .remember(&manager, name, "repo", "/tmp")
            .await
            .unwrap();
    }
    // `infra-zsh` is taken by a surviving unrelated session, so the rename skips it.
    for name in ["~proj-zsh", "infra-zsh"] {
        manager
            .tmux
            .spawn(name, "/tmp", 80, 24, &["sleep".into(), "60".into()], false)
            .await
            .unwrap();
    }
    records.migrate_legacy_names(&manager).await.unwrap();
    let mut names: Vec<_> = manager
        .config()
        .await
        .host_terminals
        .iter()
        .map(|tab| tab.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["infra-zsh-2", "proj-zsh", "shell"]);
    let listed = manager.tmux.list_checked().await.unwrap();
    assert!(listed.iter().any(|name| name == "proj-zsh"), "{listed:?}");
    assert!(!listed.iter().any(|name| name == "~proj-zsh"), "{listed:?}");
    // Reconciliation now restores a live row for the migrated tab.
    manager.sync_from_config().await;
    assert!(
        manager
            .session_role("proj-zsh")
            .await
            .is_some_and(crate::session::SessionRole::is_host)
    );
    // A second pass has nothing left to rename.
    records.migrate_legacy_names(&manager).await.unwrap();
    for name in ["proj-zsh", "infra-zsh"] {
        drop(manager.tmux.kill(name).await);
    }
}

#[tokio::test]
async fn legacy_host_tab_migration_waits_for_a_readable_tmux_listing() {
    let (manager, records) = fixture();
    records
        .remember(&manager, "~proj-zsh", "repo", "/tmp")
        .await
        .unwrap();
    manager
        .tmux
        .spawn(
            "~proj-zsh",
            "/tmp",
            80,
            24,
            &["sleep".into(), "60".into()],
            true,
        )
        .await
        .unwrap();
    manager.tmux.fail_next_list_for_test();
    assert!(records.migrate_legacy_names(&manager).await.is_err());
    assert_eq!(manager.config().await.host_terminals[0].name, "~proj-zsh");
    // The next start reads tmux and moves the shell with its record.
    records.migrate_legacy_names(&manager).await.unwrap();
    assert_eq!(manager.config().await.host_terminals[0].name, "proj-zsh");
    let listed = manager.tmux.list_checked().await.unwrap();
    assert!(listed.iter().any(|name| name == "proj-zsh"), "{listed:?}");
    drop(manager.tmux.kill("proj-zsh").await);
}

#[tokio::test]
async fn legacy_host_tabs_keep_shells_moved_before_an_interrupted_commit() {
    let (manager, records) = fixture();
    // `~my-zsh` and `+my-zsh` share the slug `my-zsh`; `~other-zsh` lost its stamp.
    for name in ["~my-zsh", "+my-zsh", "~other-zsh"] {
        records
            .remember(&manager, name, "repo", "/tmp")
            .await
            .unwrap();
    }
    // An earlier start stamped and moved the shells, then stopped before the commit.
    for (name, legacy) in [
        ("my-zsh", Some("~my-zsh")),
        ("my-zsh-2", Some("+my-zsh")),
        ("other-zsh", None),
    ] {
        manager
            .tmux
            .spawn(name, "/tmp", 80, 24, &["sleep".into(), "60".into()], true)
            .await
            .unwrap();
        if let Some(legacy) = legacy {
            manager
                .tmux
                .set_option(name, "@slopworld_legacy_host_name", legacy)
                .await
                .unwrap();
        }
    }
    records.migrate_legacy_names(&manager).await.unwrap();
    let names = |cfg: crate::config::Config| -> Vec<(String, String)> {
        let mut names: Vec<_> = cfg
            .host_terminals
            .iter()
            .map(|tab| (tab.name.clone(), tab.path.clone()))
            .collect();
        names.sort();
        names
    };
    let first = names(manager.config().await);
    let mut saved: Vec<_> = first.iter().map(|(name, _)| name.clone()).collect();
    saved.sort();
    // Stamped shells keep their names; an unstamped session is never taken over.
    assert_eq!(saved, ["my-zsh", "my-zsh-2", "other-zsh-2"]);
    let ordered = manager.config().await.host_terminals;
    assert_eq!(ordered[0].name, "my-zsh");
    assert_eq!(ordered[1].name, "my-zsh-2");
    // The migration converged: a second run changes nothing.
    records.migrate_legacy_names(&manager).await.unwrap();
    assert_eq!(names(manager.config().await), first);
    for name in ["my-zsh", "my-zsh-2", "other-zsh"] {
        drop(manager.tmux.kill(name).await);
    }
}
