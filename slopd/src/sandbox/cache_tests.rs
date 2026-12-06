use super::*;

#[test]
fn failed_removal_rollback_reports_both_errors_without_overwriting_new_occupants() {
    let root = crate::test_support::fixture("cache-rollback");
    let first = root.join("first");
    let second = root.join("second");
    let links = vec![
        (first.clone(), root.join("cache-one")),
        (second.clone(), root.join("cache-two")),
    ];
    std::fs::write(&second, "new occupant").unwrap();
    for _ in 0..2 {
        let error = rollback_removal(&links, anyhow::anyhow!("original removal failure"));
        let message = format!("{error:#}");
        assert!(message.contains("original removal failure"));
        assert!(message.contains("restoring cache links also failed"));
        assert!(message.contains(second.to_str().unwrap()));
        assert_eq!(std::fs::read_link(&first).unwrap(), links[0].1);
        assert_eq!(std::fs::read(&second).unwrap(), b"new occupant");
    }
}

#[test]
fn later_mount_conflict_restores_earlier_removals_and_preserves_cache_contents() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let checkout = root.join("repo");
    std::fs::create_dir(&checkout).unwrap();
    let project = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: ["first", "second"]
            .into_iter()
            .map(|to| Mount {
                to: to.into(),
                mode: MountMode::Cache,
                from: String::new(),
            })
            .collect(),
        ..Default::default()
    };
    reconcile(&project, &checkout).unwrap();
    let first_source = source(&project, &project.mounts[0]).unwrap();
    std::fs::write(first_source.join("artifact"), "keep").unwrap();
    let second = checkout.join("second");
    std::fs::remove_file(&second).unwrap();
    symlink(root.join("foreign"), &second).unwrap();
    for _ in 0..2 {
        let error = remove_links(&project, &checkout).unwrap_err();
        assert!(error.to_string().contains("changed"));
        assert_eq!(
            std::fs::read_link(checkout.join("first")).unwrap(),
            first_source
        );
        assert_eq!(
            std::fs::read(first_source.join("artifact")).unwrap(),
            b"keep"
        );
        assert_eq!(std::fs::read_link(&second).unwrap(), root.join("foreign"));
    }
    std::fs::remove_file(&second).unwrap();
    reconcile(&project, &checkout).unwrap();
    let removed = remove_links(&project, &checkout).unwrap();
    assert_eq!(removed.len(), 2);
    restore_links(&removed).unwrap();
    require_links(&project, &checkout).unwrap();
}
use crate::config::{Config, NetworkMode, SessionCfg};

#[test]
fn caches_share_sources_across_worktrees_and_inventory_survives_removal() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let main = temp.join("main");
    let linked = temp.join("linked");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(&linked).unwrap();
    let p = ProjectCfg {
        id: "0123456789abcdef".into(),
        name: "repo".into(),
        dir: main.to_string_lossy().into_owned(),
        mounts: vec![
            Mount {
                from: "".into(),
                to: "target".into(),
                mode: MountMode::Cache,
            },
            Mount {
                from: temp.join("external").to_string_lossy().into_owned(),
                to: "deps".into(),
                mode: MountMode::Cache,
            },
        ],
        ..Default::default()
    };
    let cfg = Config {
        projects: vec![p.clone()],
        ..Default::default()
    };
    let s = SessionCfg {
        name: "agent".into(),
        project: p.name.clone(),
        network: NetworkMode::Host,
        state_id: crate::storage_id::draft_identity(),
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    };
    for (index, checkout) in [&main, &linked].into_iter().enumerate() {
        reconcile(&p, checkout).unwrap();
        let mut effective = p.clone();
        effective.dir = checkout.to_string_lossy().into_owned();
        let argv = super::super::build_argv(&cfg, &s, &effective).unwrap();
        for mount in &p.mounts {
            let src = source(&p, mount).unwrap();
            assert!(
                src.is_dir(),
                "reconciliation prepares relative cache storage"
            );
            if index == 1 {
                assert_eq!(std::fs::read(src.join("build-output")).unwrap(), b"cached");
            }
            assert!(argv.windows(3).any(|args| args[0] == "--bind"
                && args[1] == src.to_string_lossy()
                && args[2] == src.to_string_lossy()));
            assert_eq!(std::fs::read_link(checkout.join(&mount.to)).unwrap(), src);
            if index == 0 {
                std::fs::write(src.join("build-output"), "cached").unwrap();
            }
        }
    }
    let mut renamed = p.clone();
    renamed.name = "renamed".into();
    assert_eq!(
        source(&p, &p.mounts[0]).unwrap(),
        source(&renamed, &p.mounts[0]).unwrap()
    );
    let quick = inventory(&[renamed.clone()], false);
    let entries = inventory(&[renamed], true);
    assert_eq!((quick.len(), entries.len()), (2, 2));
    for (quick, measured) in quick.iter().zip(&entries) {
        assert_eq!(quick.path, measured.path);
        assert_eq!(quick.project, measured.project);
        assert_eq!(quick.kind, measured.kind);
        assert_eq!(quick.bytes, 0);
        assert_eq!(measured.bytes, 6);
    }
    assert!(entries.iter().any(|e| e.kind == "cache-managed"
        && e.project.as_deref() == Some("renamed")
        && e.bytes == 6));
    assert!(
        entries
            .iter()
            .any(|e| e.kind == "cache-external" && e.bytes == 6)
    );
    std::fs::remove_dir_all(linked).unwrap();
    assert!(
        source(&p, &p.mounts[0])
            .unwrap()
            .join("build-output")
            .exists()
    );
    let orphans = inventory(&[], true);
    assert!(
        orphans
            .iter()
            .any(|e| e.kind == "cache-managed" && e.project.is_none() && e.bytes == 6)
    );
    assert!(super::super::delete_stored_state("cache-managed", &p.id, &[]).is_err());
}

#[test]
fn cache_paths_reject_checkout_sources_traversal_and_metadata_destinations() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let mut p = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "p".into(),
        dir: temp.join("repo").to_string_lossy().into_owned(),
        ..Default::default()
    };
    for (from, to) in [
        ("".into(), "."),
        ("".into(), "../outside"),
        ("".into(), ".git/objects"),
        (format!("{}/target", p.dir), "target"),
        (format!("{}/.worktrees/feature", p.dir), "target"),
        ("/".into(), "target"),
        (
            crate::config::Config::path_in_use()
                .to_string_lossy()
                .into_owned(),
            "target",
        ),
    ] {
        p.mounts = vec![Mount {
            from,
            to: to.into(),
            mode: MountMode::Cache,
        }];
        assert!(
            crate::config::validate_mount_paths(&p).is_err(),
            "accepted {:?}",
            p.mounts
        );
    }
    p.mounts = vec![Mount {
        from: "".into(),
        to: "target".into(),
        mode: MountMode::Cache,
    }];
    crate::config::validate_mount_paths(&p).unwrap();
    let wire = serde_json::to_value(&p.mounts[0]).unwrap();
    assert_eq!(wire["mode"], "cache");
    let mount: Mount = serde_json::from_value(wire).unwrap();
    assert_eq!(mount.mode, MountMode::Cache);
    p.worktree_root = temp.join("custom-trees").to_string_lossy().into_owned();
    for path in [&p.worktree_root, &format!("{}/p/feature", p.worktree_root)] {
        assert!(
            validate(
                &p,
                &Mount {
                    from: path.clone(),
                    to: "target".into(),
                    mode: MountMode::Cache,
                }
            )
            .unwrap_err()
            .to_string()
            .contains("managed worktree storage")
        );
    }
}

#[test]
fn cache_links_preserve_output_and_reject_changed_targets() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let mut p = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "repo".into(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: vec![Mount {
            from: String::new(),
            to: "build/target".into(),
            mode: MountMode::Cache,
        }],
        ..Default::default()
    };
    let target = checkout.join("build/target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("artifact"), "mine").unwrap();
    let cache_source = source(&p, &p.mounts[0]).unwrap();
    assert!(reconcile(&p, &checkout).is_err());
    assert!(!cache_source.exists(), "refusal must not create the source");
    assert_eq!(
        std::fs::read_to_string(target.join("artifact")).unwrap(),
        "mine"
    );
    std::fs::remove_dir_all(&target).unwrap();
    std::fs::create_dir_all(&cache_source).unwrap();
    std::fs::write(cache_source.join("artifact"), "cached").unwrap();
    reconcile(&p, &checkout).unwrap();
    assert_eq!(
        std::fs::read_to_string(cache_source.join("artifact")).unwrap(),
        "cached"
    );
    assert_eq!(std::fs::read_link(&target).unwrap(), cache_source);
    std::fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(temp.join("other"), &target).unwrap();
    assert!(require_links(&p, &checkout).is_err());
    assert!(reconcile(&p, &checkout).is_err());
    remove_links(&p, &checkout).unwrap_err();
    assert_eq!(std::fs::read_link(&target).unwrap(), temp.join("other"));
    std::fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(&cache_source, &target).unwrap();
    let removed = remove_links(&p, &checkout).unwrap();
    assert!(!target.exists());
    restore_links(&removed).unwrap();
    assert_eq!(std::fs::read_link(&target).unwrap(), cache_source);
    p.mounts[0].to = "other/target".into();
    assert_ne!(cache_source, source(&p, &p.mounts[0]).unwrap());
    p.mounts[0].to = "build%2Ftarget".into();
    assert_ne!(cache_source, source(&p, &p.mounts[0]).unwrap());
}

#[test]
fn absolute_cache_destinations_keep_direct_mounts() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let destination = temp.join("absolute-target");
    let p = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "repo".into(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: vec![Mount {
            from: String::new(),
            to: destination.to_string_lossy().into_owned(),
            mode: MountMode::Cache,
        }],
        ..Default::default()
    };
    reconcile(&p, &checkout).unwrap();
    let s = SessionCfg {
        name: "agent".into(),
        project: p.name.clone(),
        network: NetworkMode::Host,
        state_id: crate::storage_id::draft_identity(),
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    };
    let cfg = Config {
        projects: vec![p.clone()],
        ..Default::default()
    };
    let src = source(&p, &p.mounts[0]).unwrap();
    assert!(!src.exists());
    let argv = super::super::build_argv(&cfg, &s, &p).unwrap();
    assert!(src.is_dir());
    assert!(argv.windows(3).any(|args| args[0] == "--bind"
        && args[1] == src.to_string_lossy()
        && args[2] == destination.to_string_lossy()));
    std::fs::symlink_metadata(&destination).unwrap_err();
}

#[test]
fn nested_managed_cache_destinations_are_refused_before_any_link_can_redirect_them() {
    let Some(temp) = crate::test_support::isolated() else {
        return;
    };
    let checkout = temp.join("repo");
    std::fs::create_dir_all(&checkout).unwrap();
    let secrets = temp.join("host-secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    let outer = temp.join("cache-target");
    let inner = outer.join("sub");
    let deeper = outer.join("link/deeper");
    let cache = |to: &Path| Mount {
        from: String::new(),
        to: to.to_string_lossy().into_owned(),
        mode: MountMode::Cache,
    };
    let mut p = ProjectCfg {
        id: crate::storage_id::draft_identity(),
        name: "repo".into(),
        dir: checkout.to_string_lossy().into_owned(),
        mounts: vec![cache(&outer), cache(&inner), cache(&deeper)],
        ..Default::default()
    };
    // A running agent with the outer cache can swap a nested source for a link
    // between any check and bwrap's mount, so nesting itself is refused.
    let outer_source = source(&p, &p.mounts[0]).unwrap();
    std::fs::create_dir_all(&outer_source).unwrap();
    std::os::unix::fs::symlink(&secrets, outer_source.join("link")).unwrap();
    let s = SessionCfg {
        name: "agent".into(),
        project: p.name.clone(),
        network: NetworkMode::Host,
        state_id: crate::storage_id::draft_identity(),
        cmd: Some("/usr/bin/true".into()),
        ..Default::default()
    };
    for order in [[0, 1], [1, 0], [0, 2]] {
        let mut nested = p.clone();
        nested.mounts = order.iter().map(|&index| p.mounts[index].clone()).collect();
        let error = crate::config::validate_mount_paths(&nested).unwrap_err();
        assert!(error.to_string().contains("cannot be nested"), "{error}");
        let cfg = Config {
            projects: vec![nested.clone()],
            ..Default::default()
        };
        let error = super::super::build_argv(&cfg, &s, &nested).unwrap_err();
        assert!(error.to_string().contains("cannot be nested"), "{error}");
    }
    // Refused before preparation: nothing was created through the link.
    assert!(!secrets.join("deeper").exists());
    // Sibling managed caches stay allowed.
    p.mounts = vec![cache(&outer), cache(&temp.join("other-cache"))];
    crate::config::validate_mount_paths(&p).unwrap();
    let cfg = Config {
        projects: vec![p.clone()],
        ..Default::default()
    };
    super::super::build_argv(&cfg, &s, &p).unwrap();
}

#[test]
fn restoration_reports_conflicting_files_and_links() {
    let root = std::env::temp_dir().join(format!("slopd-cache-restore-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let target = root.join("target");
    let source = root.join("source");
    let links = [(target.clone(), source)];
    restore_links(&links).unwrap();
    restore_links(&links).unwrap(); // expected dangling link is already restored
    std::fs::remove_file(&target).unwrap();
    std::fs::write(&target, "occupant").unwrap();
    assert!(restore_links(&links).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"occupant");
    std::fs::remove_file(&target).unwrap();
    std::os::unix::fs::symlink(root.join("other"), &target).unwrap();
    assert!(restore_links(&links).is_err());
    std::fs::remove_dir_all(root).unwrap();
}
