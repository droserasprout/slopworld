use super::*;
use crate::config::LibraryItemKind;

fn item(name: &str) -> LibraryItemCfg {
    LibraryItemCfg {
        name: name.into(),
        kind: LibraryItemKind::Prompt,
        text: "Review the change".into(),
        ..Default::default()
    }
}

#[test]
fn renames_follow_timer_prompt_and_shell_references() {
    let mut cfg = Config::default();
    LibraryMutation::Add(item("Triage"))
        .apply(&mut cfg)
        .unwrap();
    let mut shell = item("Build");
    shell.kind = LibraryItemKind::Shell;
    shell.host = true;
    shell.link = crate::config::LibraryItemLink::Temp;
    cfg.library.push(shell.clone());
    for (name, action) in [("Nightly", "prompt"), ("Spawn", "worker"), ("Run", "shell")] {
        cfg.library.push(LibraryItemCfg {
            name: name.into(),
            kind: LibraryItemKind::Timer,
            timer: Some(crate::config::TimerCfg {
                action: action.into(),
                prompt: "Triage".into(),
                shell: "Build".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    LibraryMutation::Replace {
        name: "Triage".into(),
        item: item("Bug triage"),
    }
    .apply(&mut cfg)
    .unwrap();
    shell.name = "Compile".into();
    LibraryMutation::Replace {
        name: "Build".into(),
        item: shell,
    }
    .apply(&mut cfg)
    .unwrap();
    for timer in cfg.library.iter().filter_map(|item| item.timer.as_ref()) {
        assert_eq!(
            (timer.prompt.as_str(), timer.shell.as_str()),
            ("Bug triage", "Compile")
        );
    }
}

#[test]
fn duplicate_and_conflicting_renames_leave_catalog_unchanged() {
    let mut cfg = Config::default();
    LibraryMutation::Add(item("first")).apply(&mut cfg).unwrap();
    LibraryMutation::Add(item("second"))
        .apply(&mut cfg)
        .unwrap();
    assert!(LibraryMutation::Add(item("first")).apply(&mut cfg).is_err());
    assert!(
        LibraryMutation::Replace {
            name: "first".into(),
            item: item("second")
        }
        .apply(&mut cfg)
        .is_err()
    );
    assert_eq!(
        cfg.library
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    LibraryMutation::Replace {
        name: "first".into(),
        item: item("renamed"),
    }
    .apply(&mut cfg)
    .unwrap();
    LibraryMutation::Remove("renamed".into())
        .apply(&mut cfg)
        .unwrap();
    assert!(
        LibraryMutation::Remove("renamed".into())
            .apply(&mut cfg)
            .is_err()
    );
    assert_eq!(cfg.library[0].name, "second");
}

#[test]
fn prompt_preparation_uses_resolved_context_and_preserves_literal_replacements() {
    let cfg = Config {
        library: vec![LibraryItemCfg {
            name: "context".into(),
            kind: LibraryItemKind::Prompt,
            text: "{{ agent }}|{{ project }}|{{ directory }}|{{ command }}".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let session = crate::config::SessionCfg {
        name: "agent".into(),
        cmd: Some("codex --yolo".into()),
        ..Default::default()
    };
    let project = crate::config::ProjectCfg {
        name: "{{ agent }}".into(),
        dir: "/resolved/worktree".into(),
        ..Default::default()
    };
    assert_eq!(
        prepare_prompt(&cfg, &session, &project, "context").unwrap(),
        "agent|{{ agent }}|/resolved/worktree|codex --yolo"
    );
    prepare_prompt(&cfg, &session, &project, "missing").unwrap_err();
    let mut wrong_kind = cfg;
    wrong_kind.library[0].kind = LibraryItemKind::Shell;
    prepare_prompt(&wrong_kind, &session, &project, "context").unwrap_err();
}
