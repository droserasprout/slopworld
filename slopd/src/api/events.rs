//! Daemon event wire projection and shared Protobuf encoding.
use crate::application::{Event, EventMessage};
use crate::session::ScreenView;
use crate::shared::wire;
use prost::Message;
use std::sync::Arc;

impl EventMessage {
    /// The socket owns its binary message. A socket-local screen projection (a row
    /// delta) or a traced frame needs a private encoding; others share one.
    pub(crate) fn socket_bytes(
        &self,
        projected: Option<wire::ScreenView>,
    ) -> anyhow::Result<Vec<u8>> {
        let screen = match (projected, self.event()) {
            (Some(screen), _) => Some(screen),
            (None, Event::Screen { screen }) if !screen.input_timings.is_empty() => {
                Some(wire::ScreenView::from(screen))
            }
            _ => None,
        };
        if let Some(mut screen) = screen {
            if !screen.input_timings.is_empty() {
                let at = crate::latency::now();
                for timing in &mut screen.input_timings {
                    timing.send_us = at;
                }
            }
            return Ok(wire::Event {
                payload: Some(wire::event::Payload::Screen(screen)),
            }
            .encode_to_vec());
        }
        self.encoded()
            .map(|bytes| bytes.to_vec())
            .map_err(anyhow::Error::msg)
    }

    pub(crate) fn encoded(&self) -> Result<Arc<[u8]>, String> {
        self.encode_with(|event| {
            let _perf = crate::perf::timer("websocket-serialize");
            event
                .to_protobuf()
                .map(|event| Arc::from(event.encode_to_vec()))
                .map_err(|error| error.to_string())
        })
    }
}

fn project<T: serde::de::DeserializeOwned>(value: impl serde::Serialize) -> anyhow::Result<T> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}
impl Event {
    /// Uncompressed socket bytes per event kind; `websocket-bytes` counts wire bytes.
    pub(crate) fn perf_bytes_lane(&self) -> &'static str {
        match self {
            Self::Screen { .. } => "websocket-event-bytes-screen",
            Self::Sessions { .. } => "websocket-event-bytes-sessions",
            Self::Capabilities { .. }
            | Self::Projects { .. }
            | Self::Library { .. }
            | Self::Clipboard { .. }
            | Self::Usage { .. }
            | Self::Audio { .. }
            | Self::Jukebox { .. }
            | Self::ClientPreferencesChanged { .. }
            | Self::Notification { .. }
            | Self::Attention { .. }
            | Self::FilesChanged { .. }
            | Self::Heartbeat
            | Self::CommandFailed { .. } => "websocket-event-bytes-other",
        }
    }

    pub(crate) fn to_protobuf(&self) -> anyhow::Result<wire::Event> {
        use wire::event::Payload;
        Ok(wire::Event {
            payload: Some(match self {
                Self::Screen { screen } => Payload::Screen(screen.into()),
                Self::Capabilities { capabilities } => {
                    Payload::Capabilities(project(capabilities)?)
                }
                Self::Sessions { sessions } => Payload::Sessions(wire::SessionsReply {
                    sessions: project(sessions)?,
                }),
                Self::Projects { projects } => Payload::Projects(wire::ProjectsReply {
                    projects: project(projects)?,
                }),
                Self::Library { library } => Payload::Library(wire::LibraryReply {
                    library: project(library)?,
                }),
                Self::Clipboard { name, run_id, text } => {
                    Payload::Clipboard(wire::ClipboardWrite {
                        name: name.clone(),
                        run_id: *run_id,
                        text: text.clone(),
                    })
                }
                Self::Usage { usage } => Payload::Usage(project(usage)?),
                Self::Audio { audio } => Payload::Audio(project(audio)?),
                Self::Jukebox { jukebox } => Payload::Jukebox(project(jukebox)?),
                Self::ClientPreferencesChanged { revision } => {
                    Payload::ClientPreferencesChanged(wire::ClientPreferencesChanged {
                        revision: *revision,
                    })
                }
                Self::Notification { notification } => {
                    Payload::Notification(project(notification)?)
                }
                Self::Attention { pending } => Payload::Attention(wire::Attention {
                    pending: project(pending)?,
                }),
                Self::FilesChanged { files, checkouts } => {
                    Payload::FilesChanged(wire::FilesChanged {
                        armed: files.armed.iter().cloned().collect(),
                        changed: files.changed.iter().cloned().collect(),
                        lost: files.lost.iter().cloned().collect(),
                        armed_checkouts: checkouts.armed.iter().cloned().collect(),
                        changed_checkouts: checkouts.changed.iter().cloned().collect(),
                        lost_checkouts: checkouts.lost.iter().cloned().collect(),
                    })
                }
                Self::Heartbeat => Payload::Heartbeat(wire::Heartbeat {}),
                Self::CommandFailed {
                    session,
                    action,
                    message,
                } => Payload::CommandFailed(wire::CommandFailed {
                    session: session.clone(),
                    action: (*action).to_string(),
                    message: message.clone(),
                }),
            }),
        })
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;

impl From<&ScreenView> for wire::ScreenView {
    fn from(s: &ScreenView) -> Self {
        Self {
            input_timings: s.input_timings.clone(),
            name: s.name.clone(),
            seq: s.seq,
            cols: Some(s.cols.into()),
            rows: Some(s.rows.into()),
            cx: s.cx.into(),
            cy: s.cy.into(),
            off: s.off,
            history: Some(s.history),
            scrolled: s.scrolled,
            cursor_shape: s.cursor_shape.into(),
            cursor_blink: Some(s.cursor_blink),
            app_mouse: s.app_mouse,
            app_drag: s.app_drag,
            alt_screen: s.alt_screen,
            title: s.title.clone(),
            request_id: s.request_id,
            lines: s.lines.iter().map(|s| s.to_string()).collect(),
            base_seq: None,
            shift: 0,
            delta_rows: Vec::new(),
        }
    }
}
