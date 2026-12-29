use super::super::ConfigMutation;
use super::*;
use crate::config::MountMode;

#[tokio::test]
async fn cache_configuration_removes_only_owned_links() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let project = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "repo".into(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: vec![crate::config::Mount {
            from: temp.join("shared").to_string_lossy().into_owned(),
            to: "target".into(),
            mode: crate::config::MountMode::Cache,
        }],
        ..Default::default()
    };
    let configured = Config {
        projects: vec![project],
        ..Default::default()
    };
    reconcile_store_links(&Store::default(), &Config::default(), &configured, None).unwrap();
    let link = checkout.join("target");
    let source = temp.join("shared");
    assert_eq!(std::fs::read_link(&link).unwrap(), source);
    let mut changed = configured.clone();
    changed.projects[0].mounts.clear();
    reconcile_store_links(&Store::default(), &configured, &changed, None).unwrap();
    std::fs::symlink_metadata(&link).unwrap_err();
    assert!(source.is_dir());
    std::os::unix::fs::symlink(temp.join("different"), &link).unwrap();
    reconcile_store_links(&Store::default(), &configured, &changed, None).unwrap_err();
    assert_eq!(std::fs::read_link(&link).unwrap(), temp.join("different"));
}

#[tokio::test]
async fn failed_reconciliation_restores_removed_links() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let source = temp.join("shared");
    let configured = Config {
        projects: vec![ProjectCfg {
            id: crate::storage_id::draft_identity(),
            name: "repo".into(),
            dir: checkout.to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: source.to_string_lossy().into_owned(),
                to: "old-target".into(),
                mode: MountMode::Cache,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    reconcile_store_links(&Store::default(), &Config::default(), &configured, None).unwrap();

    let mut changed = configured.clone();
    changed.projects[0].mounts[0].to = "occupied".into();
    std::fs::write(checkout.join("occupied"), "keep this file").unwrap();
    reconcile_store_links(&Store::default(), &configured, &changed, None).unwrap_err();

    assert_eq!(
        std::fs::read_link(checkout.join("old-target")).unwrap(),
        source
    );
    assert_eq!(
        std::fs::read_to_string(checkout.join("occupied")).unwrap(),
        "keep this file"
    );
}

#[tokio::test]
async fn a_changed_source_moves_the_link_and_a_failure_moves_it_back() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let with_source = |from: &str| Config {
        projects: vec![ProjectCfg {
            id: "0123456789abcdef".into(),
            name: "repo".into(),
            dir: checkout.to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: from.into(),
                to: "target".into(),
                mode: MountMode::Cache,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let external = |name: &str| with_source(&temp.join(name).to_string_lossy());
    let managed = with_source("");
    let link = checkout.join("target");
    let mut current = Config::default();
    // One host directory to another, then to managed storage and back.
    for next in [external("old"), external("new"), managed, external("old")] {
        reconcile_store_links(&Store::default(), &current, &next, None).unwrap();
        let project = &next.projects[0];
        let source = cache::source(project, &project.mounts[0]).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), source);
        current = next;
    }

    let mut failing = external("new");
    failing.projects[0].mounts.push(Mount {
        from: temp.join("other").to_string_lossy().into_owned(),
        to: "occupied".into(),
        mode: MountMode::Cache,
    });
    std::fs::write(checkout.join("occupied"), "keep this file").unwrap();
    reconcile_store_links(&Store::default(), &current, &failing, None).unwrap_err();
    assert_eq!(std::fs::read_link(&link).unwrap(), temp.join("old"));
}

#[tokio::test]
async fn later_mount_failure_removes_earlier_additions_and_restores_removals() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let old = Config {
        projects: vec![ProjectCfg {
            id: crate::storage_id::draft_identity(),
            name: "repo".into(),
            dir: checkout.to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: temp.join("source").to_string_lossy().into_owned(),
                to: "old".into(),
                mode: MountMode::Cache,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    reconcile_store_links(&Store::default(), &Config::default(), &old, None).unwrap();
    let mut next = old.clone();
    next.projects[0].mounts[0].to = "new".into();
    let mut conflict = next.projects[0].mounts[0].clone();
    conflict.to = "occupied".into();
    next.projects[0].mounts.push(conflict);
    std::fs::write(checkout.join("occupied"), "preserve").unwrap();
    reconcile_store_links(&Store::default(), &old, &next, None).unwrap_err();
    assert_eq!(
        std::fs::read_link(checkout.join("old")).unwrap(),
        temp.join("source")
    );
    std::fs::symlink_metadata(checkout.join("new")).unwrap_err();
    assert_eq!(
        std::fs::read_to_string(checkout.join("occupied")).unwrap(),
        "preserve"
    );
}

#[tokio::test]
async fn config_save_failure_rolls_back_added_and_removed_links() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let old = Config {
        projects: vec![ProjectCfg {
            id: crate::storage_id::draft_identity(),
            name: "repo".into(),
            dir: checkout.to_string_lossy().into_owned(),
            mounts: vec![Mount {
                from: temp.join("source").to_string_lossy().into_owned(),
                to: "old".into(),
                mode: MountMode::Cache,
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let manager = super::super::tests::Fixture::new(old.clone());
    let old = manager.config().await;
    reconcile_store_links(&Store::default(), &Config::default(), &old, None).unwrap();
    let _fault = crate::paths::fail_writes(
        &manager
            .cfg_path
            .parent()
            .unwrap()
            .join("projects")
            .join(format!("{}.toml", old.projects[0].id)),
    );
    manager
        .update_cfg(ConfigMutation::Projects, |cfg| {
            cfg.projects[0].mounts[0].to = "new".into();
            Ok(())
        })
        .await
        .unwrap_err();
    assert_eq!(
        std::fs::read_link(checkout.join("old")).unwrap(),
        temp.join("source")
    );
    std::fs::symlink_metadata(checkout.join("new")).unwrap_err();
    assert_eq!(manager.config().await.projects[0].mounts[0].to, "old");
}

#[test]
fn rollback_preserves_replaced_links_and_continues_after_cleanup_failures() {
    let root = crate::test_support::fixture("transaction-cache-rollback");
    let owned = root.join("owned");
    let replaced = root.join("replaced");
    let restored = root.join("restored");
    let occupied = root.join("occupied");
    let source = root.join("source");
    let foreign = root.join("foreign");
    std::os::unix::fs::symlink(&source, &owned).unwrap();
    std::os::unix::fs::symlink(&foreign, &replaced).unwrap();
    std::fs::write(&occupied, "preserve").unwrap();
    let changes = LinkChanges {
        added: vec![
            (owned.clone(), source.clone()),
            (replaced.clone(), source.clone()),
        ],
        removed: vec![
            (restored.clone(), source.clone()),
            (occupied.clone(), source.clone()),
        ],
    };
    for _ in 0..2 {
        let error = changes.rollback_error(anyhow::anyhow!("original save failure"));
        let message = format!("{error:#}");
        assert!(message.contains("original save failure"));
        assert!(message.contains("restoring cache links also failed"));
        assert!(message.contains("changed during rollback"));
        assert!(message.contains(occupied.to_str().unwrap()));
        assert_eq!(
            std::fs::symlink_metadata(&owned).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(std::fs::read_link(&replaced).unwrap(), foreign);
        assert_eq!(std::fs::read_link(&restored).unwrap(), source);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"preserve");
    }
}

fn cache_project(temp: &Path, checkout: &Path) -> ProjectCfg {
    ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "repo".into(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: vec![Mount {
            from: temp.join("source").to_string_lossy().into_owned(),
            to: "node_modules".into(),
            mode: MountMode::Cache,
        }],
        ..Default::default()
    }
}

#[tokio::test]
async fn agent_commit_ignores_an_occupied_cache_path_in_an_unchanged_project() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let manager = super::super::tests::Fixture::new(Config {
        projects: vec![cache_project(&temp, &checkout)],
        sessions: vec![crate::config::SessionCfg::named("agent")],
        ..Default::default()
    });
    let old = manager.config().await;
    reconcile_store_links(&Store::default(), &Config::default(), &old, None).unwrap();
    // `rm -rf node_modules && npm i` replaces the link with a real directory.
    std::fs::remove_file(checkout.join("node_modules")).unwrap();
    std::fs::create_dir(checkout.join("node_modules")).unwrap();

    manager
        .update_cfg(ConfigMutation::Agents, |cfg| {
            cfg.sessions[0].label = Some("renamed".into());
            Ok(())
        })
        .await
        .unwrap();
    assert!(
        std::fs::symlink_metadata(checkout.join("node_modules"))
            .unwrap()
            .is_dir()
    );
}

#[tokio::test]
async fn commits_that_keep_projects_skip_the_link_walk() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let old = Config {
        projects: vec![cache_project(&temp, &checkout)],
        ..Default::default()
    };
    let mut agents = old.clone();
    agents
        .sessions
        .push(crate::config::SessionCfg::named("agent"));
    assert!(!links_affected(&old, &agents, None));
    // The checkout was never linked, so an unchanged project proves nothing is touched.
    reconcile_store_links(&Store::default(), &old, &agents, None).unwrap();
    std::fs::symlink_metadata(checkout.join("node_modules")).unwrap_err();

    let mut moved = old.clone();
    moved.projects[0].mounts[0].from = temp.join("other").to_string_lossy().into_owned();
    assert!(links_affected(&old, &moved, None));
    assert!(links_affected(&Config::default(), &old, None));
    let mut dropped = old.clone();
    dropped.projects.clear();
    assert!(links_affected(&old, &dropped, None));
}

#[tokio::test]
async fn missing_main_checkout_does_not_fail_link_reconciliation() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("gone");
    let cfg = Config {
        projects: vec![cache_project(&temp, &checkout)],
        ..Default::default()
    };
    reconcile_store_links(&Store::default(), &Config::default(), &cfg, None).unwrap();
    assert!(!checkout.exists());
}

#[tokio::test]
async fn saving_an_unchanged_project_repairs_its_links_only() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    let other = temp.join("other");
    std::fs::create_dir_all(&checkout).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let mut neighbour = cache_project(&temp.join("neighbour"), &other);
    neighbour.name = "other".into();
    let saved = cache_project(&temp, &checkout);
    let id = saved.id.clone();
    let manager = super::super::tests::Fixture::new(Config {
        projects: vec![saved, neighbour],
        ..Default::default()
    });
    let old = manager.config().await;
    reconcile_store_links(&Store::default(), &Config::default(), &old, None).unwrap();
    // `git clean -fdx` drops the link here; the neighbour's path is occupied.
    std::fs::remove_file(checkout.join("node_modules")).unwrap();
    std::fs::remove_file(other.join("node_modules")).unwrap();
    std::fs::create_dir(other.join("node_modules")).unwrap();

    manager.save_project_unchanged(&id).await.unwrap();
    assert_eq!(
        std::fs::read_link(checkout.join("node_modules")).unwrap(),
        temp.join("source")
    );
    assert!(
        std::fs::symlink_metadata(other.join("node_modules"))
            .unwrap()
            .is_dir()
    );
    assert!(links_affected(&old, &old, Some(&id)));
    assert!(!links_affected(&old, &old, Some("removed-project")));
}
