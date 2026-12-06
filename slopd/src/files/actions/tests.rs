use super::*;

#[test]
fn file_action_paths_are_normalized_before_checking_project_containment() {
    let project = ProjectCfg {
        name: "repo".into(),
        dir: "/tmp/work/../repo".into(),
        ..Default::default()
    };
    assert_eq!(
        project_action_path(&project, "/tmp/repo/src/../file.rs").unwrap(),
        PathBuf::from("/tmp/repo/file.rs")
    );
    assert_eq!(
        project_action_path(&project, "/tmp/repo/../outside/file.rs")
            .unwrap_err()
            .to_string(),
        "File action path must be inside project \"repo\"."
    );
    assert_eq!(
        project_action_path(&project, " \t")
            .unwrap_err()
            .to_string(),
        "Enter a path for the file action."
    );
}

#[test]
fn holding_file_actions_preserves_the_prepared_command() {
    let path = normalize_path(Path::new("/tmp/slop/../repo/file name"));
    assert_eq!(path, PathBuf::from("/tmp/repo/file name"));
    assert_eq!(
        crate::sandbox::shell_split(&hold_action_command("du -sh '/tmp/repo/file name'")).unwrap(),
        vec![
            "bash",
            "-lc",
            "du -sh '/tmp/repo/file name'; exec \"${SHELL:-bash}\""
        ]
    );
}

#[test]
fn file_actions_stay_inside_the_project_root() {
    let project = ProjectCfg {
        name: "repo".into(),
        dir: "/tmp/slopworld-project".into(),
        ..Default::default()
    };
    assert_eq!(
        project_action_path(&project, "/tmp/slopworld-project/src/main.rs").unwrap(),
        PathBuf::from("/tmp/slopworld-project/src/main.rs")
    );
    let error = project_action_path(&project, "/tmp/slopworld-project-other/file")
        .unwrap_err()
        .to_string();
    assert!(error.contains("inside project"), "{error}");
}

#[test]
fn file_action_paths_keep_dollar_and_tilde_filenames_literal() {
    let fixture = crate::test_support::fixture("action-literal");
    let project = ProjectCfg {
        name: "repo".into(),
        dir: fixture.to_string_lossy().into_owned(),
        ..Default::default()
    };
    for name in [
        "price$1.txt",
        "a$SLOPD_UNSET_FILE_ACTION_VAR",
        "x$HOME",
        "~",
        "~notes",
    ] {
        let file = fixture.join(name);
        std::fs::write(&file, "").unwrap();
        let raw = file.to_string_lossy().into_owned();
        assert_eq!(absolute_path(&raw).unwrap(), file, "{name}");
        assert_eq!(project_action_path(&project, &raw).unwrap(), file, "{name}");
    }
}

#[test]
fn file_action_paths_expand_a_leading_tilde_like_other_root_file_routes() {
    let home = dirs::home_dir().expect("tests need a home directory");
    assert_eq!(absolute_path("~").unwrap(), normalize_path(&home));
    assert_eq!(
        absolute_path("~/src/main.rs").unwrap(),
        normalize_path(&home.join("src/main.rs"))
    );
    let project = ProjectCfg {
        name: "home".into(),
        dir: "~".into(),
        ..Default::default()
    };
    let inside = project_action_path(&project, "~/slopd-action-tilde-missing").unwrap();
    assert!(inside.ends_with("slopd-action-tilde-missing"));
}
