use super::*;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

#[test]
fn decoding_keeps_output_and_exit_and_drops_replies() {
    assert_eq!(
        PaneEvent::decode(b"%output %1 a\\033b"),
        Some(PaneEvent::Output(b"a\x1bb".to_vec()))
    );
    assert_eq!(PaneEvent::decode(b"%exit"), Some(PaneEvent::Exit));
    assert_eq!(PaneEvent::decode(b"%begin 1 2 0"), None);
    assert_eq!(PaneEvent::decode(b"%window-renamed @1 x"), None);
}

#[tokio::test]
async fn pane_output_skips_replies_and_survives_cancellation() {
    let (tx, rx) = mpsc::channel(2);
    let mut output = PaneOutput::from_chunks(rx);
    tx.send(b"%begin 1 2 0\n%end 1 2 0\n%output %1 par".to_vec())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_millis(10), output.recv())
        .await
        .unwrap_err();
    tx.send(b"tial\n%exit\n".to_vec()).await.unwrap();
    drop(tx);
    assert_eq!(
        output.recv().await,
        Some(PaneEvent::Output(b"partial".to_vec()))
    );
    assert_eq!(output.recv().await, Some(PaneEvent::Exit));
    assert_eq!(output.recv().await, None);
}

#[tokio::test]
async fn control_reader_splits_lines_and_trims_network_endings() {
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let file = std::fs::File::from(OwnedFd::from(reader));
    let mut lines = spawn_line_reader(file);

    writer.write_all(b"first\r\nsecond\nlast").unwrap();
    drop(writer);

    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"second".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_reassembles_chunk_boundaries() {
    let (tx, rx) = mpsc::channel(4);
    let mut lines = LineReceiver::new(rx);
    tx.send(b"first\r".to_vec()).await.unwrap();
    tx.send(b"\nsecond\nlast".to_vec()).await.unwrap();
    drop(tx);

    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"second".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[test]
fn bounded_control_sender_exits_when_receiver_is_cancelled() {
    let (tx, rx) = mpsc::channel(1);
    tx.try_send(vec![1]).unwrap();
    let sender = std::thread::spawn(move || tx.blocking_send(vec![2]).is_err());
    drop(rx);
    assert!(sender.join().unwrap());
}

#[tokio::test]
async fn control_line_receiver_preserves_dense_lines_and_unterminated_tail() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = LineReceiver::new(rx);
    let mut chunk = Vec::new();
    for index in 0..512 {
        chunk.extend_from_slice(format!("%output %1 {index}\r\n").as_bytes());
    }
    chunk.extend_from_slice(b"tail\r");
    tx.send(chunk).await.unwrap();
    drop(tx);

    for index in 0..512 {
        assert_eq!(
            lines.recv().await.unwrap(),
            format!("%output %1 {index}").as_bytes()
        );
    }
    assert_eq!(lines.recv().await.as_deref(), Some(b"tail".as_slice()));
    assert_eq!(lines.recv().await, None);
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_resumes_compacted_partial_line_after_cancellation() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = LineReceiver::new(rx);
    tx.send(b"first\npartial\r".to_vec()).await.unwrap();
    assert_eq!(lines.recv().await.as_deref(), Some(b"first".as_slice()));

    // Poll recv through compaction until it awaits the next chunk, then cancel it.
    tokio::select! {
        biased;
        line = lines.recv() => panic!("partial line returned before next chunk: {line:?}"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(lines.pending, b"partial\r");
    assert_eq!(lines.searched, lines.pending.len());

    tx.send(b"\n\nlast\n".to_vec()).await.unwrap();
    drop(tx);
    assert_eq!(lines.recv().await.as_deref(), Some(b"partial".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"last".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_releases_large_buffer_without_losing_following_lines() {
    let (tx, rx) = mpsc::channel(1);
    let mut lines = LineReceiver::new(rx);
    let long_line = vec![b'x'; 3 * QUEUE_CHUNK_BYTES];
    let mut chunk = long_line.clone();
    chunk.extend_from_slice(b"\nnext\nfinal");
    tx.send(chunk).await.unwrap();
    drop(tx);

    assert_eq!(lines.recv().await.unwrap(), long_line);
    assert!(lines.pending.capacity() <= QUEUE_CHUNK_BYTES * 2);
    assert_eq!(lines.recv().await.as_deref(), Some(b"next".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"final".as_slice()));
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_line_receiver_resumes_long_line_after_cancelled_recv() {
    let (tx, rx) = mpsc::channel(4);
    let mut lines = LineReceiver::new(rx);
    let chunk = vec![b'x'; QUEUE_CHUNK_BYTES];
    for _ in 0..3 {
        tx.send(chunk.clone()).await.unwrap();
    }

    // Like the control loop's timer branch, cancel recv while a partial line is pending.
    tokio::time::timeout(Duration::from_millis(10), lines.recv())
        .await
        .unwrap_err();
    assert_eq!(lines.pending.len(), 3 * QUEUE_CHUNK_BYTES);
    assert_eq!(lines.searched, lines.pending.len());

    tx.send(b"\r\nnext\nfinal\r".to_vec()).await.unwrap();
    drop(tx);
    assert_eq!(
        lines.recv().await.unwrap(),
        vec![b'x'; 3 * QUEUE_CHUNK_BYTES]
    );
    assert_eq!(lines.recv().await.as_deref(), Some(b"next".as_slice()));
    assert_eq!(lines.recv().await.as_deref(), Some(b"final".as_slice()));
    assert_eq!(lines.recv().await, None);
    assert_eq!(lines.recv().await, None);
}

#[tokio::test]
async fn control_attach_wait_returns_initial_output_after_success() {
    let (tx, rx) = mpsc::channel(4);
    let mut rx = LineReceiver::new(rx);
    tx.send(b"%begin 1 2 0\n".to_vec()).await.unwrap();
    tx.send(b"%output %0 hello\n".to_vec()).await.unwrap();
    tx.send(b"%end 1 2 0\n".to_vec()).await.unwrap();

    let pending = wait_for_attach(&mut rx).await.unwrap();
    assert_eq!(
        pending,
        vec![b"%begin 1 2 0".to_vec(), b"%output %0 hello".to_vec()]
    );
}

#[tokio::test]
async fn control_attach_wait_reports_tmux_error_detail() {
    let (tx, rx) = mpsc::channel(4);
    let mut rx = LineReceiver::new(rx);
    tx.send(b"%begin 1 2 0\n".to_vec()).await.unwrap();
    tx.send(b"can't find session: missing\n".to_vec())
        .await
        .unwrap();
    tx.send(b"%error 1 2 0\n".to_vec()).await.unwrap();

    let error = wait_for_attach(&mut rx).await.unwrap_err();
    assert_eq!(error.to_string(), "can't find session: missing");
}

async fn fenced(lines: &[&[u8]], pending: &[&[u8]]) -> (FencedSnapshot, LineReceiver) {
    let (tx, rx) = mpsc::channel(lines.len().max(1));
    let mut rx = LineReceiver::new(rx);
    for line in lines {
        tx.send([*line, b"\n"].concat()).await.unwrap();
    }
    drop(tx);
    let pending = pending.iter().map(|line| line.to_vec()).collect();
    (fence_snapshot(&mut rx, pending).await.unwrap(), rx)
}

#[tokio::test]
async fn attach_snapshot_drops_output_it_contains_and_leaves_later_output_queued() {
    let (snapshot, mut rx) = fenced(
        &[
            b"%output %0 covered",
            b"capture-pane -p -e ; display-message -p",
            b"%begin 1 7 1",
            b"history",
            b"%end 1 6 1",
            b"",
            b"%end 1 7 1",
            b"%begin 1 8 1",
            b"1 3 1 0 0 0 0 0 0 1 default 0 0 23 1 0 0 title",
            b"%end 1 8 1",
            b"%output %0 after",
        ],
        &[b"%begin 1 2 0", b"%output %0 handshake"],
    )
    .await;
    let screen = snapshot.screen.expect("the rows reply seeds the mirror");
    assert_eq!(screen.lines, ["history", "%end 1 6 1", ""]);
    assert_eq!(
        (screen.cx, screen.cy, screen.title.as_str()),
        (3, 1, "title")
    );
    assert!(screen.bracketed_paste);
    assert_eq!(
        snapshot.pending,
        [
            b"%begin 1 2 0".to_vec(),
            b"capture-pane -p -e ; display-message -p".to_vec()
        ]
    );
    assert_eq!(rx.recv().await.unwrap(), b"%output %0 after");
}

#[tokio::test]
async fn failed_attach_snapshot_replays_every_buffered_record() {
    let (snapshot, _) = fenced(
        &[
            b"%output %0 before",
            b"%begin 1 7 1",
            b"can't find pane",
            b"%error 1 7 1",
            b"%begin 1 8 1",
            b"%error 1 8 1",
        ],
        &[b"%output %0 handshake"],
    )
    .await;
    assert!(snapshot.screen.is_none());
    assert_eq!(
        snapshot.pending,
        [
            b"%output %0 handshake".to_vec(),
            b"%output %0 before".to_vec()
        ]
    );

    let (snapshot, _) = fenced(&[b"%output %0 last", b"%exit"], &[]).await;
    assert!(snapshot.screen.is_none());
    assert_eq!(
        snapshot.pending,
        [b"%output %0 last".to_vec(), b"%exit".to_vec()]
    );
}

#[tokio::test]
async fn control_read_failures_reach_the_attach_boundary() {
    let root = std::env::temp_dir();
    let master = std::fs::File::open(root).unwrap(); // Reading a directory fails with EISDIR.
    let mut receiver = spawn_line_reader(master);
    let error = wait_for_attach(&mut receiver).await.unwrap_err();
    assert!(error.downcast_ref::<std::io::Error>().is_some());
}
