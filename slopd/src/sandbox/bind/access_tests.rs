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
    let main = ProjectCfg {
        name: "main".into(),
        dir: t.0.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let other = ProjectCfg {
        name: "other".into(),
        dir: t.0.join("home").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let inside = ProjectCfg {
        name: "inside".into(),
        dir: own.join("nested").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let cfg = Config {
        projects: vec![main, other, inside],
        ..Default::default()
    };
    let mounts = [ResolvedMount {
        host_dir: own.to_string_lossy().into_owned(),
        guest_dir: own.to_string_lossy().into_owned(),
        mode: crate::config::MountMode::Rw,
    }];
    let hidden = other_projects(&cfg, &mounts);
    assert!(hidden.contains(&t.0));
    assert!(hidden.contains(&t.0.join("home")));
    assert!(hidden.contains(&t.0.join(".worktrees")));
    assert!(!hidden.iter().any(|path| path.starts_with(&own)));
}
