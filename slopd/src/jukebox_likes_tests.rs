use super::*;

fn like(title: &str) -> Like {
    Like {
        at: "2026-12-04T10:00:00Z".into(),
        source: "Radio \"X\"".into(),
        artist: "Artist".into(),
        title: title.into(),
        original_artist: String::new(),
        original_title: format!("Artist - {title}"),
    }
}

#[test]
fn appended_likes_read_back_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/jukebox.toml");
    append_in(&path, &like("One")).unwrap();
    append_in(&path, &like("Two")).unwrap();
    let likes = parse(&read_in(&path).unwrap());
    assert_eq!(likes, vec![like("Two"), like("One")]);
}

#[test]
fn append_after_a_document_without_a_final_newline_starts_a_new_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jukebox.toml");
    let edited = format(&like("One"));
    std::fs::write(&path, edited.trim_end()).unwrap();
    append_in(&path, &like("Two")).unwrap();
    assert_eq!(
        parse(&read_in(&path).unwrap()),
        vec![like("Two"), like("One")]
    );
}

#[test]
fn a_malformed_table_is_skipped_and_the_rest_still_reads() {
    let text = format!(
        "# liked songs\n{}[[like]]\ntitle = \"unterminated\n\n{}",
        format(&like("One")),
        format(&like("Three"))
    );
    let titles: Vec<_> = parse(&text).into_iter().map(|like| like.title).collect();
    assert_eq!(titles, ["Three", "One"]);
}

#[test]
fn headers_accept_trailing_comments_only() {
    assert!(is_header("  [[like]] # kept"));
    assert!(!is_header("[[likes]]"));
    assert!(!is_header("[like]"));
}

#[test]
fn replace_refuses_a_document_that_changed_since_it_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jukebox.toml");
    replace_in(&path, "first\n", "").unwrap();
    append_in(&path, &like("Late")).unwrap();
    assert!(matches!(
        replace_in(&path, "edited\n", "first\n"),
        Err(LikesError::Conflict)
    ));
    let current = read_in(&path).unwrap();
    replace_in(&path, "edited\n", &current).unwrap();
    assert_eq!(read_in(&path).unwrap(), "edited\n");
}

#[cfg(unix)]
#[test]
fn likes_and_their_new_directory_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data/jukebox.toml");
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    append_in(&path, &like("One")).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&dir.path().join("data")), 0o700);
    let text = read_in(&path).unwrap();
    replace_in(&path, &text, &text).unwrap();
    assert_eq!(mode(&path), 0o600);
}
