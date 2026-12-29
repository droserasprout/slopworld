use super::*;
use crate::audio::ogg::tests::{ident, page};
use futures::StreamExt;

fn read(bytes: &[u8]) -> Page {
    ogg::read_page(&mut &bytes[..]).unwrap().unwrap()
}

/// A track: its identification header, two more header pages, then one audio page
/// per second up to `seconds`.
fn track(serial: u32, seconds: u64) -> Vec<Page> {
    let mut pages = vec![
        read(&page(serial, 0x02, 0, &ident(44_100))),
        read(&page(serial, 0, 0, b"\x03vorbis")),
        read(&page(serial, 0, 0, b"\x05vorbis")),
    ];
    for second in 1..=seconds {
        pages.push(read(&page(
            serial,
            0,
            i64::try_from(second * 44_100).unwrap(),
            &[u8::try_from(second).unwrap(); 8],
        )));
    }
    pages
}

fn feed_with(pages: impl IntoIterator<Item = Page>) -> Arc<SpotifyFeed> {
    let feed = Arc::new(SpotifyFeed::default());
    for page in pages {
        feed.lock().accept(page);
    }
    feed
}

/// Every page a response yields until it ends or waits for more.
async fn drain(stream: impl Stream<Item = io::Result<Bytes>>) -> Vec<Page> {
    futures::pin_mut!(stream);
    let mut pages = Vec::new();
    while let Ok(Some(page)) = tokio::time::timeout(Duration::from_millis(50), stream.next()).await
    {
        pages.push(read(&page.unwrap()));
    }
    pages
}

#[tokio::test]
async fn a_joining_listener_gets_the_headers_then_the_last_lead_of_audio() {
    let feed = feed_with(track(1, 10));
    let got = drain(feed.open(Uuid::new_v4(), None).unwrap()).await;
    let granules: Vec<_> = got
        .iter()
        .map(|page| page.granule.unwrap_or(0) / 44_100)
        .collect();
    // Three header pages, then 6..=10 s (newest is 10 s, LEAD is 4 s).
    assert_eq!(granules, [0, 0, 0, 6, 7, 8, 9, 10]);
}

#[tokio::test]
async fn a_listener_waiting_before_the_first_page_gets_the_whole_track() {
    let feed = Arc::new(SpotifyFeed::default());
    let mut waiting = Box::pin(feed.wait_open(Uuid::new_v4(), None, Duration::from_secs(60)));
    // The first page alone wakes the waiter, before the other headers exist.
    let mut pages = track(4, 2).into_iter();
    assert!(futures::poll!(&mut waiting).is_pending());
    feed.lock().accept(pages.next().unwrap());
    feed.bump();
    let stream = waiting.await.unwrap();
    for page in pages {
        feed.lock().accept(page);
        feed.bump();
    }
    assert_eq!(drain(stream).await, track(4, 2));
}

#[tokio::test]
async fn a_listener_joining_just_after_the_headers_gets_them_once() {
    // Before any audio page, and while the first one is within LEAD of the newest.
    for seconds in [0, 2] {
        let feed = feed_with(track(1, seconds));
        let stream = feed.open(Uuid::new_v4(), None).unwrap();
        assert_eq!(drain(stream).await, track(1, seconds));
    }
}

#[tokio::test]
async fn a_follower_gets_the_next_track_from_its_first_page_and_the_response_ends_with_it() {
    let feed = feed_with(track(1, 3));
    let follow = Uuid::new_v4();
    let listener = Uuid::new_v4();
    // The first request joins track 1 live.
    assert!(
        !drain(feed.open(listener, Some(follow)).unwrap())
            .await
            .is_empty()
    );
    assert_eq!(feed.lock().served.get(&follow), Some(&0));

    for page in track(2, 2) {
        feed.lock().accept(page);
    }
    // Track 1 ended when track 2 began, so its response is complete; the follower moves on.
    let read_pages = drain(feed.open(Uuid::new_v4(), Some(follow)).unwrap()).await;
    assert!(read_pages.first().unwrap().bos);
    assert!(read_pages.iter().all(|page| page.serial == 2));
    assert_eq!(read_pages.len(), 5);
}

#[tokio::test]
async fn a_finished_track_ends_its_response_and_followers_wait_for_the_next() {
    let mut pages = track(1, 2);
    pages.push(read(&page(1, 0x04, 3 * 44_100, b"end")));
    let feed = feed_with(pages);
    let follow = Uuid::new_v4();
    // Nothing live to join once the track ended.
    assert!(feed.open(Uuid::new_v4(), None).is_none());
    feed.lock().served.insert(follow, 0);
    assert!(feed.open(Uuid::new_v4(), Some(follow)).is_none());
    for page in track(9, 1) {
        feed.lock().accept(page);
    }
    assert!(feed.open(Uuid::new_v4(), Some(follow)).is_some());
}

#[test]
fn a_new_serial_without_bos_still_starts_a_track() {
    let feed = feed_with(track(1, 1));
    feed.lock().accept(read(&page(2, 0, 44_100, b"x")));
    let state = feed.lock();
    assert_eq!(state.current.as_ref().unwrap().serial, 2);
    assert!(state.previous.as_ref().unwrap().ended);
}

#[test]
fn titles_follow_the_track_a_listener_plays() {
    let feed = feed_with(track(1, 1));
    feed.lock().current.as_mut().unwrap().info = TrackInfo {
        title: "Song".into(),
        artists: "A, B".into(),
    };
    let listener = Uuid::new_v4();
    drop(feed.open(listener, None));
    assert_eq!(feed.title(listener), Some(Some("A, B - Song".into())));
    assert_eq!(feed.title(Uuid::new_v4()), None);
}

#[test]
fn track_details_join_several_artists() {
    let info = parse_info(b"spotify:track:x\0Roygbiv\0Boards of Canada\nSomeone\n\0");
    assert_eq!(
        info,
        TrackInfo {
            title: "Roygbiv".into(),
            artists: "Boards of Canada, Someone".into()
        }
    );
    assert_eq!(parse_info(b""), TrackInfo::default());
}

#[test]
fn pacing_runs_ahead_by_the_lead_and_lets_a_stall_catch_up() {
    let mut pacer = Pacer::default();
    let start = Instant::now();
    let pages = track(1, 10);
    let mut waits = Vec::new();
    for page in &pages {
        waits.push(pacer.advance(page, start));
    }
    // Ten seconds read at once: everything past the four-second lead must wait.
    assert_eq!(waits.last().copied(), Some(Duration::from_secs(5)));
    // After a long stall the clock has caught up with what was read, not beyond it.
    let later = start + Duration::from_secs(60);
    let next = read(&page(1, 0, 11 * 44_100, b"x"));
    assert_eq!(pacer.advance(&next, later), Duration::ZERO);
    assert_eq!(pacer.played, Duration::from_secs(9));
    // A seek starts a new serial at a later granule; it counts from there.
    let seek = read(&page(5, 0, 200 * 44_100, b"y"));
    pacer.advance(&seek, later);
    let after = read(&page(5, 0, 201 * 44_100, b"z"));
    pacer.advance(&after, later);
    assert_eq!(pacer.read, Duration::from_secs(11));
}

#[tokio::test]
async fn wait_open_returns_once_a_track_starts_and_gives_up_after_its_limit() {
    let feed = Arc::new(SpotifyFeed::default());
    assert!(
        feed.wait_open(Uuid::new_v4(), None, Duration::from_millis(20))
            .await
            .is_none()
    );
    let waiting = {
        let feed = feed.clone();
        tokio::spawn(async move {
            feed.wait_open(Uuid::new_v4(), None, Duration::from_secs(60))
                .await
                .is_some()
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    for page in track(4, 2) {
        feed.lock().accept(page);
        feed.bump();
    }
    assert!(waiting.await.unwrap());
}

#[test]
fn a_reader_that_unwinds_releases_its_fifo_but_not_a_newer_one() {
    let feed = Arc::new(SpotifyFeed::default());
    let fifo = PathBuf::from("/run/spotify/a");
    *feed.reading.lock().unwrap() = Some(fifo.clone());
    let claim = ReadingClaim {
        feed: feed.clone(),
        fifo: fifo.clone(),
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _claim = claim;
        std::panic::resume_unwind(Box::new("relay fault"));
    }))
    .unwrap_err();
    assert_eq!(*feed.reading.lock().unwrap(), None);

    let newer = PathBuf::from("/run/spotify/b");
    *feed.reading.lock().unwrap() = Some(newer.clone());
    feed.release(&fifo);
    assert_eq!(*feed.reading.lock().unwrap(), Some(newer));
}
