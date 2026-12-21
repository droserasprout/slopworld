//! Ordered terminal input, sizing, and repaint requests.

use super::*;
use crate::emu::MouseInput;
use anyhow::anyhow;
use futures::StreamExt;

impl SessionRuntime {
    pub(crate) async fn input_run_current(&self, name: &str, run_id: u64) -> bool {
        self.live
            .read()
            .await
            .get(name)
            .is_some_and(|row| row.run_id == run_id)
    }

    /// Root socket commands need only protect their target, without waiting for
    /// unrelated lifecycle work. Missing rows must never use direct tmux fallback.
    pub(crate) async fn terminal_input_guard(
        &self,
        name: &str,
    ) -> Option<crate::session::TerminalReadGuard> {
        let guard = self.terminal_read(name).await;
        self.live.read().await.contains_key(name).then_some(guard)
    }

    fn paste_ready(live: &Live) -> bool {
        // A new reader can be attached before its first frame classifies the pane.
        // Teardown clears the reader token along with the running state.
        live.state != State::Down || live.capture.reader_token.is_some()
    }

    pub(crate) async fn queue_input(self: &Arc<Self>, name: &str, item: Input) {
        self.queue_item(name, QueuedInput::new(item)).await;
    }

    /// Input the user typed or pasted from a client. Once the session's current run
    /// receives it, it answers the needs-input entry pending now and the input prompt
    /// pending now, which its frame commit numbered before its entry is raised; an empty
    /// input answers nothing, and a failed or discarded one leaves both pending.
    pub(crate) async fn queue_user_input(self: &Arc<Self>, name: &str, command: Input) {
        let mut item = QueuedInput::new(command);
        if item.command.types_something() {
            item.prompt = self
                .live
                .read()
                .await
                .get(name)
                .and_then(|l| l.prompts.pending());
            item.answers.extend(self.notifications.needs_input(name));
        }
        self.queue_item(name, item).await;
    }

    async fn queue_item(self: &Arc<Self>, name: &str, mut item: QueuedInput) {
        let trace = current_input_trace();
        // Gaps delay delivery but are not themselves terminal input.
        if let Some(trace) = &trace
            && !matches!(&item.command, Input::Gap(_) | Input::Fence(_))
        {
            item.traces.push(trace.clone());
        }
        let (spawn_rx, unsent, tracked) = {
            let mut live = self.live.write().await;
            if let Some(l) = live.get_mut(name) {
                if let Some(trace) = trace {
                    l.input.traces.add(l.run_id, trace);
                }
                // Install and enqueue under one lock so producers share one consumer.
                let spawn_rx = if l.input.sender.as_ref().is_none_or(|tx| tx.is_closed()) {
                    let (tx, rx) = mpsc::unbounded_channel();
                    l.input.sender = Some(tx);
                    Some((rx, l.cfg.state_id.clone(), l.run_id))
                } else {
                    None
                };
                #[expect(
                    clippy::expect_used,
                    reason = "the sender is installed and consumed under the same live-state write lock"
                )]
                let unsent = l
                    .input
                    .sender
                    .as_ref()
                    .expect("input sender installed under the live lock")
                    .send(item)
                    .err()
                    .map(|e| e.0);
                (spawn_rx, unsent, Some((l.cfg.state_id.clone(), l.run_id)))
            } else {
                (None, Some(item), None)
            }
        };
        if let Some((rx, identity, run_id)) = spawn_rx {
            let manager = Arc::downgrade(self);
            let name = name.to_string();
            tokio::spawn(async move { Self::run_input(manager, name, identity, run_id, rx).await });
        }
        // Failed tracked sends retain the same identity check as queued delivery.
        if let Some(item) = unsent {
            match tracked {
                Some((identity, run_id)) => {
                    self.dispatch_queued_input(name, &identity, run_id, item)
                        .await;
                }
                // No live row: nothing pending to answer.
                None => {
                    Self::send_input(&self.tmux, name, item).await;
                }
            }
        }
    }

    pub(crate) async fn run_input(
        manager: std::sync::Weak<Self>,
        name: String,
        identity: String,
        run_id: u64,
        mut rx: mpsc::UnboundedReceiver<QueuedInput>,
    ) {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(next) = rx.try_recv() {
                batch.push(next);
            }
            // Merge only what is already queued; never wait to fill a batch.
            let batch = merge_input(batch);
            for item in batch {
                if let Input::Gap(delay) = &item.command {
                    // Pauses preserve queue order without holding the session boundary.
                    tokio::time::sleep(*delay).await;
                    continue;
                }
                let Some(manager) = manager.upgrade() else {
                    return;
                };
                let sent = manager
                    .dispatch_queued_input(&name, &identity, run_id, item)
                    .await;
                if !sent {
                    return;
                }
            }
        }
    }

    /// Recheck ownership and send while lifecycle changes are excluded. A delivered user
    /// input then answers its prompt.
    pub(in crate::session) async fn dispatch_queued_input(
        self: &Arc<Self>,
        name: &str,
        identity: &str,
        run_id: u64,
        mut item: QueuedInput,
    ) -> bool {
        // Inline fallback from root input already holds this terminal's read guard.
        let _terminal = if self.terminal_read_held(name) {
            None
        } else {
            Some(self.terminal_boundary(name).read_owned().await)
        };
        // A stopped or replaced run must not receive its predecessor's queued input.
        let held = {
            let live = self.live.read().await;
            let Some(live) = live.get(name).filter(|live| {
                live.cfg.state_id == identity
                    && live.run_id == run_id
                    && live.input.sender.is_some()
            }) else {
                return false;
            };
            Self::submit_held(&item.command, live)
        };
        if let Some(dialog) = held {
            // Hold the Enter rather than confirm the dialog's highlighted option. The pasted
            // text stays unsubmitted; task views report the dialog as `recipient_held`.
            tracing::warn!(
                session = %name,
                "automated prompt not submitted: the agent opened {} after the paste",
                dialog.describe()
            );
            for trace in item.traces {
                trace.done(false);
            }
            return true;
        }
        if let Input::Fence(done) = item.command {
            if done.send(()).is_err() {
                tracing::trace!("input fence receiver retired");
            }
            return true;
        }
        let answers = std::mem::take(&mut item.answers);
        let prompt = item.prompt.take();
        #[cfg(test)]
        let sink = self.input_sink.lock().unwrap().clone();
        #[cfg(test)]
        let delivered = if let Some(sink) = sink {
            sink.send(item.command).unwrap();
            true
        } else {
            Self::send_input(&self.tmux, name, item).await
        };
        #[cfg(not(test))]
        let delivered = Self::send_input(&self.tmux, name, item).await;
        if delivered {
            // Boxed: every input send awaits this future, and an answer is rare.
            Box::pin(self.answered(name, (identity, run_id), prompt, &answers)).await;
        }
        true
    }

    /// The user's input reached run `run`: `prompt` and every earlier one are answered,
    /// and the entries it answers resolve with the one raised for those prompts. When no
    /// newer prompt waits, the bell latch clears so the next prompt rings anew; a newer
    /// prompt keeps its entry and its latch.
    async fn answered(
        self: &Arc<Self>,
        name: &str,
        (identity, run_id): (&str, u64),
        prompt: Option<u64>,
        entries: &[u64],
    ) {
        if prompt.is_none() && entries.is_empty() {
            return;
        }
        let (raised, cleared) = {
            let mut live = self.live.write().await;
            let Some(l) = live
                .get_mut(name)
                .filter(|l| l.cfg.state_id == identity && l.run_id == run_id)
            else {
                return;
            };
            let (raised, settled) = prompt.map_or((None, false), |prompt| l.prompts.answer(prompt));
            // Under the lock that answered: a bell latched after it is a newer prompt's.
            (raised, settled && std::mem::take(&mut l.bell))
        };
        let resolved = self
            .notifications
            .resolve_ids(&entries.iter().copied().chain(raised).collect::<Vec<_>>());
        if cleared {
            self.announce_sessions().await;
        } else if prompt.is_none() && resolved > 0 {
            // An entry no prompt of this run numbers (restored from before a restart).
            self.clear_bell(name).await;
        }
    }

    /// The dialog a queued agent Enter would answer on the current screen (SW-573).
    /// Admission checked the screen before the paste; a dialog can open in the gap since.
    fn submit_held(command: &Input, live: &Live) -> Option<crate::session::dialogs::DialogKind> {
        let Input::AgentEnter { ui } = command else {
            return None;
        };
        ui.dialog(live.screen.as_ref()?)
    }

    /// Whether tmux took it.
    pub(crate) async fn send_input(tmux: &Tmux, name: &str, item: QueuedInput) -> bool {
        for trace in &item.traces {
            trace.dispatch();
        }
        let (what, res) = match item.command {
            Input::Keys { keys, literal } => ("keys", tmux.send_keys(name, &keys, literal).await),
            Input::Bytes(bytes) => ("bytes", tmux.send_bytes(name, &bytes).await),
            Input::Paste { bytes } => ("paste", tmux.paste_bytes(name, &bytes).await),
            Input::AgentPaste { bytes } => (
                "worker follow-up",
                async {
                    tmux.require_agent_input(name).await?;
                    tmux.paste_bytes(name, &bytes).await
                }
                .await,
            ),
            Input::AgentEnter { .. } => (
                "worker follow-up submit",
                async {
                    tmux.require_agent_input(name).await?;
                    tmux.send_keys(name, &["Enter".into()], false).await
                }
                .await,
            ),
            Input::Fence(done) => {
                if done.send(()).is_err() {
                    tracing::trace!("input fence receiver retired");
                }
                return true;
            }
            Input::Gap(delay) => {
                tokio::time::sleep(delay).await;
                return true;
            }
        };
        for trace in item.traces {
            trace.done(res.is_ok());
        }
        let delivered = res.is_ok();
        if let Err(e) = res {
            if what == "paste" {
                tracing::warn!("paste to {name}: {e:#}");
            } else {
                tracing::debug!("{what} to {name}: {e:#}");
            }
        }
        delivered
    }

    /// Keys the user typed in a client.
    pub async fn send_keys(self: &Arc<Self>, name: &str, keys: Vec<String>, literal: bool) {
        self.queue_user_input(name, Input::Keys { keys, literal })
            .await;
    }

    pub async fn send_mouse(self: &Arc<Self>, name: &str, ev: MouseInput, count: u8) {
        let single = {
            let live = self.live.read().await;
            live.get(name)
                .and_then(|l| l.capture.emu.clone())
                .and_then(|e| e.lock().ok().and_then(|g| g.mouse_report(&ev)))
        };
        if let Some(single) = single {
            let count = count.max(1) as usize;
            let mut buf = Vec::with_capacity(single.len() * count);
            for _ in 0..count {
                buf.extend_from_slice(&single);
            }
            self.queue_input(name, Input::Bytes(buf)).await;
        }
    }

    /// A daemon paste (a startup prompt); it answers no input request.
    pub async fn paste(self: &Arc<Self>, name: &str, text: &str) -> Result<()> {
        let _perf = crate::perf::timer("input-paste-admission");
        self.ensure_paste_ready(name).await?;
        self.queue_input(
            name,
            Input::Paste {
                bytes: text.as_bytes().to_vec(),
            },
        )
        .await;
        Ok(())
    }

    /// Text the user pasted in a client.
    pub(crate) async fn paste_typed(self: &Arc<Self>, name: &str, text: &str) -> Result<()> {
        let _perf = crate::perf::timer("input-paste-admission");
        self.ensure_paste_ready(name).await?;
        self.queue_paste(name, text.as_bytes().to_vec()).await;
        Ok(())
    }

    pub(in crate::session) async fn ensure_paste_ready(&self, name: &str) -> Result<()> {
        // The caller holds the session or terminal boundary; admission needs no tmux process.
        if !self
            .live
            .read()
            .await
            .get(name)
            .is_some_and(Self::paste_ready)
        {
            bail!("session {name} is not running");
        }
        Ok(())
    }

    /// A paste the user made in a client: text, a rendered prompt, an image path.
    pub(crate) async fn queue_paste(self: &Arc<Self>, name: &str, bytes: Vec<u8>) {
        self.queue_user_input(name, Input::Paste { bytes }).await;
    }

    pub async fn resize(self: &Arc<Self>, name: &str, cols: u16, rows: u16) -> Result<()> {
        // Serialize tmux acceptance with dimension publication across shared requests.
        let resize = self.terminal_resize(name).lock_owned().await;
        let (cols, rows) = clamp_terminal_size(cols, rows);
        {
            let live = self.live.read().await;
            let l = live
                .get(name)
                .ok_or_else(|| anyhow!("no such session: {name}"))?;
            if l.cols == cols && l.rows == rows {
                return Ok(());
            }
        }
        // Resize first and ask tmux about the session only when it refuses, so a drag step
        // costs one tmux round trip. A refusal for a session tmux still lists must leave the
        // old dimensions so the request can be retried; one without a tmux session (an
        // exited run) still sizes the mirror.
        if let Err(error) = self.tmux.resize(name, cols, rows).await
            && self.tmux.exists(name).await
        {
            return Err(error);
        }
        // Publish, then size the mirror outside the live lock; renders and scrolls
        // wait for `sizing` to clear, so none pairs these dimensions with old rows.
        let mirror = {
            let mut live = self.live.write().await;
            let l = live
                .get_mut(name)
                .ok_or_else(|| anyhow!("no such session: {name}"))?;
            l.cols = cols;
            l.rows = rows;
            l.capture.sizing = l.capture.emu.is_some();
            l.capture.emu.clone()
        };
        // Sizing finishes even if the caller is dropped, so `sizing` always clears.
        let runtime = self.clone();
        let session = name.to_owned();
        let (_resize, emu) = tokio::spawn(async move {
            let emu = runtime.size_mirror(&session, cols, rows, mirror).await;
            (resize, emu)
        })
        .await
        .map_err(|error| anyhow!("resizing {name}: {error}"))?;
        // Render in the caller's task, which may hold the terminal boundary scope.
        // Quiet applications need no output to acknowledge accepted dimensions.
        if let Some(emu) = emu {
            self.render_and_broadcast(name, &emu).await;
        }
        Ok(())
    }

    /// Size the published mirror and clear `sizing`, rechecking the reader: a mirror
    /// attached meanwhile is sized too. Returns the mirror to render while running.
    async fn size_mirror(
        &self,
        name: &str,
        cols: u16,
        rows: u16,
        mut mirror: Option<Arc<Mutex<SessionEmu>>>,
    ) -> Option<Arc<Mutex<SessionEmu>>> {
        loop {
            let emu = mirror.take()?;
            if let Ok(mut e) = emu.lock() {
                e.resize(cols, rows);
            }
            let mut live = self.live.write().await;
            let l = live.get_mut(name)?;
            match &l.capture.emu {
                Some(current) if Arc::ptr_eq(current, &emu) => {
                    l.capture.sizing = false;
                    // A retained stopped mirror must not become active merely from resizing.
                    return (l.state != State::Down).then_some(emu);
                }
                Some(current) if (l.cols, l.rows) == (cols, rows) => {
                    mirror = Some(current.clone());
                }
                _ => {
                    l.capture.sizing = false;
                    return None;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "input_boundary_tests.rs"]
mod boundary_tests;

impl SessionRuntime {
    /// Repaint all live panes asynchronously after a sidebar layout change.
    pub fn request_redraw(self: &Arc<Self>, shape: Option<(u16, u16)>) {
        let shape = shape.map(|(cols, rows)| clamp_terminal_size(cols, rows));
        if !self
            .signals
            .redraw
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request(shape)
        {
            return;
        }
        let manager = self.clone();
        tokio::spawn(async move { manager.drain_redraws().await });
    }

    async fn drain_redraws(self: &Arc<Self>) {
        loop {
            let pending = self
                .signals
                .redraw
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .next();
            let Some(shape) = pending else { return };
            // Only `next` clears the queue's running latch, so a panicking pass must not end
            // the drain: later requests would never spawn another. The panic hook logged it.
            if futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(
                self.redraw_panes(shape),
            ))
            .await
            .is_err()
            {
                tracing::error!("redraw pass panicked; continuing with the next request");
            }
        }
    }

    async fn redraw_panes(self: &Arc<Self>, shape: Option<(u16, u16)>) {
        // Queue redraws so the final sidebar shape survives an earlier nudge.
        let Ok(permit) = self.signals.redraw_nudge.clone().acquire_owned().await else {
            return;
        };
        let _permit = permit;
        let names = {
            let live = self.live.read().await;
            live.iter()
                .filter(|(_, l)| l.capture.emu.is_some() || l.state != State::Down)
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        };
        let jobs = names.into_iter().map(|name| {
            let m = self.clone();
            async move {
                if let Some((cols, rows)) = shape {
                    let terminal = m.terminal_read(&name).await;
                    let resized = terminal.scope(m.resize(&name, cols, rows)).await;
                    drop(terminal);
                    if let Err(e) = resized {
                        tracing::debug!("redraw resize {name}: {e:#}");
                        return;
                    }
                }
                m.nudge_redraw(&name).await;
            }
        });
        // Independent panes may redraw together without flooding tmux with clients.
        futures::stream::iter(jobs)
            .buffer_unordered(8)
            .collect::<Vec<_>>()
            .await;
    }

    pub(in crate::session) async fn nudge_redraw(self: &Arc<Self>, name: &str) {
        let _terminal = self.terminal_boundary(name).read_owned().await;
        let _resize = self.terminal_resize(name).lock_owned().await;
        // A brief size change triggers SIGWINCH so the application restores terminal modes.
        let Some((cols, rows)) = self.size_of(name).await else {
            return;
        };
        if cols < 2 {
            return;
        }
        // Inline apps (shells, Codex without a fullscreen transcript) reprint on every resize,
        // and tmux keeps each old copy in scrollback. Only alternate-screen apps need the nudge.
        if self.tmux.alternate_on(name).await != Some(true) {
            return;
        }
        if let Err(e) = self.tmux.resize(name, cols - 1, rows).await {
            tracing::debug!("redraw nudge {name}: {e:#}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
        // Keep the guard through restoration so real resizes publish afterward.
        let Some((cols, rows)) = self.size_of(name).await else {
            return;
        };
        if let Err(e) = self.tmux.resize(name, cols, rows).await {
            tracing::debug!("redraw nudge {name}: {e:#}");
        }
    }

    pub(in crate::session) async fn size_of(&self, name: &str) -> Option<(u16, u16)> {
        self.live.read().await.get(name).map(|l| (l.cols, l.rows))
    }
}

fn current_input_trace() -> Option<Arc<crate::latency::InputTrace>> {
    if crate::latency::enabled() {
        crate::latency::CURRENT
            .try_with(Clone::clone)
            .ok()
            .flatten()
    } else {
        None
    }
}

// Direct resizing and layout-driven redraws use the same wire limits.
fn clamp_terminal_size(cols: u16, rows: u16) -> (u16, u16) {
    use crate::shared::protocol::{
        TERMINAL_MAX_COLS, TERMINAL_MAX_ROWS, TERMINAL_MIN_COLS, TERMINAL_MIN_ROWS,
    };
    (
        cols.clamp(TERMINAL_MIN_COLS, TERMINAL_MAX_COLS),
        rows.clamp(TERMINAL_MIN_ROWS, TERMINAL_MAX_ROWS),
    )
}
