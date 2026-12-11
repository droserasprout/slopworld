//! Exercise the daemon's radio relay against real station sockets.

use super::{app, manager};
use axum::Router;
use reqwest::{Client, Response, StatusCode};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(5);

async fn serve(listener: TcpListener, router: Router) -> String {
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

async fn bind() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

/// Emit one ICY block, then wait in silence until the daemon closes this exact socket.
async fn station(title: &'static str) -> (String, JoinHandle<()>) {
    let listener = bind().await;
    let address = listener.local_addr().unwrap();
    let closed = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = BufReader::new(socket);
        let mut headers = String::new();
        loop {
            let start = headers.len();
            assert_ne!(socket.read_line(&mut headers).await.unwrap(), 0);
            if headers.get(start..) == Some("\r\n") {
                break;
            }
        }
        assert!(headers.to_ascii_lowercase().contains("icy-metadata: 1"));
        assert!(!headers.to_ascii_lowercase().contains("x-slop-token"));
        let mut response = b"HTTP/1.1 200 OK\r\nContent-Type: audio/aac\r\nicy-metaint: 4\r\nConnection: close\r\n\r\n".to_vec();
        response.extend_from_slice(b"\xffABC\x02");
        let mut metadata = format!("StreamTitle='{title}';").into_bytes();
        metadata.resize(32, 0);
        response.extend_from_slice(&metadata);
        response.extend_from_slice(b"DEF\0");
        socket.get_mut().write_all(&response).await.unwrap();
        assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
    });
    (format!("http://{address}"), closed)
}

struct LocalPlayback {
    url: String,
    title_url: String,
    body: Response,
}

async fn playback(client: &Client, daemon: &str, stream: &str) -> LocalPlayback {
    let id = uuid::Uuid::new_v4();
    let url = format!("{daemon}/media/radio?station=test&stream={stream}&listener={id}");
    let mut body = media_get(client, &url).await;
    assert_eq!(body.status(), StatusCode::OK);
    assert_eq!(body.headers()["content-type"], "audio/aac");
    assert_eq!(body.headers()["cache-control"], "no-store");
    let mut received = Vec::new();
    while received.len() < 8 {
        received.extend_from_slice(&body.chunk().await.unwrap().unwrap());
    }
    assert_eq!(&received, b"\xffABCDEF\0");
    LocalPlayback {
        url,
        title_url: format!("{daemon}/media/radio/title?listener={id}"),
        body,
    }
}

async fn media_get(client: &Client, url: &str) -> Response {
    client
        .get(url)
        .header(crate::shared::protocol::TOKEN_HEADER, "root-secret")
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn radio_relay_streams_independently_and_cancels_silent_station() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command
            .env("SLOPD_CONFIG_ROOT", root)
            .env("SLOPD_RUNTIME", "sidecar");
    }) else {
        return;
    };
    let (one, closed_one) = station("One").await;
    let (two, closed_two) = station("Two").await;
    let directory = root.join("jukebox");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("test.toml"), format!(
        "[[stream]]\nrate=64\nkey='low'\nurl='{one}'\n[[stream]]\nrate=128\nkey='high'\nurl='{two}'\n"
    )).unwrap();
    let manager = manager();
    let player = &manager.application.music;
    let shared = player.state().await;
    let daemon = serve(bind().await, app(&manager)).await;
    let client = Client::builder().no_proxy().build().unwrap();
    timeout(WAIT, async {
        let one = playback(&client, &daemon, "low").await;
        let two = playback(&client, &daemon, "high").await;
        assert_eq!(media_get(&client, &one.url).await.status(), 409);
        let title = media_get(&client, &one.title_url)
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(title, serde_json::json!({"title": "One"}));
        drop(one.body);
        closed_one.await.unwrap();
        assert_eq!(media_get(&client, &one.title_url).await.status(), 404);
        let title = media_get(&client, &two.title_url)
            .await
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(title, serde_json::json!({"title": "Two"}));
        assert!(!closed_two.is_finished());
        let mut config = crate::config::Config::clone(&*manager.config().await);
        config.daemon.token = "new-token".into();
        manager
            .config_authority
            .publish_config(crate::config::transactions::ConfigChange {
                new: config,
                root_token_changed: true,
            })
            .await;
        closed_two.await.unwrap();
        assert_eq!(shared, player.state().await);
    })
    .await
    .expect(
        "idle station socket should close promptly when the listener leaves or daemon shuts down",
    );
}

/// The Fetch Metadata of the client's own `fetch` calls.
fn client_fetch() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("sec-fetch-site", "same-origin".parse().unwrap());
    headers.insert("sec-fetch-dest", "empty".parse().unwrap());
    headers.insert("sec-fetch-mode", "cors".parse().unwrap());
    headers
}

#[tokio::test]
async fn radio_relay_accepts_browser_range_probes_and_closes_on_cookie_revocation() {
    let Some(root) = crate::test_support::isolated_with_env(|command, root| {
        command
            .env("SLOPD_CONFIG_ROOT", root)
            .env("SLOPD_RUNTIME", "sidecar");
    }) else {
        return;
    };
    let (upstream, closed) = station("Paired").await;
    let directory = root.join("jukebox");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("test.toml"),
        format!("[[stream]]\nrate=128\nkey='main'\nurl='{upstream}'\n"),
    )
    .unwrap();
    let manager = manager();
    let owner = crate::application::Application::from_runtime(&manager);
    let generation = owner.config_authority.root_generation();
    let browsers = &owner.services.browser_sessions;
    let code = browsers.mint(generation).unwrap();
    let daemon = serve(bind().await, app(&manager)).await;
    let client = Client::builder().no_proxy().build().unwrap();
    timeout(WAIT, async {
        let paired = client
            .post(format!("{daemon}/pair/exchange"))
            .header("origin", &daemon)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(format!("code={code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(paired.status(), StatusCode::OK);
        let cookie = paired.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let id = uuid::Uuid::new_v4();
        let url = format!("{daemon}/media/radio?station=test&stream=main&listener={id}");
        let title = format!("{daemon}/media/radio/title?listener={id}");
        for endpoint in [&url, &title] {
            let reply = client.get(endpoint).send().await.unwrap();
            assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
        }
        let mut response = client
            .get(url)
            .header("cookie", cookie)
            .header("sec-fetch-site", "same-origin")
            .header("sec-fetch-dest", "audio")
            .header("range", "bytes=0-")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "audio/aac");
        assert_eq!(response.headers()["accept-ranges"], "none");
        assert!(!response.headers().contains_key("content-range"));
        assert!(!response.headers().contains_key("content-length"));
        let mut received = Vec::new();
        while received.len() < 8 {
            received.extend_from_slice(&response.chunk().await.unwrap().unwrap());
        }
        assert_eq!(&received, b"\xffABCDEF\0");
        let metadata = client
            .get(&title)
            .header("cookie", cookie)
            .headers(client_fetch())
            .send()
            .await
            .unwrap();
        assert_eq!(metadata.status(), StatusCode::OK);
        assert_eq!(metadata.headers()["cache-control"], "no-store");
        assert_eq!(
            metadata.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!({"title": "Paired"})
        );

        let sessions = browsers.list(generation).unwrap();
        assert_eq!(
            browsers.revoke(generation, &sessions[0].id),
            crate::application::browser_sessions::Revocation::Revoked
        );
        // Keep the HTTP body open while waiting for the upstream disconnect.
        closed.await.unwrap();
        assert!(response.chunk().await.unwrap().is_none());
        assert_eq!(
            client
                .get(title)
                .header("cookie", cookie)
                .headers(client_fetch())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED,
        );
    })
    .await
    .expect("cookie revocation should close the active station socket promptly");
}
