use super::*;
use std::sync::mpsc;

const LIMIT: Duration = Duration::from_secs(10);

fn snapshot(next_id: u64) -> Stored {
    Stored {
        next_id,
        ..Stored::default()
    }
}

#[test]
fn a_stalled_disk_delays_neither_callers_nor_a_bounded_flush() {
    let (started, starts) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let store = Store::with_writer(PathBuf::new(), move |_, stored| {
        started.send(stored.next_id).unwrap();
        released.recv().unwrap();
        Ok(())
    });

    store.save(snapshot(1));
    assert_eq!(starts.recv_timeout(LIMIT).unwrap(), 1);
    // The writer is stuck in the first save; these return all the same.
    store.save(snapshot(2));
    store.save(snapshot(3));
    assert!(!store.flush(Duration::ZERO));

    release.send(()).unwrap();
    // Only the newest waiting snapshot is written.
    assert_eq!(starts.recv_timeout(LIMIT).unwrap(), 3);
    release.send(()).unwrap();
    assert!(store.flush(LIMIT));
    starts.try_recv().unwrap_err();
}

#[test]
fn a_failed_save_does_not_stop_later_ones() {
    let (wrote, writes) = mpsc::channel();
    let store = Store::with_writer(PathBuf::new(), move |_, stored| {
        wrote.send(stored.next_id).unwrap();
        anyhow::ensure!(stored.next_id != 1, "disk full");
        Ok(())
    });

    for id in [1, 2] {
        store.save(snapshot(id));
        assert!(store.flush(LIMIT));
    }
    assert_eq!(writes.try_iter().collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn dropping_the_store_still_writes_what_is_queued() {
    let (started, starts) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let store = Store::with_writer(PathBuf::new(), move |_, stored| {
        started.send(stored.next_id).unwrap();
        released.recv().unwrap();
        Ok(())
    });

    store.save(snapshot(1));
    assert_eq!(starts.recv_timeout(LIMIT).unwrap(), 1);
    store.save(snapshot(2));
    drop(store);
    release.send(()).unwrap();
    assert_eq!(starts.recv_timeout(LIMIT).unwrap(), 2);
    release.send(()).unwrap();
}
