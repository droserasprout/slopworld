use super::*;

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn tree() -> Tree {
    let root = std::env::temp_dir().join(format!("slopd-access-{}", uuid::Uuid::new_v4()));
    for dir in [
        "home/.ssh",
        "home/.config/gh",
        "home/dotfiles/ssh",
        "project",
    ] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join("home/.ssh/known_hosts"), "").unwrap();
    std::fs::write(root.join("home/.gitconfig"), "").unwrap();
    Tree(std::fs::canonicalize(&root).unwrap())
}

fn rule(path: &Path, access: Access) -> (PathBuf, Access) {
    (path.to_path_buf(), access)
}

#[test]
fn narrower_rules_come_last_whatever_the_preset_order() {
    let t = tree();
    let config = t.0.join("home/.config");
    let gh = config.join("gh");
    let rules = resolve(vec![rule(&gh, Access::Hide), rule(&config, Access::Ro)]);
    assert_eq!(
        rules
            .iter()
            .map(|r| (&r.path, r.access))
            .collect::<Vec<_>>(),
        [(&config, Access::Ro), (&gh, Access::Hide)]
    );
}

#[test]
fn a_rule_inside_a_directory_with_the_same_access_is_dropped() {
    let t = tree();
    let ssh = t.0.join("home/.ssh");
    let known = ssh.join("known_hosts");
    // A socket inside a mounted directory stays reachable through the directory, so the
    // daemon never pins the inode of one its service replaces.
    let rules = resolve(vec![
        rule(&ssh, Access::Hide),
        rule(&ssh, Access::Rw),
        rule(&known, Access::Rw),
    ]);
    assert_eq!(
        rules
            .iter()
            .map(|r| (&r.path, r.access))
            .collect::<Vec<_>>(),
        [(&ssh, Access::Rw)]
    );
    let rules = resolve(vec![rule(&ssh, Access::Ro), rule(&known, Access::Rw)]);
    assert_eq!(rules.len(), 2);
}

#[test]
fn a_later_rule_for_the_same_path_wins() {
    let t = tree();
    let ssh = t.0.join("home/.ssh");
    let rules = resolve(vec![rule(&ssh, Access::Hide), rule(&ssh, Access::Ro)]);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].access, Access::Ro);
}

#[test]
fn a_hidden_directory_can_expose_one_file_again() {
    let t = tree();
    let ssh = t.0.join("home/.ssh");
    let known = ssh.join("known_hosts");
    let rules = resolve(vec![rule(&known, Access::Ro), rule(&ssh, Access::Hide)]);
    let mut args = Vec::new();
    for rule in &rules {
        push(&mut args, rule, "/empty");
    }
    let ssh = ssh.to_string_lossy().into_owned();
    let known = known.to_string_lossy().into_owned();
    assert_eq!(
        args,
        [
            "--perms",
            "0700",
            "--tmpfs",
            &ssh,
            "--ro-bind",
            &known,
            &known
        ]
    );
}

#[test]
fn hidden_files_get_the_empty_file_and_links_hide_their_target() {
    let t = tree();
    let link = t.0.join("home/.ssh-link");
    std::os::unix::fs::symlink(t.0.join("home/dotfiles/ssh"), &link).unwrap();
    let gitconfig = t.0.join("home/.gitconfig");
    let rules = resolve(vec![
        rule(&link, Access::Hide),
        rule(&gitconfig, Access::Hide),
    ]);
    let mut args = Vec::new();
    for rule in &rules {
        push(&mut args, rule, "/empty");
    }
    let target = t.0.join("home/dotfiles/ssh").to_string_lossy().into_owned();
    let gitconfig = gitconfig.to_string_lossy().into_owned();
    assert!(args.windows(2).any(|w| w[0] == "--tmpfs" && w[1] == target));
    assert!(
        args.windows(3)
            .any(|w| w[0] == "--ro-bind" && w[1] == "/empty" && w[2] == gitconfig)
    );
}

#[test]
fn missing_paths_are_dropped() {
    let t = tree();
    let rules = resolve(vec![
        rule(&t.0.join("home/.aws"), Access::Hide),
        rule(&t.0.join("home/.cache/tool"), Access::Rw),
    ]);
    assert!(rules.is_empty());
}

#[test]
fn other_projects_are_hidden_but_not_the_agents_own_directory() {
    let t = tree();
    let own = t.0.join("project");
    let main = ProjectCfg::at("main", t.0.to_string_lossy().into_owned());
    let other = ProjectCfg::at("other", t.0.join("home").to_string_lossy().into_owned());
    let inside = ProjectCfg::at("inside", own.join("nested").to_string_lossy().into_owned());
    let cfg = Config {
        projects: vec![main, other, inside],
        ..Default::default()
    };
    let mounts = [ResolvedMount {
        host_dir: own.to_string_lossy().into_owned(),
        guest_dir: own.to_string_lossy().into_owned(),
        mode: crate::config::MountMode::Rw,
    }];
    let hidden = other_projects(&cfg, &Default::default(), "", None, &mounts);
    assert!(hidden.contains(&t.0));
    assert!(hidden.contains(&t.0.join("home")));
    assert!(hidden.contains(&t.0.join(".worktrees")));
    assert!(!hidden.iter().any(|path| path.starts_with(&own)));
}

#[test]
fn the_daemon_data_root_is_hidden_as_a_whole() {
    let Some(_) = crate::test_support::isolated() else {
        return;
    };
    // Files slopd keeps beside the named records (the board database, stores) are not
    // listed one by one: a whole-directory hide also survives a file renamed over.
    let data = crate::paths::data_root();
    std::fs::create_dir_all(data.join("agents")).unwrap();
    std::fs::create_dir_all(data.join("sessions")).unwrap();
    std::fs::write(data.join("boards.sqlite3"), "").unwrap();
    let data = std::fs::canonicalize(&data).unwrap();
    let rules = protected();
    assert!(
        rules
            .iter()
            .any(|rule| rule.path == data && rule.access == Access::Hide && rule.dir),
        "{rules:?}"
    );
    assert!(
        !rules
            .iter()
            .any(|rule| rule.path != data && rule.path.starts_with(&data)),
        "entries inside the hidden root need no placeholder: {rules:?}"
    );
    let boards = data.join("boards.sqlite3");
    assert_eq!(
        crate::sandbox::paths::refused(&boards.to_string_lossy()).as_deref(),
        Some("daemon data")
    );
}

#[test]
fn other_projects_registered_external_worktrees_are_hidden() {
    use crate::worktrees::{Store, Worktree};
    let t = tree();
    // Checkouts added with "Add existing checkout" live outside every project root.
    let foreign = t.0.join("home/src/a-feature");
    let foreign_git = t.0.join("home/repos/a.git");
    let sibling = t.0.join("home/src/b-other");
    let own = t.0.join("home/src/b-feature");
    let mut a = ProjectCfg::at("a", t.0.join("home/a").to_string_lossy().into_owned());
    a.id = "a".into();
    let cfg = Config {
        projects: vec![a],
        ..Default::default()
    };
    let external = |project: &str, path: &Path, repository: &Path| Worktree {
        project_id: project.into(),
        path: path.to_string_lossy().into_owned(),
        repository: repository.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let worktrees = Store {
        worktrees: vec![
            external("a", &foreign, &foreign_git),
            external("b", &sibling, &own.join(".git")),
            external("b", &own, &own.join(".git")),
        ],
    };
    let mounts = [ResolvedMount {
        host_dir: own.to_string_lossy().into_owned(),
        guest_dir: own.to_string_lossy().into_owned(),
        mode: crate::config::MountMode::Rw,
    }];
    let hidden = other_projects(&cfg, &worktrees, "b", None, &mounts);
    assert!(hidden.contains(&foreign), "{hidden:?}");
    assert!(hidden.contains(&foreign_git), "{hidden:?}");
    // The agent's own project keeps its checkouts, wherever they live.
    assert!(!hidden.contains(&sibling), "{hidden:?}");
    assert!(
        !hidden.iter().any(|path| path.starts_with(&own)),
        "{hidden:?}"
    );
}

#[test]
fn another_projects_worktree_never_hides_the_shared_repository() {
    use crate::worktrees::{Store, Worktree};
    let t = tree();
    // Two projects are sibling directories of one repository.
    let mono = t.0.join("home/mono");
    let git = mono.join(".git");
    let own = mono.join("svc-b");
    let a_feature = t.0.join("home/src/svc-a-feature");
    let linked_git = t.0.join("home/repos/b.git");
    for dir in [&git, &own.join("src"), &a_feature, &linked_git] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut a = ProjectCfg::at("a", mono.join("svc-a").to_string_lossy().into_owned());
    a.id = "a".into();
    let mut scratch = ProjectCfg::at("scratch", "/tmp/scratch".to_owned());
    scratch.id = "scratch".into();
    scratch.temp = true;
    let cfg = Config {
        projects: vec![a, scratch],
        ..Default::default()
    };
    let record = |project: &str, path: &Path, repository: &Path| Worktree {
        project_id: project.into(),
        path: path.to_string_lossy().into_owned(),
        repository: repository.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let worktrees = Store {
        worktrees: vec![
            record("a", &a_feature, &git),
            // A foreign record inside the agent's own directory stays visible.
            record("a", &own.join("src"), &git),
            record("scratch", &t.0.join("home/scratch-wt"), &linked_git),
        ],
    };
    let mounts = [ResolvedMount {
        host_dir: own.to_string_lossy().into_owned(),
        guest_dir: own.to_string_lossy().into_owned(),
        mode: crate::config::MountMode::Rw,
    }];

    // A primary checkout finds its repository at the nearest .git above it.
    let hidden = other_projects(&cfg, &worktrees, "b", None, &mounts);
    assert!(hidden.contains(&a_feature), "{hidden:?}");
    assert!(!hidden.contains(&git), "{hidden:?}");
    assert!(
        !hidden.iter().any(|path| path.starts_with(&own)),
        "{hidden:?}"
    );
    // Temporary projects' records are skipped like their checkouts.
    assert!(!hidden.contains(&linked_git), "{hidden:?}");
    assert!(!hidden.contains(&t.0.join("home/scratch-wt")), "{hidden:?}");

    // A linked worktree names its repository; the enclosing .git no longer counts.
    let hidden = other_projects(&cfg, &worktrees, "b", Some(&linked_git), &mounts);
    assert!(hidden.contains(&git), "{hidden:?}");
}

#[test]
fn a_git_link_does_not_spare_another_projects_repository() {
    use crate::worktrees::{Store, Worktree};
    let t = tree();
    let foreign_git = t.0.join("home/repos/a.git");
    let own = t.0.join("project");
    std::fs::create_dir_all(&foreign_git).unwrap();
    std::os::unix::fs::symlink(&foreign_git, own.join(".git")).unwrap();
    let mut a = ProjectCfg::at("a", t.0.join("home/a").to_string_lossy().into_owned());
    a.id = "a".into();
    let cfg = Config {
        projects: vec![a],
        ..Default::default()
    };
    let worktrees = Store {
        worktrees: vec![Worktree {
            project_id: "a".into(),
            path: t
                .0
                .join("home/src/a-feature")
                .to_string_lossy()
                .into_owned(),
            repository: foreign_git.to_string_lossy().into_owned(),
            ..Default::default()
        }],
    };
    let mounts = [ResolvedMount {
        host_dir: own.to_string_lossy().into_owned(),
        guest_dir: own.to_string_lossy().into_owned(),
        mode: crate::config::MountMode::Rw,
    }];
    let hidden = other_projects(&cfg, &worktrees, "b", None, &mounts);
    assert!(hidden.contains(&foreign_git), "{hidden:?}");
}
