//! Daemon event wire projection and shared Protobuf encoding.
use crate::application::notifications::NotificationView;
use crate::application::{Event, EventMessage};
use crate::flows::decisions::Reference;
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

/// Explicit: a reference also holds what only the daemon uses, and the wire takes no unknown
/// field.
pub(super) fn link(reference: Reference) -> wire::FlowLink {
    wire::FlowLink {
        kind: reference.kind.as_str().to_owned(),
        id: reference.id,
        label: reference.label,
    }
}

/// A notification for the socket's `notification` and `attention` and the Inbox's alerts.
pub(super) fn notification(view: NotificationView) -> anyhow::Result<wire::Notification> {
    Ok(wire::Notification {
        id: view.id,
        kind: project(view.kind)?,
        session: view.session,
        title: view.title,
        body: view.body,
        persistent: view.persistent,
        in_app: view.in_app,
        os: view.os,
        at_ms: view.at_ms,
        task_id: view.task_id,
        decision: view.decision,
        about: view.about.into_iter().map(link).collect(),
        project: view.project,
    })
}

impl Event {
    /// Uncompressed socket bytes per event kind; `websocket-bytes` counts wire bytes.
    pub(crate) fn perf_bytes_lane(&self) -> &'static str {
        match self {
            Self::Screen { .. } => "websocket-event-bytes-screen",
            Self::Sessions { .. } => "websocket-event-bytes-sessions",
            Self::SessionTitles { .. } => "websocket-event-bytes-session-titles",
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
            | Self::CommandFailed { .. }
            | Self::FlowsChanged { .. }
            | Self::RunsChanged { .. }
            | Self::InboxChanged { .. } => "websocket-event-bytes-other",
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
                Self::SessionTitles { titles } => Payload::SessionTitles(wire::SessionTitles {
                    titles: titles
                        .iter()
                        .map(|t| wire::SessionTitle {
                            name: t.name.clone(),
                            run_id: t.run_id,
                            title: t.title.clone(),
                        })
                        .collect(),
                }),
                Self::Projects {
                    projects,
                    checkouts,
                    revision,
                } => Payload::Projects(projects_reply(projects, checkouts, *revision)?),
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
                Self::Notification { notification: view } => {
                    Payload::Notification(notification(view.clone())?)
                }
                Self::Attention { pending } => Payload::Attention(wire::Attention {
                    pending: pending
                        .iter()
                        .cloned()
                        .map(notification)
                        .collect::<anyhow::Result<_>>()?,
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
                Self::FlowsChanged { projects } => Payload::Flows(wire::FlowsChanged {
                    projects: projects.clone(),
                }),
                Self::RunsChanged { runs } => {
                    Payload::Runs(wire::RunsChanged { runs: runs.clone() })
                }
                Self::InboxChanged { open_decisions } => Payload::Inbox(wire::InboxChanged {
                    open_decisions: *open_decisions,
                }),
            }),
        })
    }
}

/// The project catalog for the `projects` push and `GET /api/projects`.
pub(super) fn projects_reply(
    projects: &[crate::application::projects::ProjectView],
    checkouts: &[crate::application::worktrees::ProjectCheckouts],
    revision: u64,
) -> anyhow::Result<wire::ProjectsReply> {
    Ok(wire::ProjectsReply {
        revision,
        projects: project(projects)?,
        checkouts: checkouts
            .iter()
            .map(|entry| wire::ProjectCheckouts {
                project: entry.project.clone(),
                worktrees: entry.worktrees.iter().cloned().map(worktree_view).collect(),
            })
            .collect(),
    })
}

/// An inspected checkout; recovery fields stay in durable records.
pub(super) fn worktree_view(view: crate::application::worktrees::WorktreeView) -> wire::Worktree {
    wire::Worktree {
        branch: view.branch,
        head: view.head,
        attachments: view.attachments,
        ..worktree_reply(view.worktree)
    }
}

/// Public state retains phase/error wording; structured relocation intent is storage-only.
pub(super) fn worktree_reply(worktree: crate::worktrees::Worktree) -> wire::Worktree {
    wire::Worktree {
        id: worktree.id,
        project_id: worktree.project_id,
        name: worktree.name,
        path: worktree.path,
        repository: worktree.repository,
        managed: worktree.managed,
        initial_branch: worktree.initial_branch,
        base: worktree.base,
        phase: worktree.phase.to_string(),
        error: worktree.error,
        ..Default::default()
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
