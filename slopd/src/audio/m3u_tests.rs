use super::*;

const BASE: &str = "https://slopworld.space/ost/ost.m3u";

#[test]
fn entries_resolve_against_the_playlist_and_keep_extinf_titles() {
    let text = "#EXTM3U\n\
        #EXTINF:-1,terry fail - pace\n\
        pace-20261012.ogg\n\
        \n\
        # a comment\n\
        https://cdn.example/dive%20mix.ogg\n\
        #EXTINF:123,  \n\
        ../hime.ogg\n";
    assert_eq!(
        parse(BASE, text).unwrap(),
        vec![
            RemoteEntry {
                url: "https://slopworld.space/ost/pace-20261012.ogg".into(),
                title: "terry fail - pace".into(),
            },
            RemoteEntry {
                url: "https://cdn.example/dive%20mix.ogg".into(),
                title: "dive mix".into(),
            },
            RemoteEntry {
                url: "https://slopworld.space/hime.ogg".into(),
                title: "hime".into(),
            },
        ]
    );
}

#[test]
fn remote_playlists_never_name_local_files() {
    for entry in ["file:///etc/passwd", "ftp://host/a.ogg"] {
        parse(BASE, entry).unwrap_err();
    }
}

#[test]
fn a_byte_order_mark_is_not_an_entry() {
    let entries = parse(BASE, "\u{feff}#EXTM3U\none.mp3\n").unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].title, "one");
}

#[test]
fn empty_playlists_are_refused() {
    parse(BASE, "#EXTM3U\n# nothing\n").unwrap_err();
}

#[test]
fn hls_playlists_are_refused_by_name() {
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=128000\nchunklist.m3u8\n";
    let media = "\u{feff}#EXTM3U\r\n#EXT-X-TARGETDURATION:10\r\n#EXTINF:10,\r\nseg1.aac\r\n";
    for text in [master, media] {
        let error = parse("https://host/live.m3u8", text).unwrap_err();
        assert!(error.to_string().contains("HLS"), "{error}");
    }
}

#[test]
fn playlist_urls_are_recognized_by_path() {
    assert!(is_playlist_url(BASE));
    assert!(is_playlist_url("https://host/list.M3U8?token=1"));
    assert!(!is_playlist_url("https://host/stream.ogg"));
    assert!(!is_playlist_url("https://host/stream?format=.m3u"));
    assert!(!is_playlist_url("not a url.m3u"));
}
