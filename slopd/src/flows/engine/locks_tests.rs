use std::sync::Arc;
use std::time::Duration;

use super::KeyedLocks;

#[tokio::test]
async fn a_key_s_lock_excludes_its_holders_and_not_other_keys() {
    let locks = Arc::new(KeyedLocks::default());
    let held = locks.lock("a").await;
    // Another key is free.
    drop(locks.lock("b").await);
    let waiting = tokio::spawn({
        let locks = Arc::clone(&locks);
        async move { drop(locks.lock("a").await) }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        !waiting.is_finished(),
        "a second holder of the same key waits"
    );
    drop(held);
    waiting.await.unwrap();
}

#[tokio::test]
async fn unheld_locks_are_dropped_from_the_map() {
    let locks = KeyedLocks::default();
    for key in ["a", "b", "c"] {
        drop(locks.lock(key).await);
    }
    let _held = locks.lock("d").await;
    assert_eq!(locks.locks.lock().unwrap().len(), 1);
}
