use super::*;

async fn repository() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "slopd-git-untracked-count-{}",
        uuid::Uuid::new_v4()
    ));
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let init = crate::test_support::async_git()
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .await
        .unwrap();
    assert!(init.success());
    dir
}

/// Every inline answer must be the one `git diff --no-index` gives for the same file.
#[tokio::test]
async fn inline_counts_match_git_no_index() {
    let dir = repository().await;
    let mut late_nul = vec![b'a'; BINARY_PROBE];
    late_nul.extend_from_slice(b"\n\0tail\n");
    let mut long = Vec::new();
    for line in 0..20_000 {
        long.extend_from_slice(format!("line {line}\n").as_bytes());
    }
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("empty.txt", Vec::new()),
        ("one.txt", b"one\n".to_vec()),
        ("no-final-newline.txt", b"one\ntwo".to_vec()),
        ("newline-only.txt", b"\n".to_vec()),
        ("crlf.txt", b"one\r\ntwo\r\n".to_vec()),
        ("cr-only.txt", b"one\rtwo\r".to_vec()),
        ("binary.bin", vec![0, 1, 2]),
        ("late-nul.txt", late_nul),
        ("long.txt", long),
        ("tab\tname.txt", b"a\nb\n".to_vec()),
    ];
    for (name, bytes) in &files {
        tokio::fs::write(dir.join(name), bytes).await.unwrap();
    }

    for (name, _) in &files {
        let path = dir.join(name);
        let inline = count_file(&path)
            .unwrap()
            .expect("a small regular file counts inline");
        let git = super::super::no_index_numstat(&dir, name).await.unwrap();
        assert_eq!(inline, git, "{name}");
    }
    let counted = count(
        &dir,
        files.iter().map(|(name, _)| (*name).to_owned()).collect(),
    )
    .await;
    assert!(counted.complete);
    assert_eq!(counted.by_path.len(), files.len());
    drop(tokio::fs::remove_dir_all(&dir).await);
}

/// A `-diff` attribute makes Git call a text file binary; the inline reader must not overrule it.
#[tokio::test]
async fn an_attributed_path_is_counted_by_git() {
    let dir = repository().await;
    tokio::fs::write(dir.join(".gitattributes"), "*.lock -diff\n")
        .await
        .unwrap();
    tokio::fs::write(dir.join("deps.lock"), "one\ntwo\n")
        .await
        .unwrap();
    tokio::fs::write(dir.join("plain.txt"), "one\ntwo\n")
        .await
        .unwrap();

    let counted = count(&dir, vec!["deps.lock".into(), "plain.txt".into()]).await;
    assert!(counted.complete);
    assert_eq!(counted.by_path["deps.lock"], (None, None));
    assert_eq!(counted.by_path["plain.txt"], (Some(2), Some(0)));
    drop(tokio::fs::remove_dir_all(&dir).await);
}

/// Git diffs a symlink's target text, not the file it points to.
#[tokio::test]
async fn a_symlink_is_counted_by_git() {
    let dir = repository().await;
    tokio::fs::write(dir.join("target.txt"), "one\ntwo\nthree\n")
        .await
        .unwrap();
    tokio::fs::symlink("target.txt", dir.join("link"))
        .await
        .unwrap();

    assert_eq!(count_file(&dir.join("link")).unwrap(), None);
    let counted = count(&dir, vec!["link".into()]).await;
    assert!(counted.complete);
    assert_eq!(
        counted.by_path["link"],
        super::super::no_index_numstat(&dir, "link").await.unwrap()
    );
    drop(tokio::fs::remove_dir_all(&dir).await);
}

#[tokio::test]
async fn a_vanished_file_leaves_counts_incomplete() {
    let dir = repository().await;
    tokio::fs::write(dir.join("kept.txt"), "one\n")
        .await
        .unwrap();

    let counted = count(&dir, vec!["kept.txt".into(), "gone.txt".into()]).await;
    assert!(!counted.complete);
    assert_eq!(counted.by_path["kept.txt"], (Some(1), Some(0)));
    assert!(!counted.by_path.contains_key("gone.txt"));
    drop(tokio::fs::remove_dir_all(&dir).await);
}

#[test]
fn check_attr_keeps_only_specified_values() {
    let parsed = parse_check_attr(
        "a.lock\0diff\0unset\0a.lock\0working-tree-encoding\0unspecified\0\
         b.txt\0diff\0unspecified\0b.txt\0working-tree-encoding\0unspecified\0\
         c.txt\0diff\0unspecified\0c.txt\0working-tree-encoding\0UTF-16\0",
    );
    assert_eq!(parsed, HashSet::from(["a.lock".into(), "c.txt".into()]));
}
