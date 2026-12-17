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
    tokio::time::timeout(std::time::Duration::from_secs(5), reached)
        .await
        .unwrap()
        .unwrap();
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    boundary.try_write().unwrap_err();
    release.send(()).unwrap();
    let _guard = tokio::time::timeout(std::time::Duration::from_secs(5), boundary.write())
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

/// A write stalled in its disk sync holds only the writer: reads answer from accepted
/// state meanwhile, and see the write once it has published.
#[tokio::test]
async fn reads_answer_while_a_write_holds_the_writer() {
    let root = std::env::temp_dir().join(format!("slopd-task-io-{}", uuid::Uuid::new_v4()));
    let store = TaskStore::load(root.clone()).await.unwrap();
    let first = store
        .access(())
        .run(|tasks| tasks.create("host".into(), "agent".into(), "first".into()))
        .await
        .unwrap();
    let (entered, reached) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let write = tokio::spawn(store.access(()).run(move |tasks| {
        entered.send(()).unwrap();
        wait.recv().unwrap();
        tasks.create("host".into(), "agent".into(), "second".into())
    }));
    reached.await.unwrap();
    let reads = async {
        let all = store.access(()).all_tasks_async().await.unwrap();
        let (revision, listed) = store
            .access(())
            .all_tasks_since_async(None, true)
            .await
            .unwrap();
        let visible = store.access(()).tasks_for_async("agent").await.unwrap();
        let own = store
            .access(())
            .task_for_async("agent", &first.id)
            .await
            .unwrap();
        let any = store.access(()).task_any_async(&first.id).await.unwrap();
        (all, revision, listed, visible, own, any)
    };
    let (all, revision, listed, visible, own, any) =
        tokio::time::timeout(std::time::Duration::from_secs(5), reads)
            .await
            .expect("a read waited for the writer");
    assert_eq!(all.len(), 1);
    assert_eq!(listed.unwrap().len(), 1);
    assert_eq!(visible.len(), 1);
    assert_eq!(own.unwrap().id, first.id);
    assert_eq!(any.unwrap().id, first.id);
    release.send(()).unwrap();
    let second = write.await.unwrap().unwrap();
    let (after, listed) = store
        .access(())
        .all_tasks_since_async(Some(revision), false)
        .await
        .unwrap();
    let listed = listed.expect("the publication changed the revision");
    assert_eq!(
        listed.iter().map(|t| &t.id).collect::<Vec<_>>(),
        [&first.id, &second.id]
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
