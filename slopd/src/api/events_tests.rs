use super::*;
use crate::session::ScreenView;

#[test]
fn event_message_reuses_its_encoded_protobuf() {
    let event = EventMessage::new(Event::Usage {
        usage: Default::default(),
    });
    let first = event.encoded().unwrap();
    let second = event.encoded().unwrap();

    assert!(Arc::ptr_eq(&first, &second));
    assert!(matches!(
        <crate::shared::wire::Event as prost::Message>::decode(first.as_ref())
            .unwrap()
            .payload,
        Some(crate::shared::wire::event::Payload::Usage(_))
    ));
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "one case per event")]
async fn every_event_encodes_its_protobuf_payload() {
    let screen = ScreenView::default();
    // Exercise the production encoder, including its Serde-to-Protobuf projections.
    let events = [
        (
            Event::Capabilities {
                capabilities: crate::runtime::capabilities(false).await,
            },
            "capabilities",
        ),
        (
            Event::Sessions {
                sessions: Vec::new(),
            },
            "sessions",
        ),
        (
            Event::Projects {
                projects: Vec::new(),
                checkouts: Vec::new(),
                revision: 0,
            },
            "projects",
        ),
        (
            Event::Library {
                library: Vec::new(),
            },
            "library",
        ),
        (Event::Screen { screen }, "screen"),
        (
            Event::Clipboard {
                name: "agent".into(),
                run_id: 7,
                text: "copy λ".into(),
            },
            "clipboard",
        ),
        (
            Event::Usage {
                usage: Default::default(),
            },
            "usage",
        ),
        (
            Event::Audio {
                audio: Default::default(),
            },
            "audio",
        ),
        (
            Event::Jukebox {
                jukebox: Default::default(),
            },
            "jukebox",
        ),
        (
            Event::ClientPreferencesChanged { revision: 1 },
            "client_preferences_changed",
        ),
        (
            Event::Notification {
                notification: notification_view(),
            },
            "notification",
        ),
        (
            Event::Attention {
                pending: vec![notification_view()],
            },
            "attention",
        ),
        (
            Event::FilesChanged {
                files: report("/a", "/b", "/c"),
                checkouts: report("/d", "/e", "/f"),
            },
            "files_changed",
        ),
        (
            Event::SessionTitles {
                titles: vec![crate::session::SessionTitle {
                    name: "agent".into(),
                    run_id: 3,
                    title: "⠙ Working".into(),
                    host: false,
                }],
            },
            "session_titles",
        ),
        (Event::Heartbeat, "heartbeat"),
        (
            Event::FlowsChanged {
                projects: vec!["p".into()],
            },
            "flows",
        ),
        (
            Event::RunsChanged {
                runs: vec!["r".into()],
            },
            "runs",
        ),
        (Event::InboxChanged { open_decisions: 2 }, "inbox"),
        (
            Event::CommandFailed {
                session: "agent".into(),
                action: "image",
                message: "image import storage is full".into(),
            },
            "command_failed",
        ),
    ];

    for (event, expected) in events {
        use crate::shared::wire::{Event as WireEvent, event::Payload};
        let bytes = EventMessage::new(event).encoded().unwrap();
        let payload = WireEvent::decode(bytes.as_ref()).unwrap().payload.unwrap();
        let actual = match payload {
            Payload::Flows(flows) => {
                assert_eq!(flows.projects, ["p"]);
                "flows"
            }
            Payload::Runs(runs) => {
                assert_eq!(runs.runs, ["r"]);
                "runs"
            }
            Payload::Inbox(inbox) => {
                assert_eq!(inbox.open_decisions, 2);
                "inbox"
            }
            Payload::Capabilities(caps) => {
                assert!(caps.shared_audio_transport);
                "capabilities"
            }
            Payload::Sessions(_) => "sessions",
            Payload::SessionTitles(titles) => {
                let title = &titles.titles[0];
                assert_eq!(
                    (title.name.as_str(), title.run_id, title.title.as_str()),
                    ("agent", 3, "⠙ Working")
                );
                "session_titles"
            }
            Payload::Projects(_) => "projects",
            Payload::Library(_) => "library",
            Payload::Screen(_) => "screen",
            Payload::Clipboard(_) => "clipboard",
            Payload::Usage(_) => "usage",
            Payload::Audio(_) => "audio",
            Payload::Jukebox(_) => "jukebox",
            Payload::ClientPreferencesChanged(_) => "client_preferences_changed",
            Payload::Notification(notification) => {
                assert_eq!(notification.kind, "needs_input");
                assert!(notification.persistent && notification.os);
                let link = &notification.about[0];
                assert_eq!(
                    (link.kind.as_str(), link.id.as_str(), link.label.as_str()),
                    ("card", "SW-1", "Fix it")
                );
                "notification"
            }
            Payload::Attention(attention) => {
                assert_eq!(attention.pending.len(), 1);
                "attention"
            }
            Payload::FilesChanged(files) => {
                assert_eq!(
                    (files.armed, files.changed, files.lost),
                    (vec!["/a".into()], vec!["/b".into()], vec!["/c".into()])
                );
                assert_eq!(
                    (
                        files.armed_checkouts,
                        files.changed_checkouts,
                        files.lost_checkouts
                    ),
                    (vec!["/d".into()], vec!["/e".into()], vec!["/f".into()])
                );
                "files_changed"
            }
            Payload::Heartbeat(_) => "heartbeat",
            Payload::CommandFailed(failed) => {
                assert_eq!(
                    (failed.session.as_str(), failed.action.as_str()),
                    ("agent", "image")
                );
                assert_eq!(failed.message, "image import storage is full");
                "command_failed"
            }
        };
        assert_eq!(actual, expected);
    }
}

fn report(armed: &str, changed: &str, lost: &str) -> crate::files::watch::Report {
    crate::files::watch::Report {
        armed: [armed.to_owned()].into(),
        changed: [changed.to_owned()].into(),
        lost: [lost.to_owned()].into(),
    }
}

fn notification_view() -> crate::application::notifications::NotificationView {
    crate::application::notifications::NotificationView {
        id: 7,
        kind: crate::application::notifications::NotificationKind::NeedsInput,
        session: "agent".into(),
        title: "agent needs input".into(),
        body: String::new(),
        persistent: true,
        in_app: true,
        os: true,
        at_ms: 1,
        task_id: String::new(),
        decision: None,
        // A card that was found: its stable ID stays in the daemon.
        about: vec![crate::flows::decisions::Reference {
            label: "Fix it".into(),
            card: "3a7e059e".into(),
            ..crate::flows::decisions::Reference::new(
                crate::flows::decisions::RefKind::Card,
                "SW-1",
            )
        }],
        project: "p1".into(),
    }
}
