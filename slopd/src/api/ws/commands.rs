//! Socket command authorization and dispatch into manager operations.
//! The connection owns scroll admission; manager services own session and playback policy.

use crate::application::{Event, EventMessage};
use crate::credentials::{Cap, Level};
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::App;
use super::super::types::{
    AudioReq, ClientMsg, KeysReq, MouseReq, PastePromptReq, PasteReq, ResizeReq,
};
use super::{WsSubs, WsTx, send};

/// Handle one client message. Ignore unauthorized messages without a response.
/// A failed direct response indicates a closed socket and tells the caller to stop reading.
#[cfg(test)]
pub(super) async fn handle_client_msg(
    cm: ClientMsg,
    m: &App,
    cap: &Cap,
    tx: &WsTx,
    subs: &WsSubs,
) -> bool {
    handle_client_msg_until(cm, m, cap, tx, subs, std::future::pending()).await
}

pub(super) async fn handle_client_msg_until(
    cm: ClientMsg,
    m: &App,
    cap: &Cap,
    tx: &WsTx,
    subs: &WsSubs,
    disconnected: impl std::future::Future<Output = ()>,
) -> bool {
    let admitted = AtomicBool::new(false);
    let mut changes = m.config_authority.auth_changes();
    let dispatch = dispatch_client_msg(cm, m, cap, tx, subs, &admitted);
    tokio::pin!(dispatch);
    tokio::select! {
        biased;
        () = async {
            tokio::select! {
                _ = super::auth_invalidated(&mut changes, cap) => {},
                () = disconnected => {},
            }
        } => {
            // Waiting for admission is disposable. Once admitted, keep the future
            // and its guards alive through effects and their owned cleanup.
            if admitted.load(Ordering::Relaxed) { dispatch.await } else { false }
        }
        result = &mut dispatch => result,
    }
}

pub(super) async fn dispatch_client_msg(
    cm: ClientMsg,
    m: &App,
    cap: &Cap,
    tx: &WsTx,
    subs: &WsSubs,
    admitted: &AtomicBool,
) -> bool {
    if !tx.is_valid(cap) {
        return false;
    }
    if let ClientMsg::Sub { name, row_delta } = cm {
        return handle_sub(name, row_delta, m, cap, tx, subs, admitted).await;
    }
    let cm = match handle_connection_msg(cm, m, cap, tx, subs).await {
        Ok(()) => return true,
        Err(cm) => cm,
    };
    let trace = match &cm {
        ClientMsg::Keys(r) => crate::latency::InputTrace::begin(&r.trace_id),
        ClientMsg::Mouse(r) => crate::latency::InputTrace::begin(&r.trace_id),
        ClientMsg::Paste(r) => crate::latency::InputTrace::begin(&r.trace_id),
        _ => None,
    };
    // Root input bypasses unrelated worker lifecycle operations. Protect its target
    // directly so unrelated session removal does not stall socket intake.
    let terminal_name = match &cm {
        ClientMsg::Keys(req) => Some(&req.name),
        ClientMsg::Mouse(req) => Some(&req.name),
        ClientMsg::Paste(req) => Some(&req.name),
        ClientMsg::Resize(req) => Some(&req.name),
        _ => None,
    };
    let terminal_guard = if cap.may_create() {
        if let Some(name) = terminal_name {
            let Some(guard) = m.sessions.terminal_input_guard(name).await else {
                return true;
            };
            Some(guard)
        } else {
            None
        }
    } else {
        None
    };
    let shared = matches!(
        &cm,
        ClientMsg::Keys(_)
            | ClientMsg::Resize(_)
            | ClientMsg::Mouse(_)
            | ClientMsg::Paste(_)
            | ClientMsg::PastePrompt(_)
    );
    let mut audio_reply = None;
    let mut failure = None;
    let operation = async {
        // Terminal and shared commands start only after their guard is held; Audio needs none.
        if !tx.is_valid(cap) {
            return false;
        }
        admitted.store(true, Ordering::Relaxed);
        match cm {
            ClientMsg::Redraw { cols, rows } => handle_redraw(m, cap, cols.zip(rows)),
            ClientMsg::Unsub { name } => handle_unsub(name, m, tx, subs).await,
            ClientMsg::Keys(req) => handle_keys(req, m, cap, tx).await,
            ClientMsg::Resize(req) => handle_resize(req, m, cap, tx).await,
            // Scroll and watch requests are intercepted by socket intake, so captures and
            // filesystem work run in their own lanes without stopping it.
            ClientMsg::Sub { .. }
            | ClientMsg::Scroll(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::Dismiss { .. }
            | ClientMsg::Ack { .. }
            | ClientMsg::TerminalColors(_)
            | ClientMsg::Watch { .. } => {}
            ClientMsg::Mouse(req) => handle_mouse(req, m, cap).await,
            ClientMsg::Paste(req) => failure = handle_paste(req, m, cap, tx).await,
            ClientMsg::PastePrompt(req) => failure = handle_prompt(req, m, cap, tx).await,
            ClientMsg::Audio(req) => {
                audio_reply = handle_audio(req, m, cap).await;
            }
        }
        true
    };
    let operation = crate::latency::CURRENT.scope(trace, operation);
    let handled = if let Some(terminal) = &terminal_guard {
        // Reuse this guard rather than queue a second read behind a pending terminal writer.
        Box::pin(terminal.scope(operation)).await
    } else if shared {
        Box::pin(m.sessions.session_read_operation(operation)).await
    } else {
        // Audio: music serializes through its own FIFO and host launch/stop takes the boundary
        // itself. Holding the exclusive boundary would stall sessions through ncspot startup.
        Box::pin(operation).await
    };
    if let Some(audio) = audio_reply {
        // Acknowledgments and validation errors belong to the requesting client.
        // A lost acknowledgement requires a fresh connection and handoff.
        return send(tx, cap, &EventMessage::new(Event::Audio { audio }))
            .await
            .is_ok();
    }
    if let Some(failure) = failure {
        // Sent after the guard is released, like the audio reply: a slow socket must not hold it.
        return handled && send(tx, cap, &EventMessage::new(failure)).await.is_ok();
    }
    handled
}

/// Commands that only update connection state or schedule background work. They must
/// not block intake behind an unrelated lifecycle transaction. Returns any other command.
async fn handle_connection_msg(
    cm: ClientMsg,
    m: &App,
    cap: &Cap,
    tx: &WsTx,
    subs: &WsSubs,
) -> Result<(), ClientMsg> {
    match cm {
        ClientMsg::Unsub { name } => {
            tx.set_row_delta(&name, false);
            handle_unsub(name, m, tx, subs).await;
        }
        ClientMsg::Redraw { cols, rows } => handle_redraw(m, cap, cols.zip(rows)),
        // Notifications are root-only, like the events that carry them.
        ClientMsg::Focus {
            focused,
            can_notify,
        } => {
            if cap.may_create() {
                m.sessions
                    .notifications()
                    .focus(tx.connection, focused, can_notify);
            }
        }
        ClientMsg::Dismiss { ids, session } => {
            if cap.may_create() {
                handle_dismiss(m, &ids, session).await;
            }
        }
        ClientMsg::Ack { messages } => tx.window.ack(messages),
        ClientMsg::TerminalColors(colors) => {
            if cap.may_create() {
                m.sessions.tmux.set_terminal_colors(colors).await;
            }
        }
        other => return Err(other),
    }
    Ok(())
}

/// Seeing a session's notices also sees its bell: the latch is what lets the next bell
/// raise a new needs-input notice, so it must not outlive the notice it raised.
async fn handle_dismiss(m: &App, ids: &[u64], session: Option<String>) {
    use crate::application::notifications::NotificationKind;
    let removed = m.sessions.notifications().dismiss(ids, session.as_deref());
    let mut rung: Vec<String> = removed
        .into_iter()
        .filter(|view| view.kind == NotificationKind::NeedsInput)
        .map(|view| view.session)
        .chain(session)
        .collect();
    rung.sort_unstable();
    rung.dedup();
    for name in rung {
        m.sessions.clear_bell(&name).await;
    }
}

fn handle_redraw(m: &App, cap: &Cap, shape: Option<(u16, u16)>) {
    // A panel refresh reaches every live tmux session, so it is deliberately root-only. A
    // scoped grant must never be able to cause work or visible flicker in sessions it cannot
    // see.
    if cap.may_create() {
        m.sessions.request_redraw(shape);
    }
}

async fn handle_sub(
    name: String,
    row_delta: bool,
    m: &App,
    cap: &Cap,
    tx: &WsTx,
    subs: &WsSubs,
    admitted: &AtomicBool,
) -> bool {
    let snapshot = async {
        if !tx.is_valid(cap) || !m.sessions.terminal_cap_ok(cap, &name, Level::Ro).await {
            return None;
        }
        admitted.store(true, Ordering::Relaxed);
        // Delta state is per pane and lives as long as the socket, so only an
        // authorized subscription may create it. Restart it before the snapshot below.
        tx.set_row_delta(&name, row_delta);
        subs.lock()
            .await
            .insert(name.clone(), m.sessions.watching(&name));
        m.sessions.clear_bell(&name).await;
        // Pending notices stay: a subscription is a visible pane, not a seen one. The
        // client dismisses them when the user focuses the session.
        m.sessions.screen(&name).await
    };
    let screen = if cap.may_create() {
        let Some(terminal) = m.sessions.terminal_input_guard(&name).await else {
            return true;
        };
        terminal.scope(snapshot).await
    } else {
        m.sessions.session_read_operation(snapshot).await
    };
    // Socket backpressure must not hold the session boundary.
    if let Some(s) = screen {
        return send(tx, cap, &EventMessage::new(Event::Screen { screen: s }))
            .await
            .is_ok();
    }
    true
}

async fn handle_unsub(name: String, m: &App, tx: &WsTx, subs: &WsSubs) {
    // A connection that stops watching no longer keeps other viewers from sizing it.
    m.sessions.release_terminal_size(&name, tx.connection);
    subs.lock().await.remove(&name);
}

async fn handle_keys(req: KeysReq, m: &App, cap: &Cap, tx: &WsTx) {
    if !m.sessions.terminal_cap_ok(cap, &req.name, Level::Rw).await {
        return;
    }
    if let Some(run_id) = req.run_id
        && !m.sessions.input_run_current(&req.name, run_id).await
    {
        return;
    }
    m.sessions.claim_terminal_size(&req.name, tx.connection);
    m.sessions.send_keys(&req.name, req.keys, req.literal).await;
    m.sessions.input_reached(&req.name).await;
}

async fn handle_resize(req: ResizeReq, m: &App, cap: &Cap, tx: &WsTx) {
    if !m.sessions.terminal_cap_ok(cap, &req.name, Level::Rw).await {
        return;
    }
    // Viewing alone never resizes a terminal another connection is typing in.
    if !m.sessions.may_resize_terminal(&req.name, tx.connection) {
        return;
    }
    if let Err(e) = m.sessions.resize(&req.name, req.cols, req.rows).await {
        tracing::debug!("resize: {e:#}");
    }
}

async fn handle_mouse(req: MouseReq, m: &App, cap: &Cap) {
    if !m.sessions.terminal_cap_ok(cap, &req.name, Level::Rw).await {
        return;
    }
    let Some(action) = crate::emu::MouseAction::parse(&req.action) else {
        tracing::debug!("unknown mouse action: {}", req.action);
        return;
    };
    let ev = crate::emu::MouseInput {
        action,
        button: req.button,
        col: req.col,
        row: req.row,
    };
    m.sessions.send_mouse(&req.name, ev, req.count).await;
}

/// A paste or prompt insert has no reply of its own, so a failure is returned as the event the
/// requesting socket receives; the pane shows its message.
async fn handle_paste(req: PasteReq, m: &App, cap: &Cap, tx: &WsTx) -> Option<Event> {
    if !m.sessions.terminal_cap_ok(cap, &req.name, Level::Rw).await {
        return None;
    }
    // A paste from a previous run belongs to a screen the user no longer sees.
    if let Some(run_id) = req.run_id
        && !m.sessions.input_run_current(&req.name, run_id).await
    {
        return None;
    }
    m.sessions.claim_terminal_size(&req.name, tx.connection);
    let (action, result) = if let Some(bytes) = req.image_data {
        let result = if cap.may_create() {
            m.sessions
                .paste_uploaded_image(&req.name, bytes, req.run_id)
                .await
        } else {
            Err(anyhow::anyhow!("only the root token can paste images"))
        };
        ("image", result)
    } else {
        ("paste", m.sessions.paste(&req.name, &req.text).await)
    };
    if result.is_ok() {
        m.sessions.input_reached(&req.name).await;
    }
    command_failed(req.name, action, result)
}

async fn handle_prompt(req: PastePromptReq, m: &App, cap: &Cap, tx: &WsTx) -> Option<Event> {
    if !m.sessions.terminal_cap_ok(cap, &req.name, Level::Rw).await {
        return None;
    }
    m.sessions.claim_terminal_size(&req.name, tx.connection);
    let result = m.sessions.paste_prompt(&req.name, &req.prompt).await;
    if result.is_ok() {
        m.sessions.input_reached(&req.name).await;
    }
    command_failed(req.name, "prompt", result)
}

fn command_failed(
    session: String,
    action: &'static str,
    result: anyhow::Result<()>,
) -> Option<Event> {
    let error = result.err()?;
    let message = format!("{error:#}");
    tracing::warn!("{action} to {session}: {message}");
    Some(Event::CommandFailed {
        session,
        action,
        message,
    })
}

pub(super) async fn handle_audio(
    req: AudioReq,
    m: &App,
    cap: &Cap,
) -> Option<crate::audio::AudioState> {
    if !cap.may_create() {
        return None;
    }
    crate::application::MusicOperations::new(m)
        .select_music(req)
        .await
}
