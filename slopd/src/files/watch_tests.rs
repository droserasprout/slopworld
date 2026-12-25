use super::*;
use std::fs;

fn set(paths: &[&Path]) -> BTreeSet<String> {
    paths.iter().map(|path| text(path)).collect()
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

/// Kernel events are queued before the changing call returns.
fn drain(watches: &mut FileWatches) -> Report {
    while watches.read().unwrap() {}
    watches.take_report()
}

fn watching(directories: &[&Path], files: &[&Path]) -> FileWatches {
    let mut watches = FileWatches::new().unwrap();
    watches.request(
        directories.iter().map(|path| text(path)).collect(),
        files.iter().map(|path| text(path)).collect(),
    );
    let report = drain(&mut watches);
    let all: Vec<&Path> = directories.iter().chain(files).copied().collect();
    assert_eq!(report.armed, set(&all));
    watches
}

#[test]
fn a_folder_reports_entries_but_not_contents_or_subfolders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("a"), "1").unwrap();
    let mut watches = watching(&[root], &[]);

    fs::write(root.join("a"), "2").unwrap();
    fs::write(root.join("sub/deep"), "1").unwrap();
    assert_eq!(drain(&mut watches), Report::default());

    fs::write(root.join("b"), "1").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[root]));
    fs::rename(root.join("b"), root.join("c")).unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[root]));
    fs::remove_file(root.join("c")).unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[root]));
}

#[test]
fn a_file_reports_rewrites_replacement_and_removal_but_not_its_neighbours() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.md");
    fs::write(&file, "1").unwrap();
    let mut watches = watching(&[], &[&file]);

    fs::write(dir.path().join("other"), "1").unwrap();
    assert_eq!(drain(&mut watches), Report::default());

    fs::write(&file, "2").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&file]));
    fs::rename(dir.path().join("other"), &file).unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&file]));
    fs::write(&file, "3").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&file]));
    fs::remove_file(&file).unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&file]));
}

#[test]
fn a_removed_or_moved_folder_is_lost_with_its_files_until_requested_again() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("sub");
    let file = folder.join("a");
    for moved in [false, true] {
        fs::create_dir(&folder).unwrap();
        fs::write(&file, "1").unwrap();
        let mut watches = watching(&[&folder], &[&file]);
        if moved {
            fs::rename(&folder, dir.path().join("away")).unwrap();
        } else {
            fs::remove_dir_all(&folder).unwrap();
        }
        assert_eq!(drain(&mut watches).lost, set(&[&folder, &file]));

        fs::create_dir(&folder).unwrap();
        watches.request(vec![text(&folder)], vec![text(&file)]);
        assert_eq!(drain(&mut watches).armed, set(&[&folder, &file]));
        fs::write(&file, "1").unwrap();
        assert_eq!(drain(&mut watches).changed, set(&[&folder, &file]));
        fs::remove_dir_all(&folder).unwrap();
    }
}

#[test]
fn a_repeated_request_is_silent_unless_another_folder_took_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("parent");
    let folder = parent.join("sub");
    fs::create_dir_all(&folder).unwrap();
    let mut watches = watching(&[&folder], &[]);
    watches.request(vec![text(&folder)], vec![]);
    assert_eq!(drain(&mut watches), Report::default());

    // Renaming an ancestor sends the watched folder no event.
    fs::rename(&parent, dir.path().join("away")).unwrap();
    fs::create_dir_all(&folder).unwrap();
    assert_eq!(drain(&mut watches), Report::default());
    watches.request(vec![text(&folder)], vec![]);
    assert_eq!(drain(&mut watches).armed, set(&[&folder]));
    fs::write(folder.join("a"), "1").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&folder]));
}

#[test]
fn released_paths_stop_reporting_and_withdraw_what_was_pending() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let mut watches = watching(&[&a, &b], &[]);
    fs::write(a.join("x"), "1").unwrap();
    while watches.read().unwrap() {}
    watches.request(vec![text(&b)], vec![]);
    fs::write(a.join("y"), "1").unwrap();
    assert_eq!(drain(&mut watches), Report::default());
    fs::write(b.join("x"), "1").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&b]));
}

#[test]
fn paths_it_cannot_follow_are_not_armed() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    fs::write(&target, "1").unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let mut watches = FileWatches::new().unwrap();
    watches.request(
        vec![
            text(&dir.path().join("missing")),
            text(&target),
            "relative".into(),
        ],
        vec![text(&link), text(&dir.path().join("missing/file"))],
    );
    assert_eq!(drain(&mut watches), Report::default());
}

#[test]
fn a_file_replaced_by_a_symlink_is_lost_on_the_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    fs::write(&file, "1").unwrap();
    let mut watches = watching(&[], &[&file]);
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", &file).unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&file]));
    watches.request(vec![], vec![text(&file)]);
    assert_eq!(drain(&mut watches).lost, set(&[&file]));
}

#[test]
fn one_folder_under_two_paths_reports_both() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let alias = dir.path().join("alias");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let mut watches = watching(&[&real, &alias], &[]);
    fs::write(real.join("x"), "1").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&real, &alias]));
    watches.request(vec![text(&alias)], vec![]);
    fs::write(real.join("y"), "1").unwrap();
    assert_eq!(drain(&mut watches).changed, set(&[&alias]));
}

#[test]
fn an_overflowed_queue_reports_every_watched_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    let mut watches = watching(&[dir.path()], &[&file]);
    watches.apply(&InotifyEvent {
        wd: watches.folders[&text(dir.path())],
        mask: AddWatchFlags::IN_Q_OVERFLOW,
        cookie: 0,
        name: None,
    });
    assert_eq!(drain(&mut watches).changed, set(&[dir.path(), &file]));
}

/// What `list_dir` shows, minus its ignore classification, which starts Git for every listing.
async fn list(path: &Path) -> std::io::Result<(Vec<String>, Vec<String>)> {
    let mut entries = tokio::fs::read_dir(path).await?;
    let mut listing = crate::files::browse::read_batch(&mut entries, true, true, 500, "").await?;
    listing.dirs.sort();
    listing.files.sort();
    Ok((listing.dirs, listing.files))
}

/// What a client shows of a path: a folder's entries or a file's stamp.
async fn read(path: &Path, folder: bool) -> String {
    if folder {
        match list(path).await {
            Ok((dirs, files)) => format!("{dirs:?} {files:?}"),
            Err(error) => format!("{error}"),
        }
    } else {
        let stat = crate::files::preview::reader_stat(path).await.unwrap();
        format!("{} {}", stat.is_file, stat.stamp)
    }
}

/// A client that reads reported paths, and polls only unwatched ones, must show what one
/// that polls every path shows.
#[tokio::test]
async fn reading_on_reports_matches_polling_through_random_edits() {
    use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};
    const FOLDERS: [&str; 4] = ["a", "a/b", "c", "c/d"];
    const FILES: [&str; 3] = ["x", "y", "z"];
    for seed in 0..20 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let folders: Vec<String> = FOLDERS.iter().map(|f| text(&root.join(f))).collect();
        let files: Vec<String> = folders
            .iter()
            .flat_map(|folder| FILES.map(|file| format!("{folder}/{file}")))
            .collect();
        for folder in &folders {
            fs::create_dir_all(folder).unwrap();
        }
        let mut rng = StdRng::seed_from_u64(seed);
        let mut watches = FileWatches::new().unwrap();
        watches.request(folders.clone(), files.clone());
        let mut notified: HashMap<&String, String> = HashMap::new();
        let mut watched: HashSet<String> = HashSet::new();
        let mut log = Vec::new();
        for step in 0..60 {
            let folder = folders.choose(&mut rng).unwrap();
            let path = Path::new(files.choose(&mut rng).unwrap());
            let other = Path::new(files.choose(&mut rng).unwrap());
            let kind = rng.gen_range(0..10);
            log.push(format!(
                "{kind}: {folder}, {}, {}",
                path.display(),
                other.display()
            ));
            match kind {
                0..=2 => drop(fs::write(path, step.to_string())),
                3 => drop(fs::remove_file(path)),
                4 => drop(fs::rename(path, other)),
                // A link to a watched path would hide from its listing while that is missing, and
                // only the minute read catches that.
                5 => drop(std::os::unix::fs::symlink("/etc/hostname", path)),
                6 => drop(fs::create_dir_all(path)),
                7 => drop(fs::create_dir_all(folder)),
                8 => drop(fs::remove_dir_all(folder)),
                _ => drop(fs::rename(folder, root.join("moved"))),
            }
            // Folders moved with an ancestor, and files that became symlinks, wait for
            // the client to repeat its request.
            if kind == 5 || kind == 9 || rng.gen_bool(0.1) {
                watches.request(folders.clone(), files.clone());
            }
            if kind == 9 {
                drop(fs::remove_dir_all(root.join("moved")));
            }
            let mut report = drain(&mut watches);
            // The kernel reports a removed folder once nothing holds it open, and dropping a
            // listing closes it in the background.
            for _ in 0..12_000 {
                if watches
                    .folders
                    .keys()
                    .all(|folder| Path::new(folder).is_dir())
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                let late = drain(&mut watches);
                report.armed.extend(late.armed);
                report.changed.extend(late.changed);
                report.lost.extend(late.lost);
            }
            watched.extend(report.armed.iter().cloned());
            for path in &report.lost {
                watched.remove(path);
            }
            let paths = folders.iter().map(|path| (path, true));
            for (path, folder) in paths.chain(files.iter().map(|path| (path, false))) {
                let reported = [&report.armed, &report.changed, &report.lost]
                    .iter()
                    .any(|paths| paths.contains(path));
                let polled = read(Path::new(path), folder).await;
                if reported || !watched.contains(path) {
                    notified.insert(path, polled.clone());
                }
                assert_eq!(
                    notified.get(path),
                    Some(&polled),
                    "seed {seed}, step {step}, {path} after {:#?}",
                    log.iter().rev().take(5).collect::<Vec<_>>()
                );
            }
        }
    }
}
