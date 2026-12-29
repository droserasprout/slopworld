use super::commands::handle_audio;
async fn scope_event(cap: &Cap, event: Arc<EventMessage>) -> Option<Arc<EventMessage>> {
    let manager = crate::application::test_application(crate::config::Config::default());
    super::outbound::scope_live_event(&manager.sessions, cap, event).await
}
use super::*;
use crate::session::{
    ScreenView, SessionLaunchView, SessionRuntimeView, SessionView, SessionWorkerView, State,
};
use crate::shared::wire::{AudioRequest, AudioSelection, audio_request::Change as AudioChange};

use std::time::Duration;

#[tokio::test]
async fn socket_prompts_require_target_access_and_global_commands_require_root() {
    use crate::config::{Config, LibraryItemCfg, LibraryItemKind, ProjectCfg, SessionCfg};
    use crate::shared::wire::{self, client_message::Payload as C};
    for (cap, prompt_allowed, root) in [
        (Cap::scoped("other"), false, false),
        (Cap::scoped("target"), true, false),
        (Cap::Root, true, true),
    ] {
        let manager = crate::application::test_application(Config {
            projects: vec![ProjectCfg::at("repo", "/tmp")],
            sessions: vec![SessionCfg::named("target").in_project("repo")],
            library: vec![
                LibraryItemCfg::named("context")
                    .with_kind(LibraryItemKind::Prompt)
                    .with_text("context for {{ agent }}"),
            ],
            ..Default::default()
        });
        let mut input = manager.sessions.terminal_input_fixture("target", 7).await;
        let initial = manager.sessions.views().await.pop().unwrap().runtime;
        // Keep an authorized redraw pending until its request has been observed.
        let terminal = manager
            .sessions
            .terminal_input_guard("target")
            .await
            .unwrap();
        let previous_audio = serde_json::to_value(manager.services.music.state().await).unwrap();
        drive_socket_commands(
            &manager,
            cap,
            [
                C::PastePrompt(wire::PastePromptReq {
                    name: Some("target".into()),
                    prompt: Some("context".into()),
                }),
                C::Redraw(wire::RedrawReq {
                    cols: Some(93),
                    rows: Some(31),
                }),
                C::Audio(wire::AudioRequest {
                    hidden_sources: Default::default(),
                    volume: Some(0.23),
                    ..Default::default()
                }),
            ],
        )
        .await;
        if prompt_allowed {
            assert!(
                matches!(input.try_recv().unwrap().command, crate::session::Input::Paste { bytes } if bytes == b"context for target")
            );
        }
        assert!(input.try_recv().is_err());
        assert_eq!(manager.sessions.redraw_running_for_test(), root);
        let audio = serde_json::to_value(manager.services.music.state().await).unwrap();
        if root {
            assert!((audio["volume"].as_f64().unwrap() - 0.23).abs() < 0.0001);
        } else {
            assert_eq!(audio, previous_audio);
        }
        drop(terminal);
        tokio::time::timeout(Duration::from_secs(20), async {
            while manager.sessions.redraw_running_for_test() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let view = manager.sessions.views().await.pop().unwrap();
        assert_eq!(
            (view.runtime.cols, view.runtime.rows),
            if root {
                (93, 31)
            } else {
                (initial.cols, initial.rows)
            }
        );
    }
}

async fn drive_socket_commands(
    manager: &App,
    cap: Cap,
    commands: impl IntoIterator<Item = crate::shared::wire::client_message::Payload>,
) {
    use futures::SinkExt;
    use prost::Message as _;
    let (socket, mut client, server) = raw_socket_pair().await;
    let (tx, rx) = socket.split();
    let mut intake = CommandIntake {
        tx: WsTx::new(
            tx,
            manager,
            &cap,
            manager.config_authority.root_generation(),
        ),
        rx,
        subs: WsSubs::default(),
        auth_changes: manager.config_authority.auth_changes(),
        scrolls: ScrollReplies::new(),
        watcher: super::watch::FileWatcher::default(),
    };
    let app = manager.clone();
    let driving = tokio::spawn(async move {
        let (_closed, mut closing) = tokio::sync::watch::channel(false);
        intake.run(&app, &cap, &mut closing).await
    });
    for payload in commands {
        client
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                crate::shared::wire::ClientMessage {
                    payload: Some(payload),
                }
                .encode_to_vec(),
            ))
            .await
            .unwrap();
    }
    client.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap()
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn socket_audio_does_not_take_the_exclusive_session_boundary() {
    use crate::shared::wire::{self, client_message::Payload as C};
    let manager = crate::application::test_application(crate::config::Config::default());
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (held, holding) = tokio::sync::oneshot::channel();
    let sessions = manager.sessions.clone();
    let reader = tokio::spawn(async move {
        sessions
            .session_read_operation(async {
                held.send(()).unwrap();
                released.await.unwrap();
            })
            .await;
    });
    holding.await.unwrap();
    drive_socket_commands(
        &manager,
        Cap::Root,
        [C::Audio(wire::AudioRequest {
            volume: Some(0.4),
            ..Default::default()
        })],
    )
    .await;
    assert!(!reader.is_finished());
    release.send(()).unwrap();
    reader.await.unwrap();
}

#[tokio::test]
async fn rejected_spotify_selection_replies_without_waiting_for_a_state_change() {
    // Reject advances the process-wide playback generation. Isolate it from the
    // decoder tests, which deliberately keep a generation alive across assertions.
    // No time bound on the child: a loaded host can take seconds to start the test binary.
    if crate::test_support::isolated().is_none() {
        return;
    }
    let manager = crate::application::test_application_with_socket(
        crate::config::Config::default(),
        format!("slop-audio-reply-{}", uuid::Uuid::new_v4()),
    );
    // Invalid source combinations fail before any external player is launched.
    // Each attempt still needs a reply, because a rejection broadcasts nothing.
    for _ in 0..2 {
        let reply = handle_audio(
            AudioRequest {
                change: Some(AudioChange::Selection(AudioSelection {
                    ncspot: true,
                    station: Some("radio".into()),
                    ..Default::default()
                })),
                ..Default::default()
            }
            .into(),
            &manager,
            &Cap::Root,
        )
        .await
        .unwrap();
        assert!(
            reply
                .error
                .unwrap()
                .contains("Select ncspot or another audio source, not both.")
        );
        assert!(reply.session.is_none());
    }
}

/// Event filtering reads the name and host flag. The rest is filler that
/// keeps a `SessionView` compiling without pulling in a whole live manager.
fn view(name: &str) -> SessionView {
    SessionView {
        worktree: String::new(),
        worktree_name: String::new(),
        id: String::new(),
        name: name.to_string(),
        label: String::new(),
        project: String::new(),
        dir: String::new(),
        launch: SessionLaunchView {
            permissions: Default::default(),
            command: String::new(),
            command_preset: String::new(),
            cmd: None,
            args: None,
            sandbox: Vec::new(),
            persistent_tmp: false,
            agent: String::new(),
            network: Default::default(),
            dns: Default::default(),
            limits: Default::default(),
            mounts: Vec::new(),
            autostart: false,
            auto_resume: false,
            resume_supported: false,
            initial_prompt: String::new(),
            state_id: String::new(),
            profile: None,
        },
        worker: SessionWorkerView {
            parent_bound: false,
            enabled: false,
            parent: String::new(),
            task_id: String::new(),
            durable: false,
        },
        ephemeral: false,
        host: false,
        runtime: SessionRuntimeView {
            auto_resume_pending: false,
            state: State::Idle,
            alive: true,
            cols: 80,
            rows: 24,
            process_running: false,
            last_change: 0,
            state_since: 0,
            title: String::new(),
            bell: false,
            run_id: 0,
            seq: 0,
        },
    }
}

#[test]
fn session_groups_match_wire_schema() {
    let mut session = view("agent");
    session.launch.command = "custom".into();
    session.launch.command_preset = "shell".into();
    session.launch.cmd = Some("echo hello".into());
    session.launch.agent = "sh".into();
    session.launch.sandbox = vec!["git".into()];
    session.launch.persistent_tmp = true;
    session.launch.autostart = true;
    session.launch.auto_resume = true;
    session.worker.enabled = true;
    session.worker.parent = "parent".into();
    session.worker.task_id = "task-7".into();
    session.worker.durable = true;
    session.runtime = SessionRuntimeView {
        auto_resume_pending: true,
        state: State::Working,
        alive: true,
        cols: 120,
        rows: 40,
        process_running: true,
        last_change: 123,
        state_since: 100,
        title: "editor".into(),
        bell: true,
        run_id: 7,
        seq: 19,
    };
    let expected = serde_json::json!({
        "auto_resume_pending": true,
        "state": "working",
        "alive": true,
        "cols": 120,
        "rows": 40,
        "process_running": true,
        "last_change": 123,
        "state_since": 100,
        "title": "editor",
        "bell": true,
        "run_id": 7,
        "seq": 19,
    });
    let json = serde_json::to_value(&session).unwrap();
    assert!(json.get("command").is_none());

    for (field, value) in expected.as_object().unwrap() {
        let actual = if let Some(field) = field.strip_prefix("reader_") {
            &json["reader"][field]
        } else {
            &json["runtime"][field]
        };
        assert_eq!(actual, value, "JSON field {field}");
        assert!(json.get(field).is_none(), "unexpected flat field {field}");
    }
    assert_eq!(json["worker"]["enabled"], true);
    assert_eq!(json["launch"]["command"], "custom");
    assert_eq!(json["worker"]["parent"], "parent");
    assert_eq!(json["worker"]["task_id"], "task-7");
    assert_eq!(json["worker"]["durable"], true);

    let event = Event::Sessions {
        sessions: vec![session],
    }
    .to_protobuf()
    .unwrap();
    let Some(crate::shared::wire::event::Payload::Sessions(reply)) = event.payload else {
        panic!("expected sessions payload");
    };
    let wire = &reply.sessions[0];
    let launch = wire.launch.as_ref().unwrap();
    let worker = wire.worker.as_ref().unwrap();
    assert_eq!(launch.command, "custom");
    assert_eq!(launch.command_preset, "shell");
    assert_eq!(launch.cmd.as_deref(), Some("echo hello"));
    assert_eq!(launch.agent, "sh");
    assert_eq!(launch.sandbox, ["git"]);
    assert!(launch.persistent_tmp && launch.autostart && launch.auto_resume);
    assert!(worker.enabled && worker.durable);
    assert_eq!(worker.parent, "parent");
    assert_eq!(worker.task_id, "task-7");
    let wire_json = serde_json::to_value(wire).unwrap();
    for (field, value) in expected.as_object().unwrap() {
        let actual = if let Some(field) = field.strip_prefix("reader_") {
            &wire_json["reader"][field]
        } else {
            &wire_json["runtime"][field]
        };
        assert_eq!(actual, value, "Protobuf field {field}");
    }
}

fn message(event: Event) -> Arc<EventMessage> {
    EventMessage::new(event)
}

fn names(ev: &EventMessage) -> Vec<String> {
    match ev.event() {
        Event::Sessions { sessions } => sessions.iter().map(|s| s.name.clone()).collect(),
        other => panic!("expected a sessions event, got {other:?}"),
    }
}

/// Root is the client: every event reaches it, and a session list is handed on whole.
#[tokio::test]
async fn root_sees_every_event_unfiltered() {
    let sessions = message(Event::Sessions {
        sessions: vec![view("a"), view("b")],
    });
    assert_eq!(
        names(
            &scope_event(&Cap::Root, sessions)
                .await
                .expect("root keeps the event")
        ),
        vec!["a".to_string(), "b".to_string()]
    );

    // Categories a scoped grant never sees still reach root untouched.
    for ev in [
        message(Event::Projects {
            projects: Vec::new(),
            checkouts: Vec::new(),
            revision: 0,
        }),
        message(Event::Usage {
            usage: Default::default(),
        }),
        message(Event::Jukebox {
            jukebox: Default::default(),
        }),
    ] {
        assert!(scope_event(&Cap::Root, ev).await.is_some());
    }
}

/// A scoped grant's session list is cut down to the names it may see. The rest never
/// reach the socket, so the holder does not even learn they exist.
#[tokio::test]
async fn a_scoped_grant_sees_only_the_sessions_it_names() {
    let cap = Cap::scoped("a");
    let mut host = view("host");
    host.host = true;
    let ev = message(Event::Sessions {
        sessions: vec![view("a"), view("b"), view("c"), view("d"), host],
    });
    assert_eq!(
        names(
            &scope_event(&cap, ev)
                .await
                .expect("a filtered list is still an event")
        ),
        vec!["a".to_string()]
    );
}

/// A title delta reaches a scoped socket only for rows its list shows, and not at all when
/// none of them moved.
#[tokio::test]
async fn a_scoped_grant_sees_only_the_titles_of_sessions_it_names() {
    let title = |name: &str, host: bool| crate::session::SessionTitle {
        name: name.into(),
        run_id: 1,
        title: "⠙".into(),
        host,
    };
    let cap = Cap::scoped("a");
    let ev = message(Event::SessionTitles {
        titles: vec![title("a", false), title("b", false), title("host", true)],
    });
    let scoped_event = scope_event(&cap, ev).await.expect("a visible title moved");
    let Event::SessionTitles { titles } = scoped_event.event() else {
        panic!("expected a title delta");
    };
    assert_eq!(titles, &[title("a", false)]);

    let unseen = message(Event::SessionTitles {
        titles: vec![title("b", false)],
    });
    assert!(scope_event(&cap, unseen).await.is_none());
    let all = message(Event::SessionTitles {
        titles: vec![title("b", false)],
    });
    assert!(scope_event(&Cap::Root, all).await.is_some());
}

/// A grant that names nothing present gets an empty list rather than nothing at all - the
/// socket still hears that a sessions update happened.
#[tokio::test]
async fn a_scoped_grant_with_no_matches_gets_an_empty_list() {
    let cap = Cap::scoped("x");
    let ev = message(Event::Sessions {
        sessions: vec![view("a"), view("b")],
    });
    assert!(names(&scope_event(&cap, ev).await.expect("still an event")).is_empty());
}

/// The grant subscribes to a session's screen and must keep receiving it. Screens are the
/// one non-session category a scoped socket is allowed to see.
#[tokio::test]
async fn screens_require_a_live_grant_for_the_named_session() {
    let mut grants = crate::credentials::CredentialStore::default();
    let token = grants.mint_launch("a", "identity").unwrap();
    let cap = grants.resolve(Some(&token), "root").unwrap();
    let screen = ScreenView {
        name: "a".to_string(),
        seq: 1,
        cols: 80,
        rows: 24,
        ..Default::default()
    };
    let event = message(Event::Screen { screen });
    assert!(scope_event(&cap, event.clone()).await.is_some());
    assert!(
        scope_event(&Cap::scoped("other"), event.clone())
            .await
            .is_none()
    );
    grants.revoke_session("a").unwrap();
    assert!(scope_event(&cap, event).await.is_none());
}

/// Everything that is neither a session nor a screen - projects, library, usage, audio,
/// the jukebox catalog - is host-wide state a scoped grant has no business seeing.
#[tokio::test]
async fn a_scoped_grant_is_denied_host_wide_categories() {
    let cap = Cap::scoped("a");
    let denied = [
        message(Event::Clipboard {
            name: "a".into(),
            run_id: 7,
            text: "copy".into(),
        }),
        message(Event::Projects {
            projects: Vec::new(),
            checkouts: Vec::new(),
            revision: 0,
        }),
        message(Event::Library {
            library: Vec::new(),
        }),
        message(Event::Usage {
            usage: Default::default(),
        }),
        message(Event::Audio {
            audio: Default::default(),
        }),
        message(Event::Jukebox {
            jukebox: Default::default(),
        }),
    ];
    for ev in denied {
        assert!(scope_event(&cap, ev).await.is_none());
    }
}

type ClientSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct SocketPair {
    tx: WsTx,
    client: ClientSocket,
    server: JoinHandle<()>,
}

impl Drop for SocketPair {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn raw_socket_pair() -> (WebSocket, ClientSocket, JoinHandle<()>) {
    let (ready, socket) = tokio::sync::oneshot::channel();
    let ready = Arc::new(Mutex::new(Some(ready)));
    let app = axum::Router::new().route(
        "/",
        axum::routing::get(move |upgrade: WebSocketUpgrade| {
            let ready = ready.clone();
            async move {
                upgrade.on_upgrade(move |socket| async move {
                    ready
                        .lock()
                        .await
                        .take()
                        .unwrap()
                        .send(socket)
                        .ok()
                        .unwrap();
                })
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let (client, _) = tokio_tungstenite::connect_async(format!("ws://{address}/"))
        .await
        .unwrap();
    (socket.await.unwrap(), client, server)
}

async fn socket_pair() -> SocketPair {
    socket_pair_for(&crate::application::test_application(
        crate::config::Config::default(),
    ))
    .await
}

async fn socket_pair_for(manager: &App) -> SocketPair {
    let (socket, client, server) = raw_socket_pair().await;
    let (tx, _) = socket.split();
    SocketPair {
        tx: WsTx::new(
            tx,
            manager,
            &Cap::Root,
            manager.config_authority.root_generation(),
        ),
        client,
        server,
    }
}

#[tokio::test]
async fn undeliverable_audio_rejection_ends_command_intake() {
    use futures::SinkExt;
    let manager = crate::application::test_application(crate::config::Config::default());
    let socket = socket_pair_for(&manager).await;
    socket.tx.lock().await.close().await.unwrap();
    let request = AudioRequest {
        change: Some(AudioChange::Transport("rewind".into())),
        ..Default::default()
    }
    .into();
    assert!(
        !handle_client_msg(
            ClientMsg::Audio(request),
            &manager,
            &Cap::Root,
            &socket.tx,
            &WsSubs::default()
        )
        .await
    );
}

async fn receive(client: &mut ClientSocket) -> crate::shared::wire::event::Payload {
    use prost::Message as _;
    let frame = tokio::time::timeout(Duration::from_secs(20), client.next())
        .await
        .expect("socket response timed out")
        .unwrap()
        .unwrap();
    let tokio_tungstenite::tungstenite::Message::Binary(bytes) = frame else {
        panic!("expected binary event")
    };
    crate::shared::wire::Event::decode(bytes.as_slice())
        .unwrap()
        .payload
        .unwrap()
}

fn screen(name: &str, seq: u64) -> ScreenView {
    ScreenView {
        name: name.into(),
        seq,
        cols: 80,
        rows: 24,
        lines: [format!("frame {seq}").into()].into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn initial_snapshots_send_binary_host_state_only_to_root() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![
            crate::config::SessionCfg::named("a"),
            crate::config::SessionCfg::named("b"),
        ],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let mut socket = socket_pair().await;
    assert!(send_initial_snapshot(&socket.tx, &manager, &Cap::Root).await);
    assert!(matches!(
        receive(&mut socket.client).await,
        P::Capabilities(_)
    ));
    let P::Sessions(list) = receive(&mut socket.client).await else {
        panic!("sessions")
    };
    assert_eq!(
        list.sessions
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    assert!(matches!(receive(&mut socket.client).await, P::Usage(_)));
    assert!(matches!(receive(&mut socket.client).await, P::Projects(_)));
    assert!(matches!(receive(&mut socket.client).await, P::Library(_)));
    // The catalog must precede playback: restoring the selection clears old metadata.
    assert!(matches!(receive(&mut socket.client).await, P::Jukebox(_)));
    assert!(matches!(receive(&mut socket.client).await, P::Audio(_)));
    assert!(matches!(receive(&mut socket.client).await, P::Attention(a) if a.pending.is_empty()));
    assert!(send_initial_snapshot(&socket.tx, &manager, &Cap::scoped("a")).await);
    // A subsequent marker proves no host-wide events were queued after the scoped list.
    send(
        &socket.tx,
        &Cap::Root,
        &message(Event::Screen {
            screen: screen("marker", 9),
        }),
    )
    .await
    .unwrap();
    let P::Sessions(list) = receive(&mut socket.client).await else {
        panic!("scoped sessions")
    };
    assert_eq!(
        list.sessions
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        vec!["a"]
    );
    assert!(matches!(receive(&mut socket.client).await, P::Screen(s) if s.name == "marker"));
}

#[tokio::test]
async fn subscriptions_filter_frames_and_flush_latest_frames_before_control_events() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair().await;
    let subs: WsSubs = Default::default();
    let cap = Cap::scoped("a");
    for name in ["a", "b", "secret", "a"] {
        assert!(
            Box::pin(handle_client_msg(
                ClientMsg::Sub {
                    name: name.into(),
                    row_delta: false
                },
                &manager,
                &cap,
                &socket.tx,
                &subs
            ))
            .await
        );
    }
    assert_eq!(subs.lock().await.len(), 1);
    let (events, rx) = broadcast::channel(32);
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), cap.clone());
    for (name, seq) in [
        ("secret", 99),
        ("a", 1),
        ("a", 2),
        ("b", 3),
        ("a", 4),
        ("b", 5),
    ] {
        events
            .send(message(Event::Screen {
                screen: screen(name, seq),
            }))
            .ok()
            .unwrap();
    }
    events
        .send(message(Event::Usage {
            usage: Default::default(),
        }))
        .ok()
        .unwrap();
    events
        .send(message(Event::Sessions {
            sessions: vec![view("a"), view("secret")],
        }))
        .ok()
        .unwrap();
    let mut latest = HashMap::new();
    loop {
        match receive(&mut socket.client).await {
            P::Screen(s) => {
                assert!(s.name == "a" || s.name == "b");
                if let Some(previous) = latest.insert(s.name, s.seq) {
                    assert!(s.seq > previous);
                }
            }
            P::Sessions(s) => {
                assert_eq!(s.sessions.len(), 1);
                assert_eq!(s.sessions[0].name, "a");
                break;
            }
            other => panic!("scoped socket received {other:?}"),
        }
    }
    assert_eq!(latest.get("a"), Some(&4));
    assert_eq!(latest.get("b"), None);
    assert!(
        Box::pin(handle_client_msg(
            ClientMsg::Unsub { name: "a".into() },
            &manager,
            &cap,
            &socket.tx,
            &subs
        ))
        .await
    );
    assert!(!subs.lock().await.contains_key("a"));
    events
        .send(message(Event::Screen {
            screen: screen("a", 6),
        }))
        .ok()
        .unwrap();
    events
        .send(message(Event::Sessions { sessions: vec![] }))
        .ok()
        .unwrap();
    assert!(matches!(receive(&mut socket.client).await, P::Sessions(_)));
    drop(events);
    tokio::time::timeout(Duration::from_secs(20), pump)
        .await
        .unwrap()
        .unwrap();
    subs.lock().await.clear();
}

#[tokio::test]
async fn a_paced_socket_holds_frames_until_acknowledged_and_sends_only_the_latest() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair().await;
    let subs: WsSubs = Default::default();
    let cap = Cap::scoped("a");
    for cm in [
        ClientMsg::Sub {
            name: "a".into(),
            row_delta: false,
        },
        ClientMsg::Ack { messages: 0 },
    ] {
        assert!(Box::pin(handle_client_msg(cm, &manager, &cap, &socket.tx, &subs)).await);
    }
    // One unacknowledged message fills the window, as a slow link would.
    socket.tx.window.sent(flow::WINDOW_BYTES);
    let (events, rx) = broadcast::channel(32);
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), cap.clone());
    for seq in 1..=5 {
        events
            .send(message(Event::Screen {
                screen: screen("a", seq),
            }))
            .ok()
            .unwrap();
    }
    tokio::time::timeout(Duration::from_millis(100), socket.client.next())
        .await
        .expect_err("a full window must hold frames");

    let ack = ClientMsg::Ack { messages: 1 };
    assert!(Box::pin(handle_client_msg(ack, &manager, &cap, &socket.tx, &subs)).await);
    match receive(&mut socket.client).await {
        P::Screen(s) => assert_eq!(s.seq, 5, "held frames coalesce to the latest"),
        other => panic!("expected a screen, got {other:?}"),
    }
    tokio::time::timeout(Duration::from_millis(50), socket.client.next())
        .await
        .expect_err("superseded frames are never sent");
    drop(events);
    tokio::time::timeout(Duration::from_secs(20), pump)
        .await
        .unwrap()
        .unwrap();
    subs.lock().await.clear();
}

#[tokio::test]
async fn scroll_replies_keep_request_order_and_skip_missing_or_cancelled_captures() {
    use crate::shared::wire::event::Payload as P;
    let mut socket = socket_pair().await;
    let (release, ready) = tokio::sync::oneshot::channel();
    let first = tokio::spawn(async move {
        ready.await.unwrap();
        Some(screen("a", 1))
    });
    let cancelled = tokio::spawn(std::future::pending::<Option<ScreenView>>());
    cancelled.abort();
    let (later_done, later_wait) = tokio::sync::oneshot::channel();
    let mut scrolls = ScrollReplies::new();
    for capture in [
        first,
        tokio::spawn(async { None }),
        cancelled,
        tokio::spawn(async move {
            later_done.send(()).unwrap();
            Some(screen("a", 2))
        }),
    ] {
        scrolls.pending.push_back(PendingScroll {
            capture,
            ready: None,
            sending: None,
        });
    }
    let tx = socket.tx.clone();
    let sending = tokio::spawn(async move {
        assert!(scrolls.send_next(&tx, &Cap::Root).await);
        scrolls
    });
    later_wait.await.unwrap();
    tokio::time::timeout(Duration::from_millis(20), socket.client.next())
        .await
        .expect_err("later capture overtook the held head");
    release.send(()).unwrap();
    let mut scrolls = sending.await.unwrap();
    while scrolls.has_pending() {
        assert!(scrolls.send_next(&socket.tx, &Cap::Root).await);
    }
    assert!(!scrolls.has_pending());
    for expected in [1, 2] {
        assert!(matches!(receive(&mut socket.client).await, P::Screen(s) if s.seq == expected));
    }
    let cap = Cap::scoped("a");
    let Cap::Scoped(grant) = &cap else {
        panic!("test capability must be scoped")
    };
    grant
        .revoked
        .store(true, std::sync::atomic::Ordering::Release);
    scrolls.pending.push_back(PendingScroll {
        capture: tokio::spawn(async { Some(screen("a", 3)) }),
        ready: None,
        sending: None,
    });
    assert!(!scrolls.send_next(&socket.tx, &cap).await);
}

#[tokio::test]
async fn cancelled_scroll_send_keeps_ready_reply_in_pending_queue() {
    use crate::shared::wire::event::Payload as P;
    let mut socket = socket_pair().await;
    let mut scrolls = ScrollReplies::new();
    scrolls.pending.push_back(PendingScroll {
        capture: tokio::spawn(async { Some(screen("a", 7)) }),
        ready: None,
        sending: None,
    });
    let writer = socket.tx.lock().await;
    tokio::time::timeout(
        Duration::from_millis(20),
        scrolls.send_next(&socket.tx, &Cap::Root),
    )
    .await
    .expect_err("writer should hold the reply");
    assert!(scrolls.pending.front().unwrap().ready.is_some());
    assert_eq!(scrolls.pending.len(), 1);
    drop(writer);
    assert!(scrolls.send_next(&socket.tx, &Cap::Root).await);
    assert!(matches!(receive(&mut socket.client).await, P::Screen(s) if s.seq == 7));
    assert!(scrolls.pending.is_empty());
}

#[tokio::test]
async fn scroll_admission_counts_completed_replies_until_delivery() {
    let mut socket = socket_pair().await;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut scrolls = ScrollReplies::new();
    for seq in 1..=4 {
        scrolls.pending.push_back(PendingScroll {
            capture: tokio::spawn(async move { Some(screen("a", seq)) }),
            ready: None,
            sending: None,
        });
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        while scrolls
            .pending
            .iter()
            .any(|pending| !pending.capture.is_finished())
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scrolls.pending.len(), 4);
    assert!(!scrolls.enqueue(
        ScrollReq {
            name: "missing".into(),
            off: 0,
            request_id: 5,
        },
        &manager,
        &Cap::Root,
        &socket.tx
    ));
    assert_eq!(scrolls.pending.len(), 4);

    assert!(scrolls.send_next(&socket.tx, &Cap::Root).await);
    assert!(
        matches!(receive(&mut socket.client).await, crate::shared::wire::event::Payload::Screen(s) if s.seq == 1)
    );
    assert_eq!(scrolls.pending.len(), 3);
    assert!(scrolls.enqueue(
        ScrollReq {
            name: "missing".into(),
            off: 0,
            request_id: 6,
        },
        &manager,
        &Cap::Root,
        &socket.tx
    ));
    drop(scrolls);
}

#[tokio::test]
async fn dropping_scroll_replies_cancels_pending_captures() {
    let mut scrolls = ScrollReplies::new();
    let task = tokio::spawn(std::future::pending::<Option<ScreenView>>());
    let handle = task.abort_handle();
    scrolls.pending.push_back(PendingScroll {
        capture: task,
        ready: None,
        sending: None,
    });
    drop(scrolls);
    tokio::time::timeout(Duration::from_secs(20), async {
        while !handle.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn auth_changes_ignore_unrelated_credentials_but_close_on_revocation_or_lost_events() {
    let (events, mut rx) = broadcast::channel(2);
    events.send(AuthChange::CredentialsRevoked).unwrap();
    events.send(AuthChange::RootTokenChanged).unwrap();
    assert!(auth_invalidated(&mut rx, &Cap::Root).await);
    let cap = Cap::scoped("a");
    events.send(AuthChange::RootTokenChanged).unwrap();
    events.send(AuthChange::CredentialsRevoked).unwrap();
    tokio::time::timeout(Duration::from_millis(20), auth_invalidated(&mut rx, &cap))
        .await
        .unwrap_err();
    let Cap::Scoped(grant) = &cap else {
        panic!("test capability must be scoped")
    };
    grant
        .revoked
        .store(true, std::sync::atomic::Ordering::Release);
    events.send(AuthChange::CredentialsRevoked).unwrap();
    assert!(auth_invalidated(&mut rx, &cap).await);
    for _ in 0..3 {
        events.send(AuthChange::RootTokenChanged).unwrap();
    }
    assert!(auth_invalidated(&mut rx, &Cap::Root).await); // lagged
    drop(events);
    while rx.try_recv().is_ok() {}
    assert!(auth_invalidated(&mut rx, &Cap::Root).await); // closed
}

#[tokio::test]
async fn latency_stamp_is_per_send_without_mutating_shared_frame() {
    use crate::shared::wire::event::Payload;
    let mut socket = socket_pair().await;
    let mut frame = screen("a", 3);
    frame.input_timings.push(crate::shared::wire::InputTiming {
        id: "0123456789abcdef0123456789abcdef".into(),
        received_us: 1,
        tmux_us: 1,
        first_capture_us: 1,
        capture_us: 1,
        first_seq: 2,
        ..Default::default()
    });
    let event = EventMessage::new(Event::Screen { screen: frame });
    let cached = event.encoded().unwrap();
    send(&socket.tx, &Cap::Root, &event).await.unwrap();
    let Payload::Screen(sent) = receive(&mut socket.client).await else {
        panic!("screen")
    };
    assert!(sent.input_timings[0].send_us >= sent.input_timings[0].capture_us);
    assert_eq!(sent.input_timings[0].first_seq, 2);
    assert_eq!(event.encoded().unwrap().as_ref(), cached.as_ref());
    let Event::Screen { screen } = event.event() else {
        panic!("screen")
    };
    assert_eq!(screen.input_timings[0].send_us, 0);
}

#[tokio::test]
async fn frame_pump_stops_when_authority_is_revoked_while_waiting_to_send() {
    let socket = socket_pair().await;
    let cap = Cap::scoped("a");
    let (events, rx) = broadcast::channel(2);
    // Hold the writer until the pump has accepted the event, then revoke authority.
    let writer = socket.tx.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), WsSubs::default(), cap.clone());
    let event = message(Event::Sessions {
        sessions: vec![view("a"), view("unrelated")],
    });
    let accepted = Arc::downgrade(&event);
    assert!(events.send(event).is_ok());
    tokio::time::timeout(Duration::from_secs(20), async {
        // Scoping replaces a session event; its original payload is dropped before send.
        while accepted.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let Cap::Scoped(grant) = &cap else {
        panic!("test capability must be scoped")
    };
    grant
        .revoked
        .store(true, std::sync::atomic::Ordering::Release);
    drop(writer);
    tokio::time::timeout(Duration::from_secs(20), pump)
        .await
        .unwrap()
        .unwrap();
    // Keep the broadcaster alive: termination must come from failed delivery.
    assert_eq!(events.receiver_count(), 0);
}

#[tokio::test]
async fn root_panel_subscription_and_history_continue_during_unrelated_lifecycle_work() {
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg {
            name: "pager".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(b"pager ready");
    manager.sessions.apply_frame("pager", emu.render()).await;
    let mut socket = socket_pair().await;
    let subs: WsSubs = Default::default();
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let transaction = manager
        .sessions
        .session_operation(async { wait.await.unwrap() });
    tokio::pin!(transaction);
    assert!(futures::poll!(transaction.as_mut()).is_pending());
    let subscribe = handle_client_msg(
        ClientMsg::Sub {
            name: "pager".into(),
            row_delta: false,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(20), subscribe)
            .await
            .expect("subscription waited on unrelated lifecycle")
    );
    assert!(
        matches!(receive(&mut socket.client).await, crate::shared::wire::event::Payload::Screen(s) if s.name == "pager")
    );
    let mut scrolls = ScrollReplies::new();
    assert!(scrolls.enqueue(
        ScrollReq {
            name: "pager".into(),
            off: 0,
            request_id: 17
        },
        &manager,
        &Cap::Root,
        &socket.tx
    ));
    assert!(
        tokio::time::timeout(
            Duration::from_secs(20),
            scrolls.send_next(&socket.tx, &Cap::Root)
        )
        .await
        .unwrap()
    );
    receive(&mut socket.client).await;
    let unsub = handle_client_msg(
        ClientMsg::Unsub {
            name: "pager".into(),
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    );
    assert!(
        tokio::time::timeout(Duration::from_secs(20), unsub)
            .await
            .unwrap()
    );
    assert!(subs.lock().await.is_empty());
    release.send(()).unwrap();
    transaction.await;
}

#[tokio::test]
async fn panel_switch_and_unsubscribe_overtake_an_unfinished_history_capture() {
    use crate::shared::wire::{self, client_message::Payload as C, event::Payload as E};
    use futures::SinkExt;
    use prost::Message as _;
    let manager = crate::application::test_application(crate::config::Config {
        sessions: ["pager", "other"]
            .into_iter()
            .map(|name| crate::config::SessionCfg {
                name: name.into(),
                autostart: false,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    for name in ["pager", "other"] {
        let mut emu = crate::emu::SessionEmu::new(80, 24);
        emu.feed(b"ready");
        manager.sessions.apply_frame(name, emu.render()).await;
    }
    let (socket, mut client, server) = raw_socket_pair().await;
    let (tx, rx) = socket.split();
    let subs: WsSubs = Default::default();
    let mut scrolls = ScrollReplies::new();
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    scrolls.pending.push_back(PendingScroll {
        capture: tokio::spawn(async move {
            wait.await.unwrap();
            Some(screen("pager", 17))
        }),
        ready: None,
        sending: None,
    });
    let mut intake = CommandIntake {
        tx: WsTx::new(
            tx,
            &manager,
            &Cap::Root,
            manager.config_authority.root_generation(),
        ),
        rx,
        subs: subs.clone(),
        auth_changes: manager.config_authority.auth_changes(),
        scrolls,
        watcher: super::watch::FileWatcher::default(),
    };
    let driving = tokio::spawn(async move {
        let (_closed, mut closing) = tokio::sync::watch::channel(false);
        intake.run(&manager, &Cap::Root, &mut closing).await
    });
    for command in [
        C::Sub(wire::NameReq {
            row_delta: None,
            name: Some("pager".into()),
        }),
        C::Unsub(wire::NameReq {
            row_delta: None,
            name: Some("pager".into()),
        }),
        C::Sub(wire::NameReq {
            row_delta: None,
            name: Some("other".into()),
        }),
    ] {
        client
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                wire::ClientMessage {
                    payload: Some(command),
                }
                .encode_to_vec(),
            ))
            .await
            .unwrap();
    }
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "pager" && s.seq != 17));
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "other"));
    assert!(!subs.lock().await.contains_key("pager"));
    assert!(subs.lock().await.contains_key("other"));
    release.send(()).unwrap();
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "pager" && s.seq == 17));
    client.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap()
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn control_events_beyond_the_outbox_close_socket_for_authoritative_catalog_recovery() {
    let mut socket = socket_pair().await;
    // A ring larger than the outbox: the socket's own backlog decides, not the ring.
    let (events, rx) = broadcast::channel(1024);
    let writer = socket.tx.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), WsSubs::default(), Cap::Root);
    for _ in 0..=super::outbound::QUEUED_CONTROL_EVENTS + 1 {
        events
            .send(message(Event::Projects {
                projects: vec![],
                checkouts: vec![],
                revision: 0,
            }))
            .ok()
            .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(writer);
    assert_eq!(
        close_reason(&mut socket.client).await,
        "too many events waited for this client"
    );
    tokio::time::timeout(Duration::from_secs(20), pump)
        .await
        .unwrap()
        .unwrap();
}

/// Reads up to the daemon's close frame, which must carry the eviction code.
async fn close_reason(
    client: &mut (impl futures::Stream<Item = ReceivedMessage> + Unpin),
) -> String {
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(message)) = client.next().await {
            if let tokio_tungstenite::tungstenite::Message::Close(frame) = message {
                let frame = frame.expect("the daemon names no reason");
                assert_eq!(u16::from(frame.code), 4000);
                return frame.reason.to_string();
            }
        }
        panic!("the socket ended without a close frame");
    })
    .await
    .unwrap()
}

type ReceivedMessage =
    Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>;

#[tokio::test]
async fn a_socket_that_lost_events_is_told_why_it_closes_and_logged() {
    let mut socket = socket_pair().await;
    let (events, rx) = broadcast::channel(1);
    for _ in 0..3 {
        drop(events.send(message(Event::Heartbeat)));
    }
    let (_guard, logs) = crate::test_support::capture_logs();
    run_frame_pump(rx, socket.tx.clone(), WsSubs::default(), Cap::Root).await;
    assert_eq!(
        close_reason(&mut socket.client).await,
        "the daemon dropped events for this client"
    );
    let logged = logs.lines("closing a client's socket");
    assert_eq!(logged.len(), 1, "{logged:#?}");
    assert!(logged[0].contains("lost=2"), "{}", logged[0]);
}

#[tokio::test]
async fn a_stalled_socket_drops_unwatched_frames_and_keeps_only_the_latest_watched_one() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    subs.lock()
        .await
        .insert("watched".into(), manager.sessions.watching("watched"));
    // A small ring that other panes' frames would fill while this peer's write waits.
    let (events, rx) = broadcast::channel(16);
    let writer = socket.tx.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), Cap::Root);
    for seq in 0..300 {
        for name in ["busy", "watched"] {
            events
                .send(message(Event::Screen {
                    screen: screen(name, seq),
                }))
                .ok()
                .unwrap();
        }
        tokio::task::yield_now().await;
    }
    events
        .send(message(Event::Sessions { sessions: vec![] }))
        .ok()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(writer);
    let mut frames = Vec::new();
    loop {
        match receive(&mut socket.client).await {
            P::Screen(s) => {
                assert_eq!(s.name, "watched");
                frames.push(s.seq);
            }
            P::Sessions(_) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(frames.last(), Some(&299));
    assert!(frames.len() <= 2, "frames were not coalesced: {frames:?}");
    assert!(!pump.is_finished());
    pump.abort();
    subs.lock().await.clear();
}

#[tokio::test]
async fn a_frame_that_fills_the_window_holds_the_rest_of_its_batch() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    for name in ["large", "small"] {
        let watching = manager.sessions.watching(name);
        subs.lock().await.insert(name.into(), watching);
    }
    // The client acknowledges, so frames are paced.
    socket.tx.window.ack(0);
    let (events, rx) = broadcast::channel(16);
    let writer = socket.tx.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), Cap::Root);
    let mut large = screen("large", 1);
    large.lines = ["x".repeat(2 * flow::WINDOW_BYTES).into()].into();
    for screen in [large, screen("small", 1)] {
        events.send(message(Event::Screen { screen })).ok().unwrap();
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(writer);
    let P::Screen(first) = receive(&mut socket.client).await else {
        panic!("expected a frame")
    };
    assert_eq!(first.name, "large");
    // Replaced while it waits, so the client gets only the newer one once it catches up.
    let screen = screen("small", 2);
    events.send(message(Event::Screen { screen })).ok().unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    socket.tx.window.ack(1);
    let P::Screen(second) = receive(&mut socket.client).await else {
        panic!("expected a frame")
    };
    assert_eq!((second.name.as_str(), second.seq), ("small", 2));
    pump.abort();
    subs.lock().await.clear();
}

#[tokio::test]
async fn coalesced_frames_hand_their_input_traces_to_the_frame_that_replaces_them() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    subs.lock()
        .await
        .insert("watched".into(), manager.sessions.watching("watched"));
    let (events, rx) = broadcast::channel(16);
    let writer = socket.tx.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), Cap::Root);
    // Each trace rides on one frame only; every one but the last is replaced while the writer waits.
    for (seq, trace) in [(1, None), (2, Some("a")), (3, Some("b")), (4, None)] {
        let mut frame = screen("watched", seq);
        if let Some(id) = trace {
            frame.input_timings.push(crate::shared::wire::InputTiming {
                id: id.repeat(32),
                ..Default::default()
            });
        }
        events
            .send(message(Event::Screen { screen: frame }))
            .ok()
            .unwrap();
        tokio::task::yield_now().await;
    }
    events
        .send(message(Event::Sessions { sessions: vec![] }))
        .ok()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    drop(writer);
    let (mut frames, mut traces) = (Vec::new(), Vec::new());
    loop {
        match receive(&mut socket.client).await {
            P::Screen(s) => {
                frames.push(s.seq);
                traces.extend(s.input_timings.into_iter().map(|timing| timing.id));
            }
            P::Sessions(_) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(frames.last(), Some(&4));
    assert!(frames.len() < 4, "frames were not coalesced: {frames:?}");
    assert_eq!(traces, ["a".repeat(32), "b".repeat(32)]);
    pump.abort();
    subs.lock().await.clear();
}

#[tokio::test]
async fn terminal_commands_require_write_scope_and_current_run() {
    use crate::session::Input;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut input = manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair().await;
    let subs = WsSubs::default();
    let keys = |run_id| {
        ClientMsg::Keys(
            serde_json::from_value(serde_json::json!({
                "name": "target", "keys": ["hello"], "literal": true, "run_id": run_id
            }))
            .unwrap(),
        )
    };
    let paste = |run_id| {
        let request = serde_json::json!({
            "name": "target", "text": "paste λ", "run_id": run_id
        });
        ClientMsg::Paste(serde_json::from_value(request).unwrap())
    };
    let revoked = Cap::scoped("target");
    if let Cap::Scoped(grant) = &revoked {
        grant
            .revoked
            .store(true, std::sync::atomic::Ordering::Release);
    }
    for cap in [Cap::scoped("other"), revoked] {
        for command in [keys(Some(7)), paste(Some(7))] {
            assert_eq!(
                handle_client_msg(command, &manager, &cap, &socket.tx, &subs).await,
                cap.is_valid()
            );
            assert!(input.try_recv().is_err());
        }
    }
    for cap in [Cap::Root, Cap::scoped("target")] {
        for command in [keys(Some(6)), paste(Some(6))] {
            assert!(handle_client_msg(command, &manager, &cap, &socket.tx, &subs).await);
            assert!(input.try_recv().is_err(), "stale command was queued");
        }
        for run in [Some(7), None] {
            assert!(handle_client_msg(keys(run), &manager, &cap, &socket.tx, &subs).await);
            assert!(
                matches!(input.try_recv().unwrap().command, Input::Keys { keys, literal: true } if keys == ["hello"])
            );
            assert!(handle_client_msg(paste(run), &manager, &cap, &socket.tx, &subs).await);
            assert!(
                matches!(input.try_recv().unwrap().command, Input::Paste { bytes } if bytes == "paste λ".as_bytes())
            );
        }
    }
    // File URIs are ordinary text for every authorized client, never host imports.
    for cap in [Cap::Root, Cap::scoped("target")] {
        let uri = "file:///tmp/desktop-image.png";
        let paste = ClientMsg::Paste(
            serde_json::from_value(serde_json::json!({
                "name": "target", "text": uri, "run_id": 7
            }))
            .unwrap(),
        );
        assert!(handle_client_msg(paste, &manager, &cap, &socket.tx, &subs).await);
        assert!(
            matches!(input.try_recv().unwrap().command, Input::Paste { bytes } if bytes == uri.as_bytes())
        );
    }
    // Image uploads never fall through to literal text, including unauthorized
    // callers, stale runs, and a root caller targeting a non-Codex terminal.
    for cap in [Cap::Root, Cap::scoped("target")] {
        for run in [None, Some(6), Some(7)] {
            let upload = ClientMsg::Paste(
                serde_json::from_value(serde_json::json!({
                    "name": "target", "text": "must not paste", "run_id": run,
                    "image_data": [137, 80, 78, 71, 0, 255]
                }))
                .unwrap(),
            );
            assert!(handle_client_msg(upload, &manager, &cap, &socket.tx, &subs).await);
            assert!(
                input.try_recv().is_err(),
                "rejected image became text input"
            );
        }
    }
}

#[tokio::test]
async fn mouse_and_resize_commands_enforce_scope_before_changing_terminal() {
    use crate::session::Input;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut input = manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair().await;
    let subs = WsSubs::default();
    let mouse = |action| {
        ClientMsg::Mouse(
            serde_json::from_value(serde_json::json!({
                "name": "target", "action": action, "col": 3, "row": 2, "count": 2
            }))
            .unwrap(),
        )
    };
    let resize = || {
        ClientMsg::Resize(
            serde_json::from_value(serde_json::json!({
                "name": "target", "cols": 90, "rows": 30
            }))
            .unwrap(),
        )
    };
    let unrelated = Cap::scoped("unrelated");
    assert!(handle_client_msg(mouse("press"), &manager, &unrelated, &socket.tx, &subs).await);
    assert!(handle_client_msg(resize(), &manager, &unrelated, &socket.tx, &subs).await);
    assert!(input.try_recv().is_err());
    let view = manager.sessions.views().await.pop().unwrap();
    assert_ne!((view.runtime.cols, view.runtime.rows), (90, 30));
    let own = Cap::scoped("target");
    assert!(handle_client_msg(mouse("invalid"), &manager, &own, &socket.tx, &subs).await);
    assert!(input.try_recv().is_err());
    assert!(handle_client_msg(mouse("press"), &manager, &own, &socket.tx, &subs).await);
    assert!(
        matches!(input.try_recv().unwrap().command, Input::Bytes(bytes) if bytes == b"\x1b[<0;4;3M".repeat(2))
    );
    assert!(handle_client_msg(resize(), &manager, &own, &socket.tx, &subs).await);
    let view = manager.sessions.views().await.pop().unwrap();
    assert_eq!((view.runtime.cols, view.runtime.rows), (90, 30));
}

#[tokio::test]
async fn only_the_connection_that_typed_last_resizes_a_shared_terminal() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let _input = manager.sessions.terminal_input_fixture("target", 7).await;
    let (desk, phone) = (
        socket_pair_for(&manager).await,
        socket_pair_for(&manager).await,
    );
    let subs = WsSubs::default();
    let resize = |cols: u16| {
        ClientMsg::Resize(
            serde_json::from_value(serde_json::json!({"name": "target", "cols": cols, "rows": 30}))
                .unwrap(),
        )
    };
    let keys = || {
        ClientMsg::Keys(
            serde_json::from_value(serde_json::json!({
                "name": "target", "keys": ["x"], "literal": true, "run_id": 7
            }))
            .unwrap(),
        )
    };
    let cols = || async { manager.sessions.views().await.pop().unwrap().runtime.cols };
    let send = |command, tx| handle_client_msg(command, &manager, &Cap::Root, tx, &subs);

    // Nobody has typed: any viewer sizes the terminal.
    assert!(send(resize(100), &phone.tx).await);
    assert_eq!(cols().await, 100);
    assert!(send(keys(), &desk.tx).await);
    assert!(send(resize(120), &desk.tx).await);
    assert!(send(resize(50), &phone.tx).await);
    assert_eq!(cols().await, 120, "a viewer resized the typist's terminal");
    // Typing hands the size over.
    assert!(send(keys(), &phone.tx).await);
    assert!(send(resize(50), &phone.tx).await);
    assert!(send(resize(120), &desk.tx).await);
    assert_eq!(cols().await, 50);
    // The owner stops watching: the other viewer may size it again.
    let unsub = ClientMsg::Unsub {
        name: "target".into(),
    };
    assert!(send(unsub, &phone.tx).await);
    assert!(send(resize(120), &desk.tx).await);
    assert_eq!(cols().await, 120);
}

#[tokio::test]
async fn deleted_sessions_release_socket_subscriptions_without_unsubscribe() {
    use crate::shared::wire::{self, client_message::Payload as C, event::Payload as E};
    use futures::SinkExt;
    use prost::Message as _;

    let names: Vec<String> = (0..64).map(|index| format!("temporary-{index}")).collect();
    let manager = crate::application::test_application(crate::config::Config {
        sessions: names
            .iter()
            .chain(std::iter::once(&"retained".to_string()))
            .map(|name| crate::config::SessionCfg {
                name: name.clone(),
                autostart: false,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(b"ready");
    manager.sessions.apply_frame("retained", emu.render()).await;
    let (socket, mut client, server) = raw_socket_pair().await;
    let (tx, rx) = socket.split();
    let subs = WsSubs::default();
    for name in &names {
        subs.lock()
            .await
            .insert(name.clone(), manager.sessions.watching(name));
    }
    let mut intake = CommandIntake {
        tx: WsTx::new(
            tx,
            &manager,
            &Cap::Root,
            manager.config_authority.root_generation(),
        ),
        rx,
        subs: subs.clone(),
        auth_changes: manager.config_authority.auth_changes(),
        scrolls: ScrollReplies::new(),
        watcher: super::watch::FileWatcher::default(),
    };
    for name in &names {
        intake.tx.set_row_delta(name, true);
    }
    let deltas = Arc::clone(&intake.tx.deltas);
    let running_manager = manager.clone();
    let driving = tokio::spawn(async move {
        let (_closed, mut closing) = tokio::sync::watch::channel(false);
        intake.run(&running_manager, &Cap::Root, &mut closing).await
    });
    for name in &names {
        manager.sessions.forget(name).await;
    }
    // Intake prioritizes watch retirement before this marker command. Its reply
    // establishes that cleanup ran while the connection remained usable.
    client
        .send(tokio_tungstenite::tungstenite::Message::Binary(
            wire::ClientMessage {
                payload: Some(C::Sub(wire::NameReq {
                    row_delta: None,
                    name: Some("retained".into()),
                })),
            }
            .encode_to_vec(),
        ))
        .await
        .unwrap();
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "retained"));
    let subscriptions = subs.lock().await;
    assert_eq!(subscriptions.len(), 1);
    assert!(subscriptions.contains_key("retained"));
    drop(subscriptions);
    assert_eq!(deltas.lock().unwrap().pane_count(), 0);
    client.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap()
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn clipboard_events_only_reach_current_root_subscriptions_in_order() {
    use crate::shared::wire::event::Payload as E;
    let manager = crate::session::test_manager(crate::config::Config::default());
    let mut socket = socket_pair().await;
    let subs = WsSubs::default();
    subs.lock()
        .await
        .insert("watched".into(), manager.watching("watched"));
    subs.lock()
        .await
        .insert("retired".into(), manager.watching("retired"));
    subs.lock().await.remove("retired");
    let (events, rx) = broadcast::channel(32);
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), Cap::Root);
    for (name, text) in [
        ("unwatched", "ignore"),
        ("retired", "ignore"),
        ("watched", "first"),
        ("watched", "second"),
    ] {
        events
            .send(message(Event::Clipboard {
                name: name.into(),
                run_id: 7,
                text: text.into(),
            }))
            .ok()
            .unwrap();
    }
    events
        .send(message(Event::Sessions { sessions: vec![] }))
        .ok()
        .unwrap();
    for expected in ["first", "second"] {
        assert!(
            matches!(receive(&mut socket.client).await, E::Clipboard(copy) if copy.name == "watched" && copy.run_id == 7 && copy.text == expected)
        );
    }
    assert!(matches!(receive(&mut socket.client).await, E::Sessions(_)));
    pump.abort();
}

async fn rotate_root(manager: &App) {
    let mut config = crate::config::Config::clone(&*manager.config_authority.snapshot().await);
    config.daemon.token = uuid::Uuid::new_v4().to_string();
    manager
        .config_authority
        .publish_config(crate::config::transactions::ConfigChange {
            new: config,
            root_token_changed: true,
        })
        .await;
}

#[tokio::test]
async fn root_commands_queued_behind_rotation_have_no_effect() {
    use crate::api::types::PastePromptReq;
    use crate::config::{Config, LibraryItemCfg, LibraryItemKind, ProjectCfg};
    let manager = crate::application::test_application(Config {
        sessions: vec![crate::config::SessionCfg::named("target").in_project("repo")],
        projects: vec![ProjectCfg::at("repo", "/tmp/project")],
        library: vec![
            LibraryItemCfg::named("context")
                .with_kind(LibraryItemKind::Prompt)
                .with_text("context"),
        ],
        ..Default::default()
    });
    let mut input = manager.sessions.terminal_input_fixture("target", 7).await;
    manager
        .sessions
        .paste_prompt("target", "context")
        .await
        .unwrap();
    assert!(
        matches!(input.try_recv().unwrap().command, crate::session::Input::Paste { bytes } if bytes == b"context")
    );
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let mut transaction = Box::pin(
        manager
            .sessions
            .session_operation(std::future::pending::<()>()),
    );
    assert!(futures::poll!(transaction.as_mut()).is_pending());
    let admitted = std::sync::atomic::AtomicBool::new(false);
    let prompt = super::commands::dispatch_client_msg(
        ClientMsg::PastePrompt(PastePromptReq {
            name: "target".into(),
            prompt: "context".into(),
        }),
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
        &admitted,
    );
    tokio::pin!(prompt);
    assert!(futures::poll!(prompt.as_mut()).is_pending());
    rotate_root(&manager).await;
    drop(transaction);
    assert!(!prompt.await);
    assert!(input.try_recv().is_err());
}

#[tokio::test]
async fn root_terminal_input_rechecks_rotation_after_terminal_admission() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut input = manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let guard = manager
        .sessions
        .terminal_boundary("target")
        .write_owned()
        .await;
    let admitted = std::sync::atomic::AtomicBool::new(false);
    let command = super::commands::dispatch_client_msg(
        ClientMsg::Keys(
            serde_json::from_value(serde_json::json!({
                "name": "target", "keys": ["hello"], "literal": true
            }))
            .unwrap(),
        ),
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
        &admitted,
    );
    tokio::pin!(command);
    assert!(futures::poll!(command.as_mut()).is_pending());
    rotate_root(&manager).await;
    drop(guard);
    assert!(!command.await);
    assert!(input.try_recv().is_err());
}

#[tokio::test]
async fn root_snapshot_revocation_interrupts_initialization_while_writer_is_blocked() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut socket = socket_pair_for(&manager).await;
    let writer = socket.tx.lock().await;
    let mut changes = manager.config_authority.auth_changes();
    let snapshot = initialize_snapshot(&socket.tx, &manager, &Cap::Root, &mut changes);
    tokio::pin!(snapshot);
    assert!(futures::poll!(snapshot.as_mut()).is_pending());
    rotate_root(&manager).await;
    assert!(
        !tokio::time::timeout(Duration::from_secs(20), snapshot)
            .await
            .unwrap()
    );
    drop(writer);
    tokio::time::timeout(Duration::from_millis(20), socket.client.next())
        .await
        .expect_err("revoked root published a snapshot event");
}

#[tokio::test]
async fn root_snapshot_and_live_sends_recheck_rotation_after_waiting_for_writer() {
    for snapshot in [true, false] {
        let manager = crate::application::test_application(crate::config::Config::default());
        let mut socket = socket_pair_for(&manager).await;
        let writer = socket.tx.lock().await;
        let event = message(Event::Projects {
            projects: vec![],
            checkouts: vec![],
            revision: 0,
        });
        let publishing = async {
            if snapshot {
                send_initial_snapshot(&socket.tx, &manager, &Cap::Root).await
            } else {
                super::outbound::send_authorized(&socket.tx, &Cap::Root, &event)
                    .await
                    .is_ok()
            }
        };
        tokio::pin!(publishing);
        assert!(futures::poll!(publishing.as_mut()).is_pending());
        rotate_root(&manager).await;
        drop(writer);
        assert!(!publishing.await);
        tokio::time::timeout(Duration::from_millis(20), socket.client.next())
            .await
            .expect_err("revoked root published an event");
    }
}

#[tokio::test]
async fn root_revocation_cancels_dispatch_still_waiting_for_admission() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let mut transaction = Box::pin(
        manager
            .sessions
            .session_operation(std::future::pending::<()>()),
    );
    assert!(futures::poll!(transaction.as_mut()).is_pending());
    let dispatch = handle_client_msg(
        ClientMsg::PastePrompt(crate::api::types::PastePromptReq {
            name: "target".into(),
            prompt: "context".into(),
        }),
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    );
    tokio::pin!(dispatch);
    assert!(futures::poll!(dispatch.as_mut()).is_pending());
    rotate_root(&manager).await;
    assert!(
        !tokio::time::timeout(Duration::from_secs(20), dispatch)
            .await
            .unwrap()
    );
    // Cancellation finishes even though the exclusive boundary is still held.
    drop(transaction);
}

#[tokio::test]
async fn root_revocation_finishes_admitted_subscription_without_blocking_on_publication() {
    let manager = crate::application::test_application(crate::config::Config::default());
    manager.sessions.terminal_input_fixture("target", 7).await;
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(b"ready");
    manager.sessions.apply_frame("target", emu.render()).await;
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let writer = socket.tx.lock().await;
    let dispatch = handle_client_msg(
        ClientMsg::Sub {
            name: "target".into(),
            row_delta: false,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    );
    tokio::pin!(dispatch);
    assert!(futures::poll!(dispatch.as_mut()).is_pending());
    assert!(subs.lock().await.contains_key("target"));
    rotate_root(&manager).await;
    // Publication is cancellable even though the admitted subscription completed.
    assert!(!dispatch.await);
    drop(writer);
    assert!(subs.lock().await.contains_key("target"));
}

#[tokio::test]
async fn socket_writer_retains_the_epoch_from_authentication() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let epoch = manager.config_authority.root_generation();
    let original = manager.config_authority.snapshot().await;
    rotate_root(&manager).await;
    manager
        .config_authority
        .publish_config(crate::config::transactions::ConfigChange {
            new: crate::config::Config::clone(&original),
            root_token_changed: true,
        })
        .await;
    let (socket, _client, server) = raw_socket_pair().await;
    let (sink, _) = socket.split();
    let tx = WsTx::new(sink, &manager, &Cap::Root, epoch);
    assert!(
        !tx.is_valid(&Cap::Root),
        "restoring a token must not revive its epoch"
    );
    server.abort();
}

#[tokio::test]
async fn root_revocation_retains_admitted_command_and_its_guard_until_completion() {
    let manager = crate::application::test_application(crate::config::Config::default());
    manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let subscriptions = subs.lock().await;
    let terminal = manager.sessions.terminal_boundary("target");
    let dispatch = handle_client_msg(
        ClientMsg::Sub {
            name: "target".into(),
            row_delta: false,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    );
    tokio::pin!(dispatch);
    // Admission acquires the terminal guard before waiting to commit the subscription.
    assert!(futures::poll!(dispatch.as_mut()).is_pending());
    terminal
        .try_write()
        .expect_err("admitted command must retain its guard");
    rotate_root(&manager).await;
    assert!(futures::poll!(dispatch.as_mut()).is_pending());
    terminal
        .try_write()
        .expect_err("revocation dropped an admitted guard");
    drop(subscriptions);
    assert!(dispatch.await);
    assert!(
        subs.lock().await.contains_key("target"),
        "admitted work was cancelled"
    );
    drop(
        terminal
            .try_write()
            .expect("completed command retained its guard"),
    );
}

async fn live_intake_socket() -> (App, ClientSocket, JoinHandle<()>, JoinHandle<()>) {
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg {
            name: "pager".into(),
            autostart: false,
            ..Default::default()
        }],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let mut emu = crate::emu::SessionEmu::new(80, 24);
    emu.feed(b"ready");
    manager.sessions.apply_frame("pager", emu.render()).await;
    let (socket, mut client, server) = raw_socket_pair().await;
    let running = manager.clone();
    let driving = tokio::spawn(async move {
        let generation = running.config_authority.auth_generation();
        let root = running.config_authority.root_generation();
        ws_run(socket, running, Cap::Root, generation, root, None).await;
    });
    // Drain the complete initial snapshot, which ends with pending notifications,
    // so the next receive belongs to the command under test.
    loop {
        if matches!(
            receive(&mut client).await,
            crate::shared::wire::event::Payload::Attention(_)
        ) {
            break;
        }
    }
    (manager, client, server, driving)
}

async fn send_wire_command(
    client: &mut ClientSocket,
    payload: crate::shared::wire::client_message::Payload,
) {
    use futures::SinkExt;
    use prost::Message as _;
    client
        .send(tokio_tungstenite::tungstenite::Message::Binary(
            crate::shared::wire::ClientMessage {
                payload: Some(payload),
            }
            .encode_to_vec(),
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn only_root_sockets_keep_root_polls_and_release_it_on_close() {
    let (manager, client, _server, driving) = live_intake_socket().await;
    assert_eq!(manager.services.root_viewer_count(), 1);
    drop(client);
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(manager.services.root_viewer_count(), 0);

    let (socket, mut client, _server) = raw_socket_pair().await;
    let running = manager.clone();
    let scoped_run = tokio::spawn(async move {
        let generation = running.config_authority.auth_generation();
        let root = running.config_authority.root_generation();
        ws_run(
            socket,
            running,
            Cap::scoped("pager"),
            generation,
            root,
            None,
        )
        .await;
    });
    assert!(matches!(
        receive(&mut client).await,
        crate::shared::wire::event::Payload::Sessions(_)
    ));
    assert_eq!(manager.services.root_viewer_count(), 0);
    scoped_run.abort();
}

#[tokio::test]
async fn malformed_frames_do_not_prevent_a_later_valid_socket_command() {
    use crate::shared::wire::{self, client_message::Payload as C, event::Payload as E};
    use futures::SinkExt;
    use tokio_tungstenite::tungstenite::Message as M;
    let (_manager, mut client, server, driving) = live_intake_socket().await;
    for frame in [
        M::Text("not protobuf".into()),
        M::Binary(vec![0xff]),
        M::Binary(vec![]),
    ] {
        client.send(frame).await.unwrap();
    }
    send_wire_command(
        &mut client,
        C::Sub(wire::NameReq {
            row_delta: None,
            name: Some("pager".into()),
        }),
    )
    .await;
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "pager"));
    client.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap()
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn scroll_overload_drops_excess_requests_and_keeps_the_socket() {
    use crate::shared::wire::{self, client_message::Payload as C, event::Payload as E};
    let (manager, mut client, server, driving) = live_intake_socket().await;
    send_wire_command(
        &mut client,
        C::Sub(wire::NameReq {
            row_delta: None,
            name: Some("pager".into()),
        }),
    )
    .await;
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "pager"));
    assert!(manager.sessions.watched_for_test("pager"));
    // Every capture must wait for this boundary, so none can free a queue slot.
    let boundary = manager.sessions.terminal_boundary("pager");
    let terminal = boundary.clone().write_owned().await;
    for id in 1..=5 {
        send_wire_command(
            &mut client,
            C::Scroll(wire::ScrollReq {
                name: Some("pager".into()),
                off: Some(1),
                request_id: Some(id),
            }),
        )
        .await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!driving.is_finished());
    assert!(manager.sessions.watched_for_test("pager"));

    client.close(None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .expect("closed receive loop did not terminate")
        .unwrap();
    assert!(!manager.sessions.watched_for_test("pager"));
    // Cancelled capture tasks must release their queued read-lock futures while
    // the writer is still held; otherwise they could run after socket teardown.
    tokio::time::timeout(Duration::from_secs(20), async {
        while Arc::strong_count(&boundary) != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("socket teardown retained pending capture tasks");
    drop(terminal);
    server.abort();
}

#[tokio::test]
async fn open_socket_filters_terminal_events_after_relationship_downgrade_and_replacement() {
    use crate::config::{Config, SessionCfg, WorkerAccess};
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(Config {
        sessions: vec![
            SessionCfg {
                name: "parent".into(),
                state_id: "1111111111111111".into(),
                permissions: WorkerAccess::all().into(),
                ..Default::default()
            },
            SessionCfg {
                name: "worker".into(),
                worker: true,
                parent: "parent".into(),
                parent_id: "1111111111111111".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let cap = Cap::scoped("parent");
    let mut socket = socket_pair_for(&manager).await;
    let event = message(Event::Screen {
        screen: screen("worker", 1),
    });
    send(&socket.tx, &cap, &event).await.unwrap();
    assert!(matches!(receive(&mut socket.client).await, P::Screen(s) if s.name == "worker"));
    for role in [
        WorkerAccess {
            lifecycle: true,
            ..WorkerAccess::default()
        },
        WorkerAccess::none(),
    ] {
        manager.config_authority.write().await.sessions[0].permissions = role.into();
        // Simulate a frame retained before the downgrade; final publication rechecks it.
        send(&socket.tx, &cap, &event).await.unwrap();
        let views = message(Event::Sessions {
            sessions: vec![view("worker"), view("stranger")],
        });
        send(&socket.tx, &cap, &views).await.unwrap();
        let P::Sessions(visible) = receive(&mut socket.client).await else {
            panic!("terminal frame leaked after downgrade")
        };
        assert_eq!(visible.sessions.len(), 1);
        assert_eq!(visible.sessions[0].name, "worker");
    }
    manager.config_authority.write().await.sessions[0].state_id = "2222222222222222".into();
    send(
        &socket.tx,
        &cap,
        &message(Event::Sessions {
            sessions: vec![view("worker")],
        }),
    )
    .await
    .unwrap();
    let P::Sessions(visible) = receive(&mut socket.client).await else {
        panic!("expected filtered list")
    };
    assert!(visible.sessions.is_empty());
}

#[tokio::test]
async fn scoped_writer_contention_does_not_hold_session_admission() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let socket = socket_pair_for(&manager).await;
    let writer = socket.tx.lock().await;
    let cap = Cap::scoped("worker");
    let event = message(Event::Screen {
        screen: screen("worker", 1),
    });
    let sending = super::outbound::send_authorized(&socket.tx, &cap, &event);
    tokio::pin!(sending);
    assert!(futures::poll!(sending.as_mut()).is_pending());
    tokio::time::timeout(
        Duration::from_secs(20),
        manager.sessions.session_operation(async {}),
    )
    .await
    .expect("writer contention blocked lifecycle");
    drop(writer);
    sending.await.unwrap();
}

#[tokio::test]
async fn stalled_scoped_socket_releases_session_admission_after_send_deadline() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let socket = socket_pair_for(&manager).await;
    let cap = Cap::scoped("worker");
    let mut frame = screen("worker", 1);
    // Exceed the loopback socket buffers while the peer deliberately never reads.
    frame.lines = ["x".repeat(16 * 1024 * 1024).into()].into();
    let event = message(Event::Screen { screen: frame });
    let sending = super::outbound::send_authorized(&socket.tx, &cap, &event);
    tokio::pin!(sending);
    assert!(futures::poll!(sending.as_mut()).is_pending());
    let result = tokio::time::timeout(Duration::from_secs(20), &mut sending)
        .await
        .unwrap();
    assert!(result.unwrap_err().to_string().contains("timed out"));
    tokio::time::timeout(
        Duration::from_secs(20),
        manager.sessions.session_operation(async {}),
    )
    .await
    .expect("send timeout retained session admission");
}

// Pump-only tests deliberately retain their own socket owner.
fn spawn_frame_pump(
    events: broadcast::Receiver<Arc<EventMessage>>,
    tx: WsTx,
    subs: WsSubs,
    cap: Cap,
) -> JoinHandle<()> {
    tokio::spawn(run_frame_pump(events, tx, subs, cap))
}

#[tokio::test]
async fn frame_pump_timeout_closes_socket_and_releases_subscription() {
    use crate::shared::wire::{self, client_message::Payload as C, event::Payload as E};
    let (manager, mut client, server, driving) = live_intake_socket().await;
    send_wire_command(
        &mut client,
        C::Sub(wire::NameReq {
            row_delta: None,
            name: Some("pager".into()),
        }),
    )
    .await;
    assert!(matches!(receive(&mut client).await, E::Screen(s) if s.name == "pager"));
    assert!(manager.sessions.watched_for_test("pager"));

    // Keep the peer connected but stop reading. This live frame exceeds loopback
    // buffers, forcing the pump's send deadline rather than client-side closure.
    let mut frame = screen("pager", 2);
    frame.lines = ["x".repeat(16 * 1024 * 1024).into()].into();
    manager.services.emit(Event::Screen { screen: frame });
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .expect("frame pump timeout left socket intake alive")
        .unwrap();
    assert!(!manager.sessions.watched_for_test("pager"));
    // Drain any bytes already buffered before teardown and observe transport EOF.
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(message)) = client.next().await {
            if matches!(message, tokio_tungstenite::tungstenite::Message::Close(_)) {
                break;
            }
        }
    })
    .await
    .expect("frame pump timeout left the transport open");
    server.abort();
}

#[tokio::test]
async fn connection_shutdown_preserves_admitted_command_until_cleanup() {
    let manager = crate::application::test_application(crate::config::Config::default());
    manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let subscriptions = subs.lock().await;
    let terminal = manager.sessions.terminal_boundary("target");
    let (closed, mut closing) = tokio::sync::watch::channel(false);
    let (finish_pump, pump_finished) = tokio::sync::oneshot::channel::<()>();
    let intake = async {
        assert!(
            handle_client_msg_until(
                ClientMsg::Sub {
                    name: "target".into(),
                    row_delta: false,
                },
                &manager,
                &Cap::Root,
                &socket.tx,
                &subs,
                connection_closed(&mut closing),
            )
            .await
        );
    };
    let driving = drive_connection(
        async {
            pump_finished.await.unwrap();
        },
        intake,
        closed,
    );
    tokio::pin!(driving);
    assert!(futures::poll!(driving.as_mut()).is_pending());
    terminal
        .try_write()
        .expect_err("subscription must already be admitted");
    finish_pump.send(()).unwrap();
    assert!(futures::poll!(driving.as_mut()).is_pending());
    terminal
        .try_write()
        .expect_err("shutdown released the admitted guard");
    drop(subscriptions);
    driving.await;
    assert!(
        subs.lock().await.contains_key("target"),
        "shutdown cancelled admitted work"
    );
    drop(
        terminal
            .try_write()
            .expect("completed work retained its guard"),
    );
}

#[tokio::test]
async fn connection_shutdown_cancels_commands_still_waiting_for_admission() {
    let manager = crate::application::test_application(crate::config::Config::default());
    manager.sessions.terminal_input_fixture("target", 7).await;
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();
    let terminal = manager.sessions.terminal_boundary("target");
    let _blocked = terminal.write().await;
    let (closed, mut closing) = tokio::sync::watch::channel(false);
    let (finish_pump, pump_finished) = tokio::sync::oneshot::channel::<()>();
    let intake = async {
        assert!(
            !handle_client_msg_until(
                ClientMsg::Sub {
                    name: "target".into(),
                    row_delta: false,
                },
                &manager,
                &Cap::Root,
                &socket.tx,
                &subs,
                connection_closed(&mut closing),
            )
            .await
        );
    };
    let driving = drive_connection(
        async {
            pump_finished.await.unwrap();
        },
        intake,
        closed,
    );
    tokio::pin!(driving);
    assert!(futures::poll!(driving.as_mut()).is_pending());
    finish_pump.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(20), driving)
        .await
        .unwrap();
    assert!(subs.lock().await.is_empty());
}

#[tokio::test]
async fn measure_screen_send_allocations() {
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg::named("worker")],
        ..Default::default()
    });
    for (label, cap, timed) in [
        ("ordinary", Cap::Root, false),
        ("timed", Cap::Root, true),
        ("restricted", Cap::scoped("worker"), false),
    ] {
        let mut view = screen("worker", 1);
        view.lines = (0..34).map(|_| Arc::from("x".repeat(120))).collect();
        if timed {
            view.input_timings.push(Default::default());
        }
        let event = message(Event::Screen { screen: view });
        if !timed {
            event.encoded().unwrap();
        }
        for clients in [1, 4, 8] {
            crate::test_allocations::start();
            for _ in 0..clients {
                let scoped =
                    super::outbound::scope_live_event(&manager.sessions, &cap, event.clone())
                        .await
                        .unwrap();
                assert!(Arc::ptr_eq(&event, &scoped));
                std::hint::black_box(scoped.socket_bytes(None).unwrap());
            }
            let (allocations, _, bytes) = crate::test_allocations::finish();
            if !timed {
                assert_eq!(allocations, clients, "one owned socket buffer per send");
            }
            println!("{label} clients={clients}: {allocations} allocations, {bytes} bytes");
        }
    }
}

#[test]
fn cancelled_compressed_send_fails_later_sends_closed() {
    let mut deflate = SocketDeflate::new();
    deflate.compress(b"first").expect("first");
    deflate.sent();
    deflate.compress(b"second").expect("second");
    // No `sent`: the sender was dropped after compressing, so the peer lacks this segment.
    deflate.compress(b"third").unwrap_err();
}

#[tokio::test]
async fn unauthorized_row_delta_subscriptions_keep_no_delta_state() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let (socket, mut client, server) = raw_socket_pair().await;
    let (sink, _) = socket.split();
    let cap = Cap::scoped("mine");
    let tx = WsTx::new(
        sink,
        &manager,
        &cap,
        manager.config_authority.root_generation(),
    );
    let subs = WsSubs::default();
    for n in 0..100 {
        assert!(
            handle_client_msg(
                ClientMsg::Sub {
                    name: format!("nope-{n}"),
                    row_delta: true,
                },
                &manager,
                &cap,
                &tx,
                &subs,
            )
            .await
        );
    }
    assert_eq!(tx.deltas.lock().unwrap().pane_count(), 0);
    assert!(subs.lock().await.is_empty());
    assert!(
        tokio::time::timeout(Duration::from_millis(50), client.next())
            .await
            .is_err(),
        "an unauthorized subscription sent a screen"
    );
    server.abort();
}

/// Queue a large raw frame the stalled peer has not read, so the next write blocks in flush.
async fn stall_writer(tx: &WsTx) {
    use futures::SinkExt;
    let mut writer = tx.lock().await;
    let filler = Message::Binary(vec![0; 16 * 1024 * 1024]);
    tokio::time::timeout(Duration::from_millis(100), writer.send(filler))
        .await
        .expect_err("the peer should not have read 16 MiB");
}

#[tokio::test]
async fn scroll_reply_cancelled_after_compression_still_arrives_once() {
    use crate::shared::socket_deflate::MessageInflater;
    use crate::shared::wire::event::Payload as P;
    use prost::Message as _;
    let manager = crate::application::test_application(crate::config::Config::default());
    let (socket, mut client, server) = raw_socket_pair().await;
    let (sink, _) = socket.split();
    let tx = WsTx::new(
        sink,
        &manager,
        &Cap::Root,
        manager.config_authority.root_generation(),
    )
    .with_deflate();
    stall_writer(&tx).await;
    let mut scrolls = ScrollReplies::new();
    scrolls.pending.push_back(PendingScroll {
        capture: tokio::spawn(async { Some(screen("a", 7)) }),
        ready: None,
        sending: None,
    });
    tokio::time::timeout(
        Duration::from_millis(100),
        scrolls.send_next(&tx, &Cap::Root),
    )
    .await
    .expect_err("the stalled peer should hold the reply");

    let mut inflater = MessageInflater::new(64 * 1024 * 1024);
    let mut frames = Vec::new();
    for _ in 0..2 {
        let frame = tokio::time::timeout(Duration::from_secs(20), client.next())
            .await
            .expect("socket response timed out")
            .unwrap()
            .unwrap();
        frames.push(frame.into_data());
    }
    assert_eq!(frames[0].len(), 16 * 1024 * 1024);
    let reply = inflater.inflate(&frames[1]).unwrap();
    let event = crate::shared::wire::Event::decode(reply.as_slice()).unwrap();
    assert!(matches!(event.payload, Some(P::Screen(s)) if s.seq == 7));
    assert!(scrolls.send_next(&tx, &Cap::Root).await);
    assert!(scrolls.pending.is_empty());

    send(
        &tx,
        &Cap::Root,
        &message(Event::Projects {
            projects: vec![],
            checkouts: vec![],
            revision: 0,
        }),
    )
    .await
    .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(20), client.next())
        .await
        .expect("socket response timed out")
        .unwrap()
        .unwrap();
    let after = inflater.inflate(&frame.into_data()).unwrap();
    let event = crate::shared::wire::Event::decode(after.as_slice()).unwrap();
    assert!(matches!(event.payload, Some(P::Projects(_))));
    server.abort();
}

#[tokio::test]
async fn broadcast_lag_close_gives_up_on_a_stalled_peer() {
    let socket = socket_pair().await;
    let (events, rx) = broadcast::channel(16);
    let subs = WsSubs::default();
    // Park the pump on the subscription lock while the peer stalls and the ring overflows.
    let parked = subs.lock().await;
    let pump = spawn_frame_pump(rx, socket.tx.clone(), subs.clone(), Cap::Root);
    events
        .send(message(Event::Screen {
            screen: screen("unsubscribed", 0),
        }))
        .ok()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    stall_writer(&socket.tx).await;
    for seq in 1..=32 {
        events
            .send(message(Event::Screen {
                screen: screen("unsubscribed", seq),
            }))
            .ok()
            .unwrap();
    }
    drop(parked);
    tokio::time::timeout(Duration::from_secs(20), pump)
        .await
        .expect("the lag close waited on a stalled peer")
        .unwrap();
    drop(socket);
}

fn notification(os: bool) -> crate::application::notifications::NotificationView {
    crate::application::notifications::NotificationView {
        id: 1,
        kind: crate::application::notifications::NotificationKind::TurnEnded,
        session: "a".into(),
        title: "a finished".into(),
        body: String::new(),
        persistent: false,
        in_app: true,
        os,
        at_ms: 0,
        task_id: String::new(),
        decision: None,
        about: Vec::new(),
        project: String::new(),
    }
}

/// Notifications reach root connections only, and only the most recently focused one
/// raises system notifications, so several open clients do not alert together.
#[tokio::test]
async fn only_the_focused_root_connection_raises_system_notifications() {
    use crate::shared::wire::event::Payload as P;
    let manager = crate::application::test_application(crate::config::Config::default());
    let mut focused = socket_pair_for(&manager).await;
    let mut other = socket_pair_for(&manager).await;
    let event = message(Event::Notification {
        notification: notification(true),
    });

    // Before any client reports focus, every connection may notify.
    send(&other.tx, &Cap::Root, &event).await.unwrap();
    assert!(matches!(receive(&mut other.client).await, P::Notification(n) if n.os));

    assert!(
        handle_client_msg(
            ClientMsg::Focus {
                focused: true,
                can_notify: true,
            },
            &manager,
            &Cap::Root,
            &focused.tx,
            &WsSubs::default(),
        )
        .await
    );
    send(&focused.tx, &Cap::Root, &event).await.unwrap();
    send(&other.tx, &Cap::Root, &event).await.unwrap();
    assert!(matches!(receive(&mut focused.client).await, P::Notification(n) if n.os));
    assert!(matches!(receive(&mut other.client).await, P::Notification(n) if !n.os && n.in_app));

    // A scoped grant never sees notifications and cannot claim system delivery.
    let agent = Cap::scoped("a");
    assert!(scope_event(&agent, event.clone()).await.is_none());
    assert!(
        scope_event(
            &agent,
            message(Event::Attention {
                pending: Vec::new()
            })
        )
        .await
        .is_none()
    );
    assert!(
        handle_client_msg(
            ClientMsg::Focus {
                focused: true,
                can_notify: true,
            },
            &manager,
            &agent,
            &other.tx,
            &WsSubs::default(),
        )
        .await
    );
    assert!(
        !manager
            .sessions
            .notifications()
            .delivers_os(other.tx.connection)
    );
}

/// Opening a session leaves its notices for the client's focus rule; dismissal clears
/// single entries, and a scoped grant cannot.
#[tokio::test]
async fn dismissing_clears_pending_notifications() {
    use crate::application::notifications::{NotificationDraft, NotificationKind};
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg::named("a")],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let notifications = manager.sessions.notifications().clone();
    let settings = crate::config::NotificationSettings::default();
    let raise = |kind, session: &str| {
        notifications
            .raise(
                &settings,
                NotificationDraft {
                    kind,
                    session: session.into(),
                    title: String::new(),
                    body: String::new(),
                    task_id: String::new(),
                    decision: None,
                    about: Vec::new(),
                    project: String::new(),
                },
            )
            .unwrap()
    };
    let input = raise(NotificationKind::NeedsInput, "a");
    let failed = raise(NotificationKind::TaskFailed, "b");
    let socket = socket_pair_for(&manager).await;
    let pending = |notifications: &crate::application::notifications::Notifications| {
        notifications
            .pending()
            .into_iter()
            .map(|view| view.session)
            .collect::<Vec<_>>()
    };

    let agent = Cap::scoped("a");
    let subs = WsSubs::default();
    handle_client_msg(
        ClientMsg::Sub {
            name: "a".into(),
            row_delta: false,
        },
        &manager,
        &agent,
        &socket.tx,
        &subs,
    )
    .await;
    handle_client_msg(
        ClientMsg::Dismiss {
            ids: vec![failed],
            session: None,
        },
        &manager,
        &agent,
        &socket.tx,
        &subs,
    )
    .await;
    assert_eq!(pending(&notifications), vec!["a", "b"]);

    handle_client_msg(
        ClientMsg::Sub {
            name: "a".into(),
            row_delta: false,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    )
    .await;
    assert_eq!(pending(&notifications), vec!["a", "b"]);

    handle_client_msg(
        ClientMsg::Dismiss {
            ids: vec![input, failed],
            session: None,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    )
    .await;
    assert!(notifications.pending().is_empty());
}

/// The bell latch gates needs-input notices, so seeing one must unlatch the bell, or an
/// open pane would notify once and never again.
#[tokio::test]
async fn dismissing_needs_input_clears_the_bell() {
    use crate::application::notifications::{NotificationDraft, NotificationKind};
    let manager = crate::application::test_application(crate::config::Config {
        sessions: vec![crate::config::SessionCfg::named("a")],
        ..Default::default()
    });
    manager.sessions.sync_from_config().await;
    let input = manager
        .sessions
        .notifications()
        .raise(
            &crate::config::NotificationSettings::default(),
            NotificationDraft {
                kind: NotificationKind::NeedsInput,
                session: "a".into(),
                title: String::new(),
                body: String::new(),
                task_id: String::new(),
                decision: None,
                about: Vec::new(),
                project: String::new(),
            },
        )
        .unwrap();
    let socket = socket_pair_for(&manager).await;
    let subs = WsSubs::default();

    // Dismissing a needs-input notice unlatches the bell, so the next bell notifies.
    manager.sessions.set_bell_for_test("a", true).await;
    handle_client_msg(
        ClientMsg::Dismiss {
            ids: vec![input],
            session: None,
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    )
    .await;
    assert!(manager.sessions.notifications().pending().is_empty());
    assert!(!manager.sessions.bell_for_test("a").await);

    // A session dismissal clears its bell even with no notice (needs-input turned off).
    manager.sessions.set_bell_for_test("a", true).await;
    handle_client_msg(
        ClientMsg::Dismiss {
            ids: Vec::new(),
            session: Some("a".into()),
        },
        &manager,
        &Cap::Root,
        &socket.tx,
        &subs,
    )
    .await;
    assert!(!manager.sessions.bell_for_test("a").await);
}

#[tokio::test]
async fn watched_folders_report_changes_to_clients_that_can_browse() {
    use crate::shared::wire::{self, client_message::Payload as C};
    use futures::SinkExt;
    use prost::Message as _;

    for (cap, browses) in [(Cap::Root, true), (Cap::scoped("a"), false)] {
        let manager = crate::application::test_application(crate::config::Config::default());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap().to_owned();
        let init = crate::test_support::git()
            .arg("-C")
            .arg(&path)
            .args(["init", "-q"])
            .status();
        assert!(init.unwrap().success());
        let (socket, mut client, server) = raw_socket_pair().await;
        let (tx, rx) = socket.split();
        let mut intake = CommandIntake {
            tx: WsTx::new(
                tx,
                &manager,
                &cap,
                manager.config_authority.root_generation(),
            ),
            rx,
            subs: WsSubs::default(),
            auth_changes: manager.config_authority.auth_changes(),
            scrolls: ScrollReplies::new(),
            watcher: super::watch::FileWatcher::default(),
        };
        let driving = tokio::spawn(async move {
            let (_closed, mut closing) = tokio::sync::watch::channel(false);
            intake.run(&manager, &cap, &mut closing).await
        });
        let request = wire::ClientMessage {
            payload: Some(C::Watch(wire::WatchReq {
                directories: vec![path.clone()],
                files: Vec::new(),
                checkouts: vec![path.clone()],
            })),
        };
        client
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                request.encode_to_vec(),
            ))
            .await
            .unwrap();
        if browses {
            let armed = next_files_changed(&mut client).await;
            assert_eq!((armed.armed, armed.changed), (vec![path.clone()], vec![]));
            let started = std::time::Instant::now();
            for name in ["x", "y"] {
                std::fs::write(dir.path().join(name), "1").unwrap();
            }
            let changed = next_files_changed(&mut client).await;
            assert_eq!(
                (changed.armed, changed.changed),
                (vec![], vec![path.clone()])
            );
            // The checkout arms or reports in whichever of these messages it made.
            let mut seen = [armed.armed_checkouts, changed.armed_checkouts].concat();
            let mut edits = [armed.changed_checkouts, changed.changed_checkouts].concat();
            while seen.is_empty() || edits.is_empty() {
                if edits.is_empty() {
                    std::fs::write(dir.path().join("z"), "1").unwrap();
                }
                let next = next_files_changed(&mut client).await;
                seen.extend(next.armed_checkouts);
                edits.extend(next.changed_checkouts);
            }
            assert!(seen.iter().chain(&edits).all(|each| *each == path));
            // The previous report was just sent, so this one waits its turn.
            assert!(started.elapsed() > Duration::from_secs(1));
        } else {
            let silent = tokio::time::timeout(Duration::from_millis(600), client.next()).await;
            assert!(silent.is_err(), "a scoped client got {silent:?}");
        }
        client.close(None).await.unwrap();
        tokio::time::timeout(Duration::from_secs(20), driving)
            .await
            .unwrap()
            .unwrap();
        server.abort();
    }
}

async fn next_files_changed(client: &mut ClientSocket) -> crate::shared::wire::FilesChanged {
    use crate::shared::wire;
    use prost::Message as _;
    let message = tokio::time::timeout(Duration::from_secs(20), client.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let event = wire::Event::decode(message.into_data().as_ref()).unwrap();
    let Some(wire::event::Payload::FilesChanged(files)) = event.payload else {
        panic!("expected a file report, got {event:?}");
    };
    files
}

#[tokio::test(start_paused = true)]
async fn an_idle_socket_gets_a_heartbeat_even_on_a_scoped_grant() {
    use crate::shared::wire::event::Payload as P;
    use prost::Message as _;
    let mut socket = socket_pair().await;
    let (_events, rx) = broadcast::channel(4);
    let started = tokio::time::Instant::now();
    let _pump = spawn_frame_pump(rx, socket.tx.clone(), WsSubs::default(), Cap::scoped("a"));
    // Paused time jumps straight to the heartbeat; the timeout only bounds a failure.
    let frame = tokio::time::timeout(HEARTBEAT_IDLE * 2, socket.client.next())
        .await
        .expect("an idle socket gets a heartbeat")
        .unwrap()
        .unwrap();
    let tokio_tungstenite::tungstenite::Message::Binary(bytes) = frame else {
        panic!("expected binary event")
    };
    let event = crate::shared::wire::Event::decode(bytes.as_slice()).unwrap();
    assert!(matches!(event.payload, Some(P::Heartbeat(_))));
    assert!(started.elapsed() >= HEARTBEAT_IDLE);
}

#[tokio::test(start_paused = true)]
async fn intake_closes_a_socket_that_sends_nothing_for_the_receive_deadline() {
    let manager = crate::application::test_application(crate::config::Config::default());
    let (socket, _client, _server) = raw_socket_pair().await;
    let (tx, rx) = socket.split();
    let mut intake = CommandIntake {
        tx: WsTx::new(
            tx,
            &manager,
            &Cap::Root,
            manager.config_authority.root_generation(),
        ),
        rx,
        subs: WsSubs::default(),
        auth_changes: manager.config_authority.auth_changes(),
        scrolls: ScrollReplies::new(),
        watcher: super::watch::FileWatcher::default(),
    };
    let running = manager.clone();
    let driving = tokio::spawn(async move {
        let (_closed, mut closing) = tokio::sync::watch::channel(false);
        intake.run(&running, &Cap::Root, &mut closing).await;
    });
    tokio::time::sleep(RECEIVE_DEADLINE.saturating_sub(Duration::from_secs(1))).await;
    assert!(
        !driving.is_finished(),
        "a quiet peer keeps its socket until the deadline"
    );
    tokio::time::timeout(Duration::from_secs(2), driving)
        .await
        .expect("a silent peer's intake ends at the deadline")
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_command_that_waits_past_the_receive_deadline_does_not_close_a_live_socket() {
    use crate::shared::wire::{self, client_message::Payload as C};
    use futures::SinkExt;
    use prost::Message as _;
    let manager = crate::application::test_application(crate::config::Config::default());
    // An exclusive session operation holds the scoped Resize below in admission.
    let mut hold = Box::pin(
        manager
            .sessions
            .session_operation(std::future::pending::<()>()),
    );
    assert!(futures::poll!(hold.as_mut()).is_pending());
    let cap = Cap::scoped("a");
    let (socket, mut client, _server) = raw_socket_pair().await;
    let (tx, rx) = socket.split();
    let mut intake = CommandIntake {
        tx: WsTx::new(
            tx,
            &manager,
            &cap,
            manager.config_authority.root_generation(),
        ),
        rx,
        subs: WsSubs::default(),
        auth_changes: manager.config_authority.auth_changes(),
        scrolls: ScrollReplies::new(),
        watcher: super::watch::FileWatcher::default(),
    };
    let (running, running_cap) = (manager.clone(), cap.clone());
    let driving = tokio::spawn(async move {
        let (_closed, mut closing) = tokio::sync::watch::channel(false);
        intake.run(&running, &running_cap, &mut closing).await;
    });
    let frame = |payload| {
        tokio_tungstenite::tungstenite::Message::Binary(
            wire::ClientMessage {
                payload: Some(payload),
            }
            .encode_to_vec(),
        )
    };
    let resize = C::Resize(wire::ResizeReq {
        name: Some("a".into()),
        cols: Some(80),
        rows: Some(24),
    });
    client.send(frame(resize)).await.unwrap();
    // The peer keeps acknowledging while its command waits; the frame queues in intake.
    client
        .send(frame(C::Ack(wire::AckReq { messages: 0 })))
        .await
        .unwrap();
    tokio::time::sleep(RECEIVE_DEADLINE + Duration::from_secs(10)).await;
    drop(hold);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !driving.is_finished(),
        "frames that queued during a command count before the deadline"
    );
    tokio::time::timeout(RECEIVE_DEADLINE * 2, driving)
        .await
        .expect("a peer silent after the command still closes")
        .unwrap();
}
