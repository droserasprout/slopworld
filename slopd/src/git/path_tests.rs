use super::*;
use std::os::unix::ffi::OsStringExt;

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        let repo =
            Self(std::env::temp_dir().join(format!("slopd-git-paths-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&repo.0).unwrap();
        repo.git(&["init", "-q"]);
        repo
    }

    fn git(&self, args: &[&str]) {
        let output = crate::test_support::git()
            .arg("--literal-pathspecs")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn commit(&self) {
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", "initial"]);
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[tokio::test]
async fn untracked_directories_are_literal_paths_with_complete_counts() {
    let repo = Repository::new();
    let names = [
        ":draft",
        ":(exclude)notes",
        "[draft]",
        "star*",
        "question?",
        "日本語",
    ];
    for name in names {
        std::fs::create_dir(repo.0.join(name)).unwrap();
        std::fs::write(repo.0.join(name).join("file.txt"), "hello\n").unwrap();
    }
    for counts in [false, true] {
        let answer = status_with_counts(&repo.0, counts).await.unwrap().unwrap();
        assert_eq!(answer.changed, names.len());
        assert!(!answer.truncated);
        assert_eq!(answer.counts_complete, counts);
        for name in names {
            let row = answer
                .changes
                .iter()
                .find(|row| row.path == format!("{name}/file.txt"))
                .unwrap();
            assert_eq!(row.status, "??");
            assert_eq!(row.added, counts.then_some(1));
        }
    }
}

#[tokio::test]
async fn tracked_counts_and_rename_sources_are_literal_paths() {
    let repo = Repository::new();
    std::fs::write(repo.0.join(":old"), "original\n").unwrap();
    repo.commit();
    repo.git(&["mv", ":old", ":(exclude)new"]);
    let renamed = status(&repo.0).await.unwrap().unwrap();
    assert_eq!(renamed.changes.len(), 1);
    assert_eq!(renamed.changes[0].source.as_deref(), Some(":old"));
    assert_eq!(renamed.changes[0].path, ":(exclude)new");
    assert_eq!(renamed.changes[0].added, Some(0));
    assert_eq!(renamed.changes[0].deleted, Some(0));
    assert!(renamed.counts_complete);
    std::fs::write(repo.0.join(":(exclude)new"), "original\nadded\n").unwrap();
    let edited = status(&repo.0).await.unwrap().unwrap();
    assert_eq!(edited.added, 1);
    assert_eq!(edited.deleted, 0);
    assert!(edited.counts_complete);
}

#[tokio::test]
async fn unsupported_filename_does_not_alias_a_valid_replacement_character() {
    let repo = Repository::new();
    let invalid = repo
        .0
        .join(std::ffi::OsString::from_vec(b"file-\xff.txt".to_vec()));
    std::fs::write(&invalid, "invalid\n").unwrap();
    std::fs::write(repo.0.join("file-�.txt"), "valid\n").unwrap();
    for counts in [false, true] {
        let error = status_with_counts(&repo.0, counts).await.err().unwrap();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("not valid UTF-8"));
    }
    std::fs::remove_file(invalid).unwrap();
    let recovered = status(&repo.0).await.unwrap().unwrap();
    assert_eq!(recovered.changes.len(), 1);
    assert_eq!(recovered.changes[0].path, "file-�.txt");
    assert_eq!(recovered.added, 1);
}

#[tokio::test]
async fn unsupported_rename_source_is_rejected() {
    let mut bytes: &[u8] = b"R  valid.txt\0old-\xff.txt\0";
    let error = read_status_rows(&mut bytes).await.err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn repository_root_preserves_carriage_return_and_rejects_invalid_utf8() {
    let repo = Repository::new();
    for name in [
        std::ffi::OsString::from("root\r"),
        std::ffi::OsString::from_vec(b"root-\xff".to_vec()),
    ] {
        let root = repo.0.join(&name);
        std::fs::create_dir(&root).unwrap();
        let output = crate::test_support::git()
            .arg("init")
            .arg("-q")
            .arg(&root)
            .output()
            .unwrap();
        assert!(output.status.success());
        let answer = toplevel(&root).await;
        if name.to_str().is_some() {
            assert_eq!(answer.unwrap(), Some(root));
        } else {
            assert_eq!(answer.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        }
    }
}

#[tokio::test]
async fn browser_patches_keep_staged_and_working_versions_of_a_literal_path() {
    let repo = Repository::new();
    let paths = vec!["[draft]".to_owned()];
    let file = repo.0.join(&paths[0]);
    std::fs::write(&file, "first\n").unwrap();
    repo.git(&["add", "[draft]"]);
    assert!(
        patch::read(&repo.0, "working", &paths, "")
            .await
            .unwrap()
            .contains("+first")
    );
    repo.commit();
    std::fs::write(&file, "staged\n").unwrap();
    repo.git(&["add", "[draft]"]);
    std::fs::write(file, "working\n").unwrap();
    let staged = patch::read(&repo.0, "staged", &paths, "").await.unwrap();
    let unstaged = patch::read(&repo.0, "unstaged", &paths, "").await.unwrap();
    assert!(staged.contains("-first\n+staged"));
    assert!(unstaged.contains("-staged\n+working"));
}

#[tokio::test]
async fn browser_patches_explain_git_failures_and_stay_inside_the_repository() {
    let repo = Repository::new();
    std::fs::write(repo.0.join("tracked"), "one\n").unwrap();
    repo.git(&["add", "tracked"]);
    repo.commit();
    // A merge base Git does not know: the pane shows Git's reason, not only its exit code.
    let missing = "0".repeat(40);
    let error = patch::read(&repo.0, "committed", &[], &missing)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("Git could not read this patch:"), "{error}");
    assert!(
        error.len() > "Git could not read this patch: ".len(),
        "{error}"
    );

    // An untracked path through a symlinked directory would let --no-index read elsewhere.
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "secret\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), repo.0.join("escape")).unwrap();
    let error = patch::read(&repo.0, "untracked", &["escape/secret".to_owned()], "")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("outside the repository"), "{error}");
    // A file inside, and a symlink file itself, still diff.
    std::fs::write(repo.0.join("fresh"), "fresh\n").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), repo.0.join("link")).unwrap();
    let fresh = patch::read(&repo.0, "untracked", &["fresh".to_owned()], "")
        .await
        .unwrap();
    assert!(fresh.contains("+fresh"), "{fresh}");
    let link = patch::read(&repo.0, "untracked", &["link".to_owned()], "")
        .await
        .unwrap();
    assert!(!link.contains("+secret"), "{link}");
}

#[tokio::test]
async fn working_and_unstaged_patches_include_new_files_without_touching_the_index() {
    let repo = Repository::new();
    // Before the first commit, with no index file yet.
    std::fs::write(repo.0.join("first"), "first\n").unwrap();
    let initial = patch::read(&repo.0, "working", &[], "").await.unwrap();
    assert!(initial.contains("+first"), "{initial}");
    repo.commit();

    std::fs::write(repo.0.join("first"), "changed\n").unwrap();
    std::fs::write(repo.0.join("[new]"), "new\n").unwrap();
    std::fs::create_dir(repo.0.join("dir")).unwrap();
    std::fs::write(repo.0.join("dir/a"), "a\n").unwrap();
    std::fs::write(repo.0.join(".gitignore"), "ignored\n").unwrap();
    std::fs::write(repo.0.join("ignored"), "ignored\n").unwrap();
    // A symlinked directory is listed as one file; Git shows its target, not what it holds.
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "secret\n").unwrap();
    std::os::unix::fs::symlink(outside.path(), repo.0.join("escape")).unwrap();
    let index = std::fs::read(repo.0.join(".git/index")).unwrap();

    for mode in ["working", "unstaged"] {
        let all = patch::read(&repo.0, mode, &[], "").await.unwrap();
        for expected in [
            "+changed",
            "b/[new]",
            "+new",
            "b/dir/a",
            "+a",
            "b/.gitignore",
        ] {
            assert!(all.contains(expected), "{mode}: {expected} missing\n{all}");
        }
        assert!(!all.contains("b/ignored"), "{mode}\n{all}");
        assert!(!all.contains("+secret"), "{mode}\n{all}");
        let folder = patch::read(&repo.0, mode, &["dir".to_owned()], "")
            .await
            .unwrap();
        assert!(
            folder.contains("b/dir/a") && !folder.contains("first"),
            "{folder}"
        );
    }
    let staged = patch::read(&repo.0, "staged", &[], "").await.unwrap();
    assert!(staged.is_empty(), "{staged}");
    assert_eq!(std::fs::read(repo.0.join(".git/index")).unwrap(), index);
    let status = crate::test_support::run_git(&repo.0, &["status", "--porcelain"]);
    assert!(status.contains("?? dir/"), "{status}");
}

#[tokio::test]
async fn a_deletion_status_lists_apart_from_its_new_name_has_its_own_count() {
    let repo = Repository::new();
    std::fs::write(repo.0.join("old.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(repo.0.join("before.txt"), "a\nb\n").unwrap();
    repo.commit();
    // Only the new name is staged, so the index and the worktree each change one file.
    std::fs::rename(repo.0.join("old.txt"), repo.0.join("new.txt")).unwrap();
    repo.git(&["add", "new.txt"]);
    // A rename status does pair still counts as one.
    repo.git(&["mv", "before.txt", "after.txt"]);

    let answer = status(&repo.0).await.unwrap().unwrap();
    let mut rows: Vec<_> = answer
        .changes
        .iter()
        .map(|row| (row.path.as_str(), row.added, row.deleted))
        .collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [
            ("after.txt", Some(0), Some(0)),
            ("new.txt", Some(3), Some(0)),
            ("old.txt", Some(0), Some(3)),
        ]
    );
    assert!(answer.counts_complete);
}

#[tokio::test]
async fn a_file_replaced_by_a_directory_does_not_count_the_renames_into_it() {
    let repo = Repository::new();
    std::fs::write(repo.0.join("d"), "one\n").unwrap();
    std::fs::write(repo.0.join("moved.txt"), "a\nb\nc\n").unwrap();
    repo.commit();
    repo.git(&["rm", "-q", "d"]);
    std::fs::create_dir(repo.0.join("d")).unwrap();
    repo.git(&["mv", "moved.txt", "d/file"]);

    let answer = status(&repo.0).await.unwrap().unwrap();
    let mut rows: Vec<_> = answer
        .changes
        .iter()
        .map(|row| (row.path.as_str(), row.added, row.deleted))
        .collect();
    rows.sort_unstable();
    assert_eq!(
        rows,
        [("d", Some(0), Some(1)), ("d/file", Some(0), Some(0))]
    );
}

#[tokio::test]
async fn a_renamed_file_rewritten_afterwards_still_counts_the_lines_of_its_source() {
    let repo = Repository::new();
    std::fs::write(repo.0.join("old.txt"), "one\ntwo\nthree\n").unwrap();
    repo.commit();
    repo.git(&["mv", "old.txt", "new.txt"]);
    std::fs::write(repo.0.join("new.txt"), "other\n").unwrap();

    let answer = status(&repo.0).await.unwrap().unwrap();
    assert_eq!(answer.changes.len(), 1);
    assert_eq!(answer.changes[0].source.as_deref(), Some("old.txt"));
    assert_eq!((answer.added, answer.deleted), (1, 3));
}
