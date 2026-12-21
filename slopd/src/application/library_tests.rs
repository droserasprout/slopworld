use super::*;
use crate::config::LibraryItemKind;

fn item(name: &str) -> LibraryItemCfg {
    LibraryItemCfg::named(name)
        .with_kind(LibraryItemKind::Prompt)
        .with_text("Review the change")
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
        library: vec![
            LibraryItemCfg::named("context")
                .with_kind(LibraryItemKind::Prompt)
                .with_text("{{ agent }}|{{ project }}|{{ directory }}|{{ command }}"),
        ],
        ..Default::default()
    };
    let session = crate::config::SessionCfg {
        name: "agent".into(),
        cmd: Some("codex --yolo".into()),
        ..Default::default()
    };
    let project = crate::config::ProjectCfg::at("{{ agent }}", "/resolved/worktree");
    assert_eq!(
        prepare_prompt(&cfg, &session, &project, "context").unwrap(),
        "agent|{{ agent }}|/resolved/worktree|codex --yolo"
    );
    prepare_prompt(&cfg, &session, &project, "missing").unwrap_err();
    let mut wrong_kind = cfg;
    wrong_kind.library[0].kind = LibraryItemKind::Shell;
    prepare_prompt(&wrong_kind, &session, &project, "context").unwrap_err();
}
