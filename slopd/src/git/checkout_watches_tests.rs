use super::*;
use std::fs;
use std::time::Duration;
use tokio::sync::mpsc;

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

fn repository() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("repo");
    fs::create_dir(&root).unwrap();
    assert!(git(&root, &["init", "-q", "-b", "main"]));
    fs::write(root.join("f1"), "one\n").unwrap();
    assert!(git(&root, &["add", "-A"]));
    assert!(git(&root, &["commit", "-qm", "first"]));
    (dir, root)
}

fn subscribe(
    watches: &CheckoutWatches,
    root: &Path,
) -> (Subscription, mpsc::UnboundedReceiver<CheckoutChange>) {
    let (sender, changes) = mpsc::unbounded_channel();
    let subscription = watches.subscribe(root, move |change| {
        if sender.send(change).is_err() {
            // The test stopped listening.
        }
    });
    (subscription, changes)
}

async fn next(changes: &mut mpsc::UnboundedReceiver<CheckoutChange>) -> Option<CheckoutChange> {
    tokio::time::timeout(Duration::from_secs(20), changes.recv())
        .await
        .ok()
        .flatten()
}

#[tokio::test]
async fn subscribers_of_one_checkout_share_its_watch() {
    let (_dir, root) = repository();
    let watches = CheckoutWatches::default();
    let (first, mut first_changes) = subscribe(&watches, &root);
    assert_eq!(next(&mut first_changes).await, Some(CheckoutChange::Armed));
    // A late subscriber hears that it is armed, without a walk of its own.
    let (second, mut second_changes) = subscribe(&watches, &root);
    assert_eq!(next(&mut second_changes).await, Some(CheckoutChange::Armed));
    assert_eq!(watches.watched(), 1);
    fs::write(root.join("f1"), "two\n").unwrap();
    assert_eq!(
        next(&mut first_changes).await,
        Some(CheckoutChange::Changed)
    );
    assert_eq!(
        next(&mut second_changes).await,
        Some(CheckoutChange::Changed)
    );
    // The watch outlives one subscriber, not both.
    drop(first);
    assert_eq!(watches.watched(), 1);
    fs::write(root.join("f1"), "three\n").unwrap();
    assert_eq!(
        next(&mut second_changes).await,
        Some(CheckoutChange::Changed)
    );
    drop(second);
    assert_eq!(watches.watched(), 0);
    // Subscribing again starts a fresh watch.
    let (_third, mut third_changes) = subscribe(&watches, &root);
    assert_eq!(next(&mut third_changes).await, Some(CheckoutChange::Armed));
    assert_eq!(watches.watched(), 1);
}

#[tokio::test]
async fn a_checkout_too_large_to_watch_stays_unwalked_when_subscribed_again() {
    let (dir, root) = repository();
    for i in 0..=crate::git::watch::LIMIT {
        fs::create_dir_all(root.join("wide").join(i.to_string())).unwrap();
    }
    let watches = CheckoutWatches::default();
    let (first, _first_changes) = subscribe(&watches, &root);
    tokio::time::timeout(Duration::from_secs(20), async {
        while !watches.backing_off(&root) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the walk fails as too large");
    // A hidden page drops the checkout and asks again when shown.
    drop(first);
    assert_eq!(watches.watched(), 0);
    // Small enough now, but only a later walk would find out.
    fs::remove_dir_all(root.join("wide")).unwrap();
    let (second, mut second_changes) = subscribe(&watches, &root);
    second.retry();
    assert_eq!(
        tokio::time::timeout(Duration::from_millis(500), second_changes.recv())
            .await
            .ok(),
        None
    );
    // A replaced root is walked at once.
    fs::rename(&root, dir.path().join("away")).unwrap();
    fs::create_dir(&root).unwrap();
    assert!(git(&root, &["init", "-q"]));
    second.retry();
    assert_eq!(next(&mut second_changes).await, Some(CheckoutChange::Armed));
}
