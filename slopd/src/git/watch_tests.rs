use super::*;
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};
use std::fmt::Write as _;
use std::fs;
use tokio::sync::mpsc;

/// Only a bound for a watch that never falls idle: `settle` waits for the watch's answer.
const IDLE_BOUND: Duration = Duration::from_secs(60);

fn git(dir: &Path, args: &[&str]) -> bool {
    crate::test_support::git()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
        .status
        .success()
}

/// A canonical checkout with one commit; temporary folders can sit behind symlinks.
fn repository() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(git(&root, &["init", "-q", "-b", "main"]));
    for (path, text) in [
        (".gitignore", "build/\n*.log\n"),
        ("f1", "one\n"),
        ("a/f1", "one\ntwo\n"),
        ("a/b/f2", "three\n"),
        ("kept/build/f1", "tracked below an ignored folder\n"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    assert!(git(&root, &["add", "-A"]));
    assert!(git(&root, &["add", "-f", "kept/build/f1"]));
    assert!(git(&root, &["commit", "-qm", "first"]));
    (dir, root)
}

struct Follower {
    task: tokio::task::JoinHandle<()>,
    changes: mpsc::UnboundedReceiver<CheckoutChange>,
    retry: Arc<Notify>,
    probe: Arc<idle::Probe>,
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Follower {
    fn new(root: &Path) -> Self {
        let (sender, changes) = mpsc::unbounded_channel();
        let retry = Arc::new(Notify::new());
        let probe = Arc::new(idle::Probe::default());
        let task = tokio::spawn(idle::PROBE.scope(
            Arc::clone(&probe),
            watch(
                root.to_owned(),
                Arc::clone(&retry),
                Backoffs::default(),
                move |change| {
                    sender.send(change).unwrap();
                },
            ),
        ));
        Self {
            task,
            changes,
            retry,
            probe,
        }
    }

    async fn armed(root: &Path) -> Self {
        let mut follower = Self::new(root);
        assert_eq!(follower.next().await, Some(CheckoutChange::Armed));
        follower
    }

    async fn next(&mut self) -> Option<CheckoutChange> {
        tokio::time::timeout(Duration::from_secs(20), self.changes.recv())
            .await
            .ok()
            .flatten()
    }

    /// Everything reported until the watch has handled all that happened before this call.
    /// The watch reports before it answers, so nothing it owes is still on its way.
    async fn settle(&mut self) -> Vec<CheckoutChange> {
        tokio::time::timeout(IDLE_BOUND, self.probe.ask())
            .await
            .expect("the watch never fell idle")
            .expect("the watch stopped");
        let mut seen = Vec::new();
        while let Ok(change) = self.changes.try_recv() {
            seen.push(change);
        }
        seen
    }
}

/// What the Git tab would draw.
async fn status(root: &Path) -> String {
    let status = match super::super::status_with_counts(root, true).await {
        Ok(Some(status)) => status,
        Ok(None) => return "not a repository".into(),
        Err(error) => return format!("error: {error}"),
    };
    let mut out = format!("{}\n", status.branch);
    let rows = |out: &mut String, changes: &[super::super::Change]| {
        for c in changes {
            let source = c.source.as_deref().unwrap_or_default();
            writeln!(
                out,
                "{} {source}>{} {:?} {:?}",
                c.status, c.path, c.added, c.deleted
            )
            .unwrap();
        }
    };
    rows(&mut out, &status.changes);
    if let Some(parent) = status.parent {
        let super::super::Parent {
            name,
            merge_base,
            ahead,
            behind,
            changes,
            ..
        } = parent;
        writeln!(out, "parent {name} {merge_base} +{ahead} -{behind}").unwrap();
        rows(&mut out, &changes);
    }
    out
}

/// One random edit of the kind people, agents and Git make. Returns what it did.
#[expect(clippy::too_many_lines, reason = "one arm per kind of edit")]
fn mutate(rng: &mut StdRng, root: &Path, main: &Path) -> String {
    const FOLDERS: [&str; 9] = [
        "",
        "a",
        "a/b",
        "c",
        "c/d/e",
        "build",
        "a/build",
        "kept/build",
        "x y",
    ];
    const FILES: [&str; 5] = ["f1", "f2", "g.log", "ü n", ".hidden"];
    let folder = *FOLDERS.choose(rng).unwrap();
    let other = *FOLDERS.choose(rng).unwrap();
    let file = *FILES.choose(rng).unwrap();
    let dir = root.join(folder);
    let path = dir.join(file);
    let target = root.join(other).join(FILES.choose(rng).unwrap());
    let text = "line\n".repeat(rng.gen_range(0..4)) + &rng.gen_range(0..1000).to_string();
    // Any of these may fail, as when a file stands where a folder should go.
    let made = |path: &Path| drop(path.parent().map(fs::create_dir_all));
    match rng.gen_range(0..24) {
        0..=4 => {
            made(&path);
            drop(fs::write(&path, &text));
            format!("write {folder}/{file}")
        }
        5 => {
            use std::io::Write as _;
            if let Ok(mut open) = fs::OpenOptions::new().append(true).open(&path) {
                drop(open.write_all(text.as_bytes()));
            }
            format!("append {folder}/{file}")
        }
        6 => {
            made(&path);
            let temporary = dir.join(".tmp");
            drop(fs::write(&temporary, &text));
            drop(fs::rename(&temporary, &path));
            format!("replace {folder}/{file}")
        }
        7 | 8 => {
            drop(fs::remove_file(&path));
            format!("remove {folder}/{file}")
        }
        9 => {
            made(&target);
            drop(fs::rename(&path, &target));
            format!("rename {folder}/{file} to {}", target.display())
        }
        10 | 11 if !folder.is_empty() && !other.is_empty() => {
            made(&root.join(other));
            drop(fs::rename(&dir, root.join(other)));
            format!("rename folder {folder} to {other}")
        }
        12 if !folder.is_empty() => {
            drop(fs::remove_dir_all(&dir));
            format!("remove folder {folder}")
        }
        13 => {
            use std::os::unix::fs::PermissionsExt;
            let mode = if rng.gen_bool(0.5) { 0o755 } else { 0o644 };
            drop(fs::set_permissions(&path, fs::Permissions::from_mode(mode)));
            format!("chmod {folder}/{file}")
        }
        14 => {
            made(&path);
            drop(std::os::unix::fs::symlink("f1", &path));
            format!("symlink {folder}/{file}")
        }
        15 => {
            let rules = *["build/\n*.log\n", "*.log\n", "c/\n", "f2\n", ""]
                .choose(rng)
                .unwrap();
            drop(fs::write(dir.join(".gitignore"), rules));
            format!("ignore in {folder}: {rules:?}")
        }
        16 => {
            let nested = root.join("nested");
            if nested.exists() {
                drop(fs::remove_dir_all(&nested));
            } else {
                fs::create_dir(&nested).unwrap();
                drop(fs::write(nested.join("f1"), &text));
                git(&nested, &["init", "-q"]);
            }
            "toggle nested repository".into()
        }
        17 if main != root => {
            git(main, &["commit", "-q", "--allow-empty", "-m", "main"]);
            "commit on main".into()
        }
        _ => {
            let branch = format!("topic/{}", rng.gen_range(0..3));
            let commands: [&[&str]; 11] = [
                &["add", "-A"],
                &["add", "-A"],
                &["reset", "-q"],
                &["reset", "-q", "--hard"],
                &["commit", "-q", "-m", "change"],
                &["commit", "-q", "-a", "-m", "change"],
                &["checkout", "-q", "-B", &branch],
                &["checkout", "-q", &branch],
                &["stash", "-q", "-u"],
                &["clean", "-qfd"],
                &["rm", "-q", "--cached", "f1"],
            ];
            let command = *commands.choose(rng).unwrap();
            git(root, command);
            format!("git {}", command.join(" "))
        }
    }
}

/// A client that reads only when told must show what one that reads every time shows.
async fn compare_with_polling(seed: u64, steps: usize, linked: bool) {
    let (_dir, main) = repository();
    let root = if linked {
        let root = main.parent().unwrap().join("linked");
        let path = root.to_str().unwrap();
        assert!(git(&main, &["worktree", "add", "-q", "-b", "linked", path]));
        root
    } else {
        main.clone()
    };
    let mut rng = StdRng::seed_from_u64(seed);
    let mut follower = Follower::armed(&root).await;
    let mut notified = status(&root).await;
    let mut log = Vec::new();
    for step in 0..steps {
        for _ in 0..rng.gen_range(1..4) {
            log.push(mutate(&mut rng, &root, &main));
        }
        // Read on each report. The polling read comes last: reading can rewrite the
        // index, and that report must not cover for one that never came.
        while !follower.settle().await.is_empty() {
            notified = status(&root).await;
        }
        let polled = status(&root).await;
        let recent = log.iter().rev().take(8).rev().cloned().collect::<Vec<_>>();
        assert_eq!(
            notified, polled,
            "seed {seed}, linked {linked}, step {step}; notified left, polled right, after {recent:#?}"
        );
    }
}

/// `SLOPWORLD_WATCH_FUZZ=SEEDSxSTEPS` runs it longer.
#[tokio::test(flavor = "multi_thread")]
async fn reading_on_reports_matches_polling_through_random_edits() {
    let size = std::env::var("SLOPWORLD_WATCH_FUZZ").unwrap_or_else(|_| "4x6".into());
    let (seeds, steps) = size.split_once('x').unwrap();
    let (seeds, steps): (u64, usize) = (seeds.parse().unwrap(), steps.parse().unwrap());
    let mut runs = tokio::task::JoinSet::new();
    for seed in 0..seeds {
        runs.spawn(compare_with_polling(seed, steps, seed % 2 == 1));
        if runs.len() >= 8 {
            runs.join_next().await.unwrap().unwrap();
        }
    }
    while let Some(run) = runs.join_next().await {
        run.unwrap();
    }
}

#[tokio::test]
async fn ignored_writes_are_silent() {
    let (_dir, root) = repository();
    fs::create_dir_all(root.join("build/deep")).unwrap();
    let mut follower = Follower::armed(&root).await;
    status(&root).await;
    follower.settle().await;
    fs::write(root.join("build/deep/x"), "1").unwrap();
    fs::write(root.join("a/out.log"), "1").unwrap();
    fs::create_dir_all(root.join("a/build/x")).unwrap();
    fs::write(root.join("a/build/x/y"), "1").unwrap();
    assert_eq!(follower.settle().await, []);
    // Tracked all the same.
    fs::write(root.join("kept/build/f1"), "2").unwrap();
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn reading_the_status_does_not_keep_reporting_it() {
    let (_dir, root) = repository();
    let mut follower = Follower::armed(&root).await;
    for _ in 0..3 {
        fs::write(root.join("f1"), "changed\n").unwrap();
        let mut reads = 0;
        while !follower.settle().await.is_empty() {
            status(&root).await;
            reads += 1;
            assert!(reads <= 3, "status reads keep waking the watch");
        }
        assert!(reads > 0);
    }
}

#[tokio::test]
async fn contents_of_new_folders_are_followed_at_any_depth() {
    let (_dir, root) = repository();
    let mut follower = Follower::armed(&root).await;
    fs::create_dir_all(root.join("new/deep/er")).unwrap();
    follower.settle().await;
    fs::write(root.join("new/deep/er/x"), "1").unwrap();
    assert!(!follower.settle().await.is_empty());
    fs::rename(root.join("new"), root.join("moved")).unwrap();
    follower.settle().await;
    fs::write(root.join("moved/deep/er/x"), "2").unwrap();
    assert!(!follower.settle().await.is_empty());
}

/// `follow` can take a question's wakeup in the turn that ends the watch; the wait for a
/// retry must still answer that question rather than wait for another.
#[tokio::test]
async fn a_question_whose_wakeup_was_taken_is_answered_while_waiting() {
    let probe = Arc::new(idle::Probe::default());
    let answered = probe.ask();
    idle::PROBE
        .scope(Arc::clone(&probe), async {
            // The wakeup the question sent is consumed, as `follow`'s select! may do.
            idle::question().await;
            tokio::select! {
                () = idle::while_waiting(std::future::pending::<()>()) => unreachable!(),
                reply = tokio::time::timeout(Duration::from_secs(20), answered) => {
                    reply.expect("the pending question was not answered").unwrap();
                }
            }
        })
        .await;
}

#[tokio::test]
async fn a_removed_checkout_is_lost_and_armed_again_on_request() {
    let (dir, root) = repository();
    let mut follower = Follower::armed(&root).await;
    let away = dir.path().join("away");
    fs::rename(&root, &away).unwrap();
    assert_eq!(follower.settle().await.last(), Some(&CheckoutChange::Lost));
    fs::rename(&away, &root).unwrap();
    follower.retry.notify_one();
    assert_eq!(follower.next().await, Some(CheckoutChange::Armed));
}

#[tokio::test]
async fn a_checkout_replaced_through_its_parent_is_noticed_on_request() {
    let (dir, root) = repository();
    let base = dir.path().canonicalize().unwrap();
    let parent = base.join("parent");
    fs::create_dir(&parent).unwrap();
    let inner = parent.join("repo");
    fs::rename(&root, &inner).unwrap();
    let mut follower = Follower::armed(&inner).await;
    // The checkout itself hears nothing of this.
    fs::rename(&parent, base.join("old")).unwrap();
    fs::create_dir_all(&inner).unwrap();
    assert!(git(&inner, &["init", "-q"]));
    assert_eq!(follower.settle().await, []);
    follower.retry.notify_one();
    assert_eq!(follower.next().await, Some(CheckoutChange::Changed));
    assert_eq!(follower.next().await, Some(CheckoutChange::Armed));
    fs::write(inner.join("x"), "1").unwrap();
    assert_eq!(follower.next().await, Some(CheckoutChange::Changed));
}

#[tokio::test]
async fn a_checkout_too_large_to_watch_is_not_walked_again_on_each_request() {
    let (dir, root) = repository();
    for i in 0..=LIMIT {
        fs::create_dir_all(root.join("wide").join(i.to_string())).unwrap();
    }
    let mut follower = Follower::new(&root);
    assert_eq!(follower.settle().await, []);
    // Small enough now, but only a later walk would find out.
    fs::remove_dir_all(root.join("wide")).unwrap();
    for _ in 0..3 {
        follower.retry.notify_one();
        assert_eq!(follower.settle().await, []);
    }
    // A replaced root is walked at once.
    fs::rename(&root, dir.path().join("away")).unwrap();
    fs::create_dir(&root).unwrap();
    assert!(git(&root, &["init", "-q"]));
    follower.retry.notify_one();
    assert_eq!(follower.next().await, Some(CheckoutChange::Armed));
}

#[tokio::test]
async fn a_folder_outside_any_repository_is_not_watched() {
    let dir = tempfile::tempdir().unwrap();
    let mut follower = Follower::new(dir.path());
    assert_eq!(follower.settle().await, []);
}

#[tokio::test]
async fn refs_moved_from_elsewhere_are_reported() {
    let (_dir, main) = repository();
    let linked = main.parent().unwrap().join("linked");
    let path = linked.to_str().unwrap();
    assert!(git(
        &main,
        &["worktree", "add", "-q", "-b", "deep/linked", path]
    ));
    assert!(git(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "second"]
    ));
    let mut follower = Follower::armed(&linked).await;
    status(&linked).await;
    follower.settle().await;
    // Neither touches any index.
    assert!(git(
        &main,
        &["update-ref", "refs/heads/main", "deep/linked"]
    ));
    assert!(!follower.settle().await.is_empty());
    assert!(git(&main, &["pack-refs", "--all"]));
    follower.settle().await;
    assert!(git(
        &main,
        &["update-ref", "refs/heads/deep/linked", "main~1"]
    ));
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn a_linked_worktree_ignores_the_main_worktrees_index() {
    let (_dir, main) = repository();
    fs::create_dir(main.join("build")).unwrap();
    let linked = main.parent().unwrap().join("linked");
    let path = linked.to_str().unwrap();
    assert!(git(&main, &["worktree", "add", "-q", "-b", "linked", path]));
    // An ignored folder makes an index change cost a check-ignore as well.
    fs::create_dir(linked.join("build")).unwrap();
    let mut follower = Follower::armed(&linked).await;
    status(&linked).await;
    follower.settle().await;
    fs::write(main.join("f1"), "staged in main\n").unwrap();
    assert!(git(&main, &["add", "f1"]));
    assert!(git(&main, &["update-index", "--refresh"]));
    assert_eq!(follower.settle().await, []);
    // Its own index still counts.
    fs::write(linked.join("f1"), "staged here\n").unwrap();
    follower.settle().await;
    assert!(git(&linked, &["add", "f1"]));
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn dropping_an_ignore_rule_follows_the_folder_it_hid() {
    let (_dir, root) = repository();
    fs::create_dir(root.join("build")).unwrap();
    for rules in [root.join(".gitignore"), root.join(".git/info/exclude")] {
        fs::write(&rules, "build/\n").unwrap();
        let mut follower = Follower::armed(&root).await;
        fs::write(&rules, "").unwrap();
        follower.settle().await;
        fs::write(root.join("build/x"), "1").unwrap();
        assert!(!follower.settle().await.is_empty(), "{}", rules.display());
        fs::write(root.join(".gitignore"), "").unwrap();
    }
}

#[tokio::test]
async fn mode_changes_are_reported() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root) = repository();
    let mut follower = Follower::armed(&root).await;
    fs::set_permissions(root.join("f1"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn a_nested_repository_that_becomes_plain_folders_is_followed() {
    let (_dir, root) = repository();
    let deep = root.join("nested/deep");
    fs::create_dir_all(&deep).unwrap();
    assert!(git(&root.join("nested"), &["init", "-q"]));
    let mut follower = Follower::armed(&root).await;
    fs::remove_dir_all(root.join("nested/.git")).unwrap();
    follower.settle().await;
    fs::write(deep.join("x"), "1").unwrap();
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn a_file_tracked_inside_an_ignored_folder_is_followed() {
    let (_dir, root) = repository();
    fs::create_dir(root.join("build")).unwrap();
    fs::write(root.join("build/x"), "1").unwrap();
    let mut follower = Follower::armed(&root).await;
    assert!(git(&root, &["add", "-f", "build/x"]));
    status(&root).await;
    follower.settle().await;
    fs::write(root.join("build/x"), "2").unwrap();
    assert!(!follower.settle().await.is_empty());
}

#[tokio::test]
async fn a_write_in_a_submodule_does_not_unhide_ignored_folders() {
    let (_dir, root) = repository();
    let sub = root.join("sub");
    fs::create_dir(&sub).unwrap();
    assert!(git(&sub, &["init", "-q"]));
    assert!(git(&sub, &["commit", "-q", "--allow-empty", "-m", "x"]));
    assert!(git(&root, &["add", "sub"]));
    let mut follower = Follower::armed(&root).await;
    status(&root).await;
    follower.settle().await;
    fs::write(sub.join("x"), "1").unwrap();
    fs::write(root.join(":(odd)"), "1").unwrap();
    fs::create_dir(root.join("build")).unwrap();
    follower.settle().await;
    fs::write(root.join("build/x"), "1").unwrap();
    assert_eq!(follower.settle().await, []);
}

#[tokio::test]
async fn constant_writes_are_checked_at_intervals() {
    let (_dir, root) = repository();
    let mut follower = Follower::armed(&root).await;
    let end = Instant::now() + CHECK * 5;
    while Instant::now() < end {
        fs::write(root.join("f1"), format!("{:?}", Instant::now())).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let reports = follower.settle().await.len();
    assert!((1..=7).contains(&reports), "{reports} reports");
}

#[tokio::test]
async fn an_edit_to_the_repository_attributes_is_reported() {
    let (_dir, root) = repository();
    fs::create_dir_all(root.join(".git/info")).unwrap();
    let mut follower = Follower::armed(&root).await;
    fs::write(root.join(".git/info/attributes"), "f1 -diff\n").unwrap();
    assert!(!follower.settle().await.is_empty());
}
