use super::*;

const PROJECT: &str = "0123456789abcdef";

fn store(root: &Path) -> FlowFiles {
    FlowFiles::new(
        root.to_owned(),
        root.join("data").join(super::super::store::FILE_NAME),
        SharedDb::default(),
    )
}

fn write(root: &Path, file: &str, text: &str) {
    let dir = root.join(DIRECTORY).join(PROJECT);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), text).unwrap();
}

#[test]
fn file_names_are_flows_or_their_tests() {
    assert_eq!(
        kind_of("deliver.star"),
        Some(FileKind::Flow("deliver".into()))
    );
    assert_eq!(
        kind_of("deliver_test.star"),
        Some(FileKind::Test("deliver".into()))
    );
    assert_eq!(kind_of("test.star"), Some(FileKind::Flow("test".into())));
    for refused in [
        "Deliver.star",
        "../x.star",
        "x.toml",
        ".star",
        "_x.star",
        "a b.star",
        "x_test_test.star",
        "sub/x.star",
    ] {
        assert_eq!(kind_of(refused), None, "{refused}");
    }
}

#[tokio::test]
async fn a_project_reads_its_plain_flow_files_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files = store(root);
    assert_eq!(files.read(PROJECT).await.unwrap(), ProjectFiles::default());

    write(root, "deliver.star", "x = 1\n");
    write(root, "deliver_test.star", "def test_x():\n    pass\n");
    write(root, "lib.star", "y = 2\n");
    write(root, "notes.md", "not a flow");
    write(root, "Bad.star", "z = 3\n");
    // A link is not a flow file, wherever it points.
    std::fs::write(root.join("secret.star"), "secret = 1\n").unwrap();
    std::os::unix::fs::symlink(
        root.join("secret.star"),
        root.join(DIRECTORY).join(PROJECT).join("linked.star"),
    )
    .unwrap();
    write(root, "huge.star", &"#".repeat(MAX_FILE_BYTES + 1));

    let read = files.read(PROJECT).await.unwrap();
    assert_eq!(read.names(), vec!["deliver".to_owned(), "lib".to_owned()]);
    assert_eq!(read.text("deliver"), Some("x = 1\n"));
    assert!(read.test_text("deliver").is_some());
    assert_eq!(read.test_text("lib"), None);
    assert_eq!(
        read.others("deliver").keys().collect::<Vec<_>>(),
        vec!["lib.star"]
    );
}

#[test]
fn loaders_are_found_through_other_files() {
    let files = ProjectFiles::with(
        &[
            ("lib", "def f():\n    pass\n"),
            ("mid", "load(\"lib.star\", \"f\")\n"),
            ("top", "load(\"mid.star\", \"f\")\n"),
            ("other", "x = 1\n"),
            ("broken", "def (:\n"),
            ("self", "load(\"self.star\", \"x\")\n"),
        ],
        &[],
    );
    // `broken` does not parse: it counts as loading every other file.
    assert_eq!(
        files.loaders_of("lib"),
        vec!["broken".to_owned(), "mid".to_owned(), "top".to_owned()]
    );
    assert_eq!(files.loaders_of("top"), vec!["broken".to_owned()]);
    assert_eq!(files.loaders_of("self"), vec!["broken".to_owned()]);
    assert_eq!(files.loaders_of("broken"), Vec::<String>::new());
}

#[tokio::test]
async fn the_revision_moves_with_edits_additions_and_removals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let files = store(root);
    assert!(files.revision().await.unwrap().is_empty());
    write(root, "a.star", "a = 1\n");
    let first = files.revision().await.unwrap();
    assert_eq!(first[PROJECT].len(), 1);
    write(root, "a.star", "a = 22\n");
    let edited = files.revision().await.unwrap();
    assert_ne!(first, edited);
    write(root, "b.star", "b = 1\n");
    let added = files.revision().await.unwrap();
    assert_eq!(added[PROJECT].len(), 2);
    std::fs::remove_file(root.join(DIRECTORY).join(PROJECT).join("b.star")).unwrap();
    assert_eq!(files.revision().await.unwrap(), edited);
    // Other entries are not flows.
    std::fs::create_dir_all(root.join(DIRECTORY).join("not-a-project")).unwrap();
    write(root, "readme.txt", "x");
    assert_eq!(files.revision().await.unwrap(), edited);
}

#[tokio::test]
async fn sources_are_kept_by_hash_for_their_file_only() {
    let dir = tempfile::tempdir().unwrap();
    let files = store(dir.path());
    let hash = files
        .keep_source(PROJECT, "deliver.star", "x = 1\n")
        .await
        .unwrap();
    assert_eq!(hash, sha256_hex("x = 1\n"));
    assert_eq!(
        files
            .kept_source(PROJECT, "deliver.star", &hash)
            .await
            .unwrap(),
        Some("x = 1\n".to_owned())
    );
    assert_eq!(
        files.kept_source(PROJECT, "lib.star", &hash).await.unwrap(),
        None
    );
    assert_eq!(
        files
            .kept_source("fedcba9876543210", "deliver.star", &hash)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        files
            .kept_source(PROJECT, "deliver.star", "nope")
            .await
            .unwrap(),
        None
    );
    // Idempotent.
    assert_eq!(
        files
            .keep_source(PROJECT, "deliver.star", "x = 1\n")
            .await
            .unwrap(),
        hash
    );
}

#[test]
fn changes_target_the_project_flow_directory_only() {
    let binding = crate::storage::target::StorageBinding::new(
        Path::new("/cfg"),
        Path::new("/data"),
        Path::new("/cfg/config.toml"),
    )
    .unwrap();
    let path = FlowFiles::write(PROJECT, "deliver.star", "x")
        .target
        .resolve(&binding)
        .unwrap();
    assert_eq!(path, Path::new("/cfg/flows/0123456789abcdef/deliver.star"));
    FlowFiles::retire(PROJECT, "deliver_test.star")
        .target
        .resolve(&binding)
        .unwrap();
    for (project, file) in [
        (PROJECT, "../deliver.star"),
        (PROJECT, "x.toml"),
        (PROJECT, "Deliver.star"),
        ("..", "deliver.star"),
        ("not-an-id", "deliver.star"),
    ] {
        assert!(
            FlowFiles::create(project, file, "x")
                .target
                .resolve(&binding)
                .is_err(),
            "{project}/{file}"
        );
    }
}

use crate::flows::engine::evaluate::sha256_hex;

#[test]
fn the_review_hash_covers_the_flow_and_what_it_loads() {
    let flow = "load(\"mid.star\", \"f\")\n";
    let files = |lib: &str, other: &str| {
        ProjectFiles::with(
            &[
                ("top", flow),
                ("mid", "load(\"lib.star\", \"f\")\n"),
                ("lib", lib),
                ("other", other),
            ],
            &[],
        )
    };
    let base = files("def f():\n    pass\n", "x = 1\n").review_hash("top", flow);
    let pinned = "load(\"mid.star\", \"f\")\nx = 1\n";
    let files = |lib: &str, other: &str| files(lib, other).knowing(&[pinned]);
    assert_eq!(base.len(), 64);
    assert_ne!(base, sha256_hex(flow), "not the entry's hash alone");
    // A file loaded through another changes it; one it does not load does not.
    assert_ne!(
        files("def f():\n    return 2\n", "x = 1\n").review_hash("top", flow),
        base
    );
    assert_eq!(
        files("def f():\n    pass\n", "x = 2\n").review_hash("top", flow),
        base
    );
    // So does another entry text (a pinned version).
    assert_ne!(
        files("def f():\n    pass\n", "x = 1\n").review_hash("top", pinned),
        base
    );
    // An entry that does not parse covers every file; a missing load counts as missing.
    let broken = files("def f():\n    pass\n", "x = 1\n").review_hash("top", "def (:\n");
    assert_ne!(
        files("def f():\n    pass\n", "x = 2\n").review_hash("top", "def (:\n"),
        broken
    );
    let missing = "load(\"gone.star\", \"f\")\n";
    let without = ProjectFiles::with(&[("m", missing)], &[]).review_hash("m", missing);
    let with = ProjectFiles::with(&[("m", missing), ("gone", "def f():\n    pass\n")], &[])
        .review_hash("m", missing);
    assert_ne!(without, with, "creating a loaded file changes it");
}

#[tokio::test]
async fn runs_parked_on_you_are_counted_whichever_way_they_wait() {
    let dir = tempfile::tempdir().unwrap();
    let files = store(dir.path());
    files
        .with_db(|db| {
            db.execute(
                "INSERT INTO sources VALUES ('h', ?1, 'deliver.star', '', 0)",
                [PROJECT],
            )?;
            for (id, flow, status) in [
                ("r1", "deliver", "running"),
                ("r2", "deliver", "needs_you"),
                // An interrupted call waits for retry or skip.
                ("r3", "deliver", "uncertain"),
                ("r4", "deliver", "done"),
                ("r5", "tidy", "waiting"),
            ] {
                db.execute(
                    "INSERT INTO runs (id, project, flow, entry, inputs, trigger, owner, mode, status,
                         started_ms, updated_ms)
                     VALUES (?1, ?2, ?3, 'h', '{}', '{}', '{}', 'on', ?4, 0, 0)",
                    [id, PROJECT, flow, status],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let counts = files.live_counts(PROJECT).await.unwrap();
    assert_eq!(
        counts["deliver"],
        LiveCount {
            live: 3,
            needs_you: 2
        }
    );
    assert_eq!(
        counts["tidy"],
        LiveCount {
            live: 1,
            needs_you: 0
        }
    );
}
