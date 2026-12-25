use super::*;

#[tokio::test]
async fn cancelled_request_retains_supplied_lease_until_publication() {
    let root = std::env::temp_dir().join(format!("slopd-task-io-{}", uuid::Uuid::new_v4()));
    let store = TaskStore::load(root.clone()).await.unwrap();
    let boundary = Arc::new(tokio::sync::RwLock::new(()));
    let lease = boundary.clone().read_owned().await;
    let runtime_store = store.clone();
    let operation = runtime_store.access(lease);
    let (entered, reached) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let request = tokio::spawn(operation.run(move |tasks| {
        entered.send(()).unwrap();
        wait.recv().unwrap();
        tasks.create("host".into(), "agent".into(), "survives disconnect".into())
    }));
    tokio::time::timeout(std::time::Duration::from_secs(20), reached)
        .await
        .unwrap()
        .unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    boundary.try_write().unwrap_err();
    release.send(()).unwrap();
    let _guard = tokio::time::timeout(std::time::Duration::from_secs(20), boundary.write())
        .await
        .unwrap();
    let accepted = store.access(()).all_tasks_async().await.unwrap();
    assert_eq!(
        runtime_store.access(()).all_tasks_async().await.unwrap()[0].id,
        accepted[0].id
    );
    let reloaded = TaskStore::load(root.clone())
        .await
        .unwrap()
        .access(())
        .all_tasks_async()
        .await
        .unwrap();
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].id, reloaded[0].id);
    assert_eq!(reloaded[0].body, "survives disconnect");
    std::fs::remove_dir_all(root).unwrap();
}

/// A write stalled inside its disk write holds only the writer: reads answer from the
/// accepted state meanwhile, and see the write once it has published. The reads run on
/// their own thread, so a read stuck on the index lock fails the test (after releasing
/// the write) instead of hanging it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reads_answer_while_a_write_is_inside_its_disk_sync() {
    let root = std::env::temp_dir().join(format!("slopd-task-io-{}", uuid::Uuid::new_v4()));
    let store = TaskStore::load(root.clone()).await.unwrap();
    let first = store
        .access(())
        .run(|tasks| tasks.create("host".into(), "agent".into(), "first".into()))
        .await
        .unwrap();
    let (entered, release) = crate::tasks::records::pause::arm(&root);
    let write = tokio::spawn(
        store
            .access(())
            .run(|tasks| tasks.create("host".into(), "agent".into(), "second".into())),
    );
    tokio::task::spawn_blocking(move || {
        entered
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the write reached its disk sync")
    })
    .await
    .unwrap();

    let reader = store.clone();
    let runtime = tokio::runtime::Handle::current();
    let (answered, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let reads = runtime.block_on(async {
            let all = reader.access(()).all_tasks_async().await.unwrap();
            let (revision, listed) = reader
                .access(())
                .all_tasks_since_async(None, true)
                .await
                .unwrap();
            let visible = reader.access(()).tasks_for_async("agent").await.unwrap();
            let own = reader
                .access(())
                .task_for_async("agent", &first.id)
                .await
                .unwrap();
            let any = reader.access(()).task_any_async(&first.id).await.unwrap();
            (all, revision, listed, visible, own, any, first.id)
        });
        drop(answered.send(reads));
    });
    let reads = tokio::task::spawn_blocking(move || {
        answers.recv_timeout(std::time::Duration::from_secs(20))
    })
    .await
    .unwrap();
    // Release before asserting, so a failed read cannot leave the writer paused.
    release.send(()).unwrap();
    let (all, revision, listed, visible, own, any, first) =
        reads.expect("a read waited for the write's disk sync");
    assert_eq!(all.len(), 1);
    assert_eq!(listed.unwrap().len(), 1);
    assert_eq!(visible.len(), 1);
    assert_eq!(own.unwrap().id, first);
    assert_eq!(any.unwrap().id, first);

    let second = write.await.unwrap().unwrap();
    let (after, listed) = store
        .access(())
        .all_tasks_since_async(Some(revision), false)
        .await
        .unwrap();
    let listed = listed.expect("the publication changed the revision");
    assert_eq!(
        listed.iter().map(|t| &t.id).collect::<Vec<_>>(),
        [&first, &second.id]
    );
    let (unchanged, none) = store
        .access(())
        .all_tasks_since_async(Some(after.clone()), false)
        .await
        .unwrap();
    assert_eq!(unchanged, after);
    assert!(none.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

/// Bulk reads copy every task, so they run off the runtime: while they wait on the
/// index, a single-threaded runtime still runs other work.
#[tokio::test(flavor = "current_thread")]
async fn bulk_reads_leave_the_runtime_free() {
    let root = std::env::temp_dir().join(format!("slopd-task-io-{}", uuid::Uuid::new_v4()));
    let store = TaskStore::load(root.clone()).await.unwrap();
    store
        .access(())
        .run(|tasks| tasks.create("host".into(), "agent".into(), "listed".into()))
        .await
        .unwrap();
    // Hold the index on another thread, as a long publication would; a watchdog releases
    // it, so an inline read that blocks the runtime fails instead of hanging.
    let (held, holding) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let accepted = Arc::clone(&store.accepted);
    let holder = std::thread::spawn(move || {
        let _index = accepted.write().unwrap();
        held.send(()).unwrap();
        // Ok: released by the test; Err(Timeout): the runtime was blocked.
        released
            .recv_timeout(std::time::Duration::from_secs(20))
            .is_ok()
    });
    holding.recv().unwrap();
    let all = tokio::spawn(store.access(()).all_tasks_async());
    let visible = tokio::spawn(store.access(()).tasks_for_async("agent"));
    let since = tokio::spawn(store.access(()).all_tasks_since_async(None, false));
    // Runs only if the reads above yielded the runtime's one thread.
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    release.send(()).unwrap_or_default();
    assert!(holder.join().unwrap(), "a bulk read blocked the runtime");
    assert_eq!(all.await.unwrap().unwrap().len(), 1);
    assert_eq!(visible.await.unwrap().unwrap().len(), 1);
    assert_eq!(since.await.unwrap().unwrap().1.unwrap().len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

/// A write whose disk commit fails publishes nothing for readers.
#[tokio::test]
async fn a_failed_write_leaves_readers_on_the_accepted_state() {
    let root = std::env::temp_dir().join(format!("slopd-task-io-{}", uuid::Uuid::new_v4()));
    let store = TaskStore::load(root.clone()).await.unwrap();
    let task = store
        .access(())
        .run(|tasks| tasks.create("host".into(), "agent".into(), "kept".into()))
        .await
        .unwrap();
    let (before, _) = store
        .access(())
        .all_tasks_since_async(None, false)
        .await
        .unwrap();
    let _fault = crate::paths::fail_writes(&root.join("tasks"));
    let id = task.id.clone();
    store
        .access(())
        .run(move |tasks| tasks.update("agent", "agent", &id, Status::Accepted, None))
        .await
        .unwrap_err();
    let (after, _) = store
        .access(())
        .all_tasks_since_async(None, false)
        .await
        .unwrap();
    assert_eq!(after, before);
    let read = store.access(()).task_any_async(&task.id).await.unwrap();
    assert_eq!(read.unwrap().status, Status::Queued);
    std::fs::remove_dir_all(root).unwrap();
}
