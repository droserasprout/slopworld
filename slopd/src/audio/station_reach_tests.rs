use super::*;
use crate::audio::station_http::StationHttp;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn only_globally_routable_unicast_addresses_are_public() {
    for local in [
        "0.0.0.0",
        "0.1.2.3",
        "127.0.0.1",
        "127.9.9.9",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.10",
        "169.254.169.254",
        "100.64.0.1",
        "100.71.104.112",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:192.168.0.1",
        "::10.0.0.1",
        "64:ff9b::a9fe:a9fe",
        "64:ff9b:1::a00:1",
        "::ffff:0:7f00:1",
        "::ffff:0:c0a8:101",
        "2002:7f00:1::",
        "2002:c0a8:101::1",
        "192.0.0.1",
        "198.18.0.1",
        "198.19.255.254",
    ] {
        assert!(!is_public(ip(local)), "{local} must not be public");
    }
    for public in [
        "74.207.194.78",
        "104.21.29.212",
        "100.128.0.1",
        "172.32.0.1",
        "2606:4700:3034::6815:1dd4",
        "2a01:4f8:141:509f::",
        "::ffff:45.79.131.14",
        "64:ff9b::2d4f:830e",
        "2002:2d4f:830e::1",
        "::ffff:0:2d4f:830e",
        "192.0.0.9",
        "198.20.0.1",
    ] {
        assert!(is_public(ip(public)), "{public} must be public");
    }
}

/// ureq resolves the proxy with its own URI. A target on the proxy's host that only
/// defaults to the proxy's port, or uses another scheme, is filtered like any other.
#[test]
fn only_the_proxy_uri_itself_skips_the_address_filter() {
    let config = ureq::Agent::config_builder()
        .proxy(Some(ureq::Proxy::new("http://localhost:3128").unwrap()))
        .build();
    let proxy: Uri = "http://localhost:3128".parse().unwrap();
    assert!(is_configured_proxy(&proxy, &config));
    for target in [
        "http://localhost/admin",
        "https://localhost:3128/",
        "http://localhost:80/",
        "http://127.0.0.1:3128/",
    ] {
        let uri: Uri = target.parse().unwrap();
        assert!(!is_configured_proxy(&uri, &config), "{target}");
    }
}

#[test]
fn only_a_catalog_url_that_names_a_local_host_reaches_local_addresses() {
    for local in [
        "http://127.0.0.1:8000/stream",
        "http://[::1]/a.m3u",
        "http://192.168.1.5:8000/",
        "http://100.71.104.112/",
        "http://localhost:8000/",
        "http://LOCALHOST./",
        "http://radio.localhost/",
        "http://nas:8000/live",
        "http://nas.local/live",
        "http://pi.lan/live",
        "http://box.home.arpa/",
        "http://icecast.internal/",
    ] {
        assert_eq!(Reach::of_station(local), Reach::Local, "{local}");
    }
    // The built-in OST and the stations the shipped docs and real catalogs use are public.
    for public in [
        "https://slopworld.space/ost/ost.m3u",
        "https://stream.radioparadise.com/mp3-192",
        "https://stream-relay-geo.ntslive.net/stream",
        "https://s-00.wefunkradio.com:8443/wefunk64.mp3",
        "http://8.8.8.8/",
        "not a url",
    ] {
        assert_eq!(Reach::of_station(public), Reach::Public, "{public}");
    }
}

#[test]
fn a_public_station_keeps_only_public_addresses_and_refuses_when_none_remain() {
    let resolver = ReachResolver::new(Reach::Public);
    let uri: Uri = "http://station.example/".parse().unwrap();
    let mut mixed = resolver.empty();
    for address in ["127.0.0.1:80", "74.207.194.78:80", "[fd00::1]:80"] {
        mixed.push(address.parse::<SocketAddr>().unwrap());
    }
    let kept = resolver.filter(&uri, &mixed).unwrap();
    assert_eq!(
        kept.iter().copied().collect::<Vec<_>>(),
        vec!["74.207.194.78:80".parse::<SocketAddr>().unwrap()]
    );

    let mut rebound = resolver.empty();
    rebound.push("169.254.169.254:80".parse().unwrap());
    let error = resolver.filter(&uri, &rebound).unwrap_err();
    assert!(
        matches!(&error, ureq::Error::Io(inner) if inner.kind() == io::ErrorKind::PermissionDenied),
        "{error}"
    );
}

/// A public playlist names an entry on this host; opening it must never connect.
#[test]
fn a_public_playlist_entry_on_a_local_address_is_refused_before_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    const PLAYLIST: &str = "https://slopworld.space/ost/ost.m3u";
    let entries = crate::audio::m3u::parse(
        PLAYLIST,
        &format!("http://127.0.0.1:{port}/x.ogg\nhttp://localhost:{port}/y.ogg\n"),
    )
    .unwrap();
    let reach = Reach::of_station(PLAYLIST);
    assert_eq!(reach, Reach::Public);

    // The relay and recognition open an entry with the catalog URL's reach.
    for entry in &entries {
        let http = StationHttp::new(
            reach,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(1),
        );
        let Err(error) = http.open(&entry.url, |_| {}) else {
            panic!("{} must be refused", entry.url);
        };
        assert!(error.to_string().contains("refusing"), "{error}");
    }
    // The shared player's playlist carries the same reach to every entry it opens.
    let mut playlist = crate::audio::station::Playlist::remote(entries, reach);
    let title = crate::audio::station::TitleSink::new(None, 0);
    assert!(playlist.open_next(None, &title).is_none());
    assert_eq!(
        listener.accept().map_err(|error| error.kind()).err(),
        Some(io::ErrorKind::WouldBlock),
        "the daemon connected to a local address for a public station"
    );
}
