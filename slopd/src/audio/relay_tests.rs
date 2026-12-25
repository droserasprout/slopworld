use super::*;
use futures::{StreamExt, future::pending};
use std::sync::atomic::AtomicUsize;

struct Endless(Arc<AtomicUsize>);

impl Read for Endless {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.fetch_add(1, Ordering::SeqCst);
        buffer.fill(0xff);
        Ok(buffer.len())
    }
}

#[tokio::test]
async fn backpressure_reads_only_one_bounded_chunk_per_pull() {
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let registration = listeners.register(id).unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let mut chunks = Box::pin(registration.chunks(Box::new(Endless(reads.clone())), pending()));
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    for expected in 1..=3 {
        assert_eq!(chunks.next().await.unwrap().unwrap().len(), CHUNK);
        assert_eq!(reads.load(Ordering::SeqCst), expected);
    }
    drop(chunks);
    wait_for_release(&listeners, id).await;
}

#[tokio::test]
async fn rotation_releases_an_unpolled_response_and_its_listener_slot() {
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let (rotate, rotated) = oneshot::channel();
    let reads = Arc::new(AtomicUsize::new(0));
    let stream = listeners
        .register(id)
        .unwrap()
        .chunks(Box::new(Endless(reads.clone())), async {
            rotated.await.unwrap();
        });
    rotate.send(()).unwrap();
    wait_for_release(&listeners, id).await;
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert!(Box::pin(stream).next().await.is_none());
}

async fn wait_for_release(listeners: &Listeners, id: Uuid) {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while listeners.title(id).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[test]
fn reusing_a_closed_listener_id_cannot_publish_a_delayed_old_title() {
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let first = listeners.register(id).unwrap();
    let old = first.listener.clone();
    drop(first);
    let _current = listeners.register(id).unwrap();
    assert!(old.cancelled.load(Ordering::Acquire));
    *old.title.lock().unwrap() = Some("late".into());
    assert_eq!(listeners.title(id), Some(None));
    listeners.shutdown();
    assert!(matches!(
        listeners.register(Uuid::new_v4()),
        Err(OpenError::Unavailable)
    ));
}

#[tokio::test]
async fn dropping_a_listener_before_station_headers_retires_its_opening_request() {
    use tokio::io::AsyncReadExt;
    let station = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", station.local_addr().unwrap());
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let owner = listeners.clone();
    let open = tokio::spawn(async move { owner.open(id, url, None, pending()).await.map(drop) });
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        let (mut socket, _) = station.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        assert_eq!(listeners.title(id), Some(None));
        open.abort();
        assert!(open.await.is_err_and(|error| error.is_cancelled()));
        assert_eq!(listeners.title(id), None);
        assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
    })
    .await
    .expect("opening a silent station should cancel before its header deadline");
}

#[test]
fn full_registry_retains_active_listeners_and_releases_capacity_on_disconnect() {
    let listeners = Arc::new(Listeners::default());
    let mut active = (0..MAX_LISTENERS)
        .map(|_| listeners.register(Uuid::new_v4()).unwrap())
        .collect::<Vec<_>>();
    let id = active.last().unwrap().id;
    assert!(matches!(listeners.register(id), Err(OpenError::Duplicate)));
    assert!(matches!(
        listeners.register(Uuid::new_v4()),
        Err(OpenError::Unavailable)
    ));
    drop(active.pop().unwrap());
    assert_eq!(listeners.title(id), None);
    drop(listeners.register(id).unwrap());
}

/// Serve `/list.m3u` (two entries) and each entry's name as its body, then count requests.
async fn playlist_server() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let line = String::from_utf8_lossy(&request);
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_owned();
            let body = if path == "/list.m3u" {
                "#EXTM3U\n#EXTINF:-1,First song\na.ogg\n#EXTINF:-1,Second song\nb.ogg\n".into()
            } else {
                path
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/ogg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
        }
    });
    base
}

#[tokio::test]
async fn a_playlist_serves_the_chosen_entry_under_its_title_and_wraps() {
    let base = playlist_server().await;
    let listeners = Arc::new(Listeners::default());
    for (entry, path, title) in [
        (None, "/a.ogg", "First song"),
        (Some(1), "/b.ogg", "Second song"),
        (Some(2), "/a.ogg", "First song"),
    ] {
        let id = Uuid::new_v4();
        let (_, body) = listeners
            .open(id, format!("{base}/list.m3u"), entry, pending())
            .await
            .unwrap();
        assert_eq!(listeners.title(id), Some(Some(title.into())));
        let bytes: Vec<u8> = Box::pin(body)
            .map(|chunk| chunk.unwrap().to_vec())
            .concat()
            .await;
        assert_eq!(bytes, path.as_bytes());
    }
}

#[tokio::test]
async fn a_finished_entry_keeps_its_title_for_the_listener_until_the_id_is_reused() {
    let base = playlist_server().await;
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let (_, body) = listeners
        .open(id, format!("{base}/list.m3u"), Some(1), pending())
        .await
        .unwrap();
    // The browser downloads the whole entry, then plays it for minutes.
    Box::pin(body).for_each(|_| async {}).await;
    wait_for_release(&listeners, id).await;
    assert_eq!(listeners.last_title(id), Some(Some("Second song".into())));
    assert_eq!(listeners.last_title(Uuid::new_v4()), None);
    let again = listeners.register(id).unwrap();
    assert_eq!(listeners.last_title(id), Some(None));
    drop(again);
    assert_eq!(listeners.last_title(id), None);
}

#[test]
fn a_disconnected_listener_leaves_no_title() {
    let listeners = Arc::new(Listeners::default());
    let id = Uuid::new_v4();
    let registration = listeners.register(id).unwrap();
    *registration.listener.title.lock().unwrap() = Some("live".into());
    drop(registration);
    assert_eq!(listeners.last_title(id), None);
}

#[test]
fn finished_titles_are_bounded() {
    let listeners = Arc::new(Listeners::default());
    let first = Uuid::new_v4();
    for id in std::iter::once(first).chain((0..MAX_LISTENERS).map(|_| Uuid::new_v4())) {
        let registration = listeners.register(id).unwrap();
        *registration.listener.title.lock().unwrap() = Some("song".into());
        registration
            .listener
            .delivered
            .store(true, Ordering::Release);
        drop(registration);
    }
    assert_eq!(listeners.finished.lock().unwrap().len(), MAX_LISTENERS);
    assert_eq!(listeners.last_title(first), None);
}
