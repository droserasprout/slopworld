//! tmux control-mode reader attachment and transport lifetime.
//! The attachment caller owns failed-start cleanup, with a runtime cancellation handoff.
//! Transport owns the handshake and child reaping; exit handling owns recovery.

use super::super::lifecycle::stop::{
    ReaderDisposition, finish_reader, reader_owned_by, replace_reader,
};
use super::*;
use tokio::time::Instant;

use crate::tmux::control::parse_output;
use anyhow::anyhow;
use futures::FutureExt;

/// Only attachment to a new startup placeholder may fail the process run.
/// Adoption, rename, and recovery observe an independently running process.
#[derive(Clone, Copy)]
enum Attachment {
    Startup,
    Existing,
}

/// Inline cleanup uses the caller's guards. If that caller disappears, transfer
/// readiness and cleanup to the runtime instead of abandoning the installed token.
/// The handoff waits for transport failure/reaping before taking lifecycle locks.
struct PendingAttachment {
    manager: Arc<SessionRuntime>,
    name: String,
    token: Arc<()>,
    attachment: Attachment,
    ready: Option<tokio::sync::oneshot::Receiver<Result<(), String>>>,
    start: Option<tokio::sync::oneshot::Sender<()>>,
    armed: bool,
}

impl PendingAttachment {
    async fn wait(&mut self) -> Result<()> {
        let start = self.start.take().context("attachment start already sent")?;
        if start.send(()).is_err() {
            return Err(anyhow!(
                "control reader for {} exited before starting",
                self.name
            ));
        }
        let result = self
            .ready
            .as_mut()
            .context("attachment readiness already consumed")?
            .await;
        self.ready = None;
        match result {
            Ok(result) => result.map_err(anyhow::Error::msg),
            Err(_) => Err(anyhow!(
                "control reader for {} exited before attach",
                self.name
            )),
        }
    }
}

impl Drop for PendingAttachment {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let manager = self.manager.clone();
        let name = self.name.clone();
        let token = self.token.clone();
        let attachment = self.attachment;
        let ready = self.ready.take();
        tokio::spawn(async move {
            // A successful attachment remains useful after requester cancellation.
            if let Some(ready) = ready
                && matches!(ready.await, Ok(Ok(())))
            {
                return;
            }
            manager
                .session_operation(async {
                    let terminal = manager.terminal_boundary(&name).write_owned().await;
                    manager
                        .cleanup_reader_start(&name, &token, attachment, &terminal)
                        .await;
                })
                .await;
        });
    }
}

/// Successful handshake transfers the child, its fenced snapshot and the output after it together.
struct AttachedControl {
    child: tokio::process::Child,
    lines: ControlLineReceiver,
    snapshot: Option<crate::tmux::Screen>,
    pending: Vec<Vec<u8>>,
}

async fn reap_control_child(child: &mut tokio::process::Child, name: &str) {
    if let Err(error) = child.kill().await {
        tracing::debug!("stopping control client for {name}: {error}");
    }
}

// Limit watched terminal redraws to roughly one per display frame.
const FAST_TICK: Duration = Duration::from_millis(16);
// less redraws a horizontally shifted page in several tmux output records. Give
// the replacement rows a full display frame of quiet: shorter gaps between
// records under load or through a sidecar can expose the erased/partial page.
// An absolute deadline can expire in the middle of a slow redraw. Unless a managed
// pager finishes its prompt, quiet completes this burst.
const REDRAW_QUIET: Duration = FAST_TICK;
// Other terminals may stream forever after a clear; keep their frames progressing.
const REDRAW_LIMIT: Duration = Duration::from_millis(32);
// Capture unwatched panes less often while still tracking activity.
const SLOW_TICK: Duration = Duration::from_millis(200);
// Bound work before a draw even when a producer continuously fills the queue.
const DRAW_DRAIN_LINES: usize = 256;

/// Schedule output, subscription, and clipboard work on Tokio's monotonic clock.
/// Wall-clock activity timestamps must not affect draw deadlines.
#[derive(Default)]
struct DrawSchedule {
    dirty: bool,
    last_drawn: Option<Instant>,
    deadline: Option<Instant>,
    redraw: RedrawState,
    pager: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum RedrawState {
    #[default]
    Streaming,
    Settling {
        started: Instant,
    },
    Complete,
}

// A watched clean pane may need clipboard delivery without a redraw.
#[derive(Debug, PartialEq, Eq)]
enum TickAction {
    Idle,
    ClipboardOnly,
    Render { clipboard: bool },
}

impl DrawSchedule {
    fn output(&mut self, now: Instant, watched: bool, redraw_clear: bool) {
        self.dirty = true;
        if self.redraw == RedrawState::Complete {
            self.redraw = RedrawState::Streaming;
        }
        let deadline = if watched {
            self.last_drawn
                .map_or(now + FAST_TICK, |last| (last + FAST_TICK).max(now))
        } else if let Some(last_drawn) = self.last_drawn {
            last_drawn + SLOW_TICK
        } else {
            now + FAST_TICK
        };
        // Ordinary streaming output must not postpone an already scheduled draw.
        self.deadline = Some(
            self.deadline
                .map_or(deadline, |pending| pending.min(deadline)),
        );
        if watched {
            if redraw_clear && !matches!(self.redraw, RedrawState::Settling { .. }) {
                self.redraw = RedrawState::Settling { started: now };
            }
            if let RedrawState::Settling { started } = self.redraw {
                let settled = if self.pager {
                    now + REDRAW_QUIET
                } else {
                    (now + REDRAW_QUIET).min(started + REDRAW_LIMIT)
                };
                self.deadline = self.deadline.map(|pending| pending.max(settled));
            }
        }
    }

    fn finish_pager_redraw(&mut self, now: Instant, watched: bool) {
        if !self.pager || !watched {
            return;
        }
        self.redraw = RedrawState::Complete;
        // A complete page needs only the normal display beat, not a quiet
        // interval. Continuous scrolling can therefore publish between pages.
        self.deadline = Some(
            self.last_drawn
                .map_or(now, |last| (last + FAST_TICK).max(now)),
        );
    }

    fn wake(&mut self, now: Instant, watched: bool) {
        if watched {
            // A subscription wake must not expose a pager's clear
            // before its replacement rows have reached the mirror.
            self.deadline = Some(
                if self.dirty && matches!(self.redraw, RedrawState::Settling { .. }) {
                    self.deadline.map_or(now, |pending| pending.max(now))
                } else {
                    now
                },
            );
        } else if self.dirty {
            self.output(now, false, false);
        }
    }

    fn fire(&mut self, now: Instant, watched: bool) -> TickAction {
        // Output drained by a due tick may have extended the settling deadline.
        if self.deadline.is_some_and(|deadline| deadline > now) {
            return TickAction::Idle;
        }
        if !self.dirty {
            self.deadline = None;
            // A newly watched pane may already have an OSC 52 value waiting in the emulator.
            // Give the tick a chance to take it even when no screen redraw is pending.
            return if watched {
                TickAction::ClipboardOnly
            } else {
                TickAction::Idle
            };
        }
        if watched || self.last_drawn.is_none_or(|last| now >= last + SLOW_TICK) {
            // Commit before rendering awaits; the loop cannot feed new output during the draw.
            self.dirty = false;
            self.last_drawn = Some(now);
            self.deadline = None;
            self.redraw = RedrawState::Streaming;
            TickAction::Render { clipboard: watched }
        } else {
            self.deadline = self.last_drawn.map(|last| last + SLOW_TICK);
            TickAction::Idle
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}

/// tmux starts every captured line from default attributes and may end one with colours
/// still set, so reset before each CRLF; CRLF starts the next line in column zero.
const LINE_BREAK: &str = "\x1b[0m\r\n";

// Adapt tmux's combined history/viewport snapshot to the emulator's separate buffers.
fn seed_emulator(e: &mut SessionEmu, cap: &crate::tmux::Screen, rows: u16) {
    let mut seed = String::new();
    // tmux returns primary history with the alternate screen. Initialize each buffer separately.
    let visible = if cap.alt_screen {
        let split = cap.lines.len().saturating_sub(rows as usize);
        if split > 0 {
            // CUP homes the cursor; SGR 0 resets text attributes before replaying history.
            seed.push_str("\x1b[H\x1b[0m");
            seed.push_str(&cap.lines.get(..split).unwrap_or_default().join(LINE_BREAK));
            seed.push_str(LINE_BREAK);
        }
        // DECSET 1049 saves the primary cursor and enters a cleared alternate screen.
        seed.push_str("\x1b[?1049h");
        cap.lines.get(split..).unwrap_or_default()
    } else {
        cap.lines.as_slice()
    };
    // Start the visible content at home with default text attributes.
    seed.push_str("\x1b[H\x1b[0m");
    seed.push_str(&visible.join(LINE_BREAK));
    // The application's pen is not captured. Leave the default rather than the last row's
    // colours, or cells it writes later, assuming its own pen, take those colours.
    seed.push_str("\x1b[0m");
    // CUP restores the cursor using one-based row and column coordinates.
    seed.push_str(&format!("\x1b[{};{}H", cap.cy + 1, cap.cx + 1));
    if cap.bracketed_paste {
        seed.push_str("\x1b[?2004h");
    }
    // Applications need not repeat DECSET after reader attachment or a repaint.
    // Restore tracking separately from encoding so reports retain their original format.
    for (enabled, mode) in [
        (cap.mouse.standard, 1000),
        (cap.mouse.button, 1002),
        (cap.mouse.all, 1003),
        (cap.mouse.utf8, 1005),
        (cap.mouse.sgr, 1006),
    ] {
        if enabled {
            seed.push_str(&format!("\x1b[?{mode}h"));
        }
    }
    if !cap.title.is_empty() {
        // OSC 0 restores the window/icon title; BEL terminates the sequence.
        seed.push_str(&format!("\x1b]0;{}\x07", cap.title));
    }
    e.feed(seed.as_bytes());
}

fn handle_control_line(emu: &Mutex<SessionEmu>, line: &[u8]) -> ControlLine {
    if let Some(bytes) = parse_output(line) {
        if let Ok(mut e) = emu.lock() {
            e.feed(&bytes);
            return ControlLine::Output {
                redraw_clear: e.take_redraw_clear(),
                pager_prompt: e.pager_prompt(),
            };
        }
        ControlLine::Output {
            redraw_clear: false,
            pager_prompt: false,
        }
    } else if line.starts_with(b"%exit") {
        ControlLine::Exit
    } else {
        ControlLine::Ignore
    }
}

// Return false on exit so buffered and newly received lines stop the reader identically.
fn process_control_line(
    emu: &Mutex<SessionEmu>,
    line: &[u8],
    schedule: &mut DrawSchedule,
    watched: bool,
) -> bool {
    match handle_control_line(emu, line) {
        ControlLine::Output {
            redraw_clear,
            pager_prompt,
        } => {
            let now = Instant::now();
            schedule.output(now, watched, redraw_clear);
            if pager_prompt {
                schedule.finish_pager_redraw(now, watched);
            }
        }
        ControlLine::Exit => return false,
        ControlLine::Ignore => {}
    }
    true
}

impl SessionRuntime {
    /// Release capture ownership without declaring process exit. A failed
    /// attachment must remain eligible for retry, and stale work must leave a
    /// replacement reader alone. Drop the handle rather than aborting the
    /// completing reader, which may be executing this cleanup itself.
    pub(super) async fn release_completed_reader(&self, name: &str, token: &Arc<()>) -> bool {
        let mut live = self.live.write().await;
        let Some(current) = live.get_mut(name).filter(|l| reader_owned_by(l, token)) else {
            return false;
        };
        current.capture.emu = None;
        current.capture.reader_token = None;
        current.capture.retry_at = Some(Instant::now() + super::exit::CAPTURE_RETRY_DELAY);
        drop(current.capture.reader.take());
        self.signals.maintenance_wake.notify_one();
        true
    }

    pub(crate) async fn spawn_reader(self: &Arc<Self>, name: &str) -> Result<bool> {
        self.session_operation(async {
            let terminal = self.terminal_boundary(name).write_owned().await;
            self.spawn_reader_with_terminal(name, &terminal).await
        })
        .await
    }

    /// Caller owns the session boundary and this name's terminal writer through
    /// dimension sampling, attachment, and inline failure cleanup.
    pub(in crate::session) async fn spawn_reader_with_terminal(
        self: &Arc<Self>,
        name: &str,
        terminal: &tokio::sync::OwnedRwLockWriteGuard<()>,
    ) -> Result<bool> {
        self.attach_reader(name, Attachment::Existing, terminal)
            .await
    }

    pub(in crate::session) async fn start_reader(
        self: &Arc<Self>,
        name: &str,
        terminal: &tokio::sync::OwnedRwLockWriteGuard<()>,
    ) -> Result<bool> {
        self.attach_reader(name, Attachment::Startup, terminal)
            .await
    }

    async fn attach_reader(
        self: &Arc<Self>,
        name: &str,
        attachment: Attachment,
        terminal: &tokio::sync::OwnedRwLockWriteGuard<()>,
    ) -> Result<bool> {
        let (cols, rows, has_emu) = {
            let live = self.live.read().await;
            match live.get(name) {
                Some(l) => (l.cols, l.rows, l.capture.emu.is_some()),
                None => return Ok(false),
            }
        };
        if has_emu {
            return Ok(false);
        }

        #[cfg(test)]
        {
            let pause = self.reader_attach_pause.lock().unwrap().take();
            if let Some((reached, release)) = pause {
                reached.notify_one();
                release.notified().await;
            }
        }

        // The transport seeds this mirror from a snapshot fenced against its output.
        let emu = Arc::new(Mutex::new(SessionEmu::new(cols, rows)));
        let Some(mut pending) = self.install_reader(name, emu.clone(), attachment).await else {
            return Ok(false);
        };

        // The caller retains the lifecycle and terminal boundaries until readiness
        // or inline cleanup. The transport must never reacquire them on failure.
        let ready = pending.wait().await;
        if let Err(error) = ready {
            self.cleanup_reader_start(name, &pending.token, attachment, terminal)
                .await;
            pending.armed = false;
            return Err(error);
        }
        pending.armed = false;

        self.render_and_broadcast(name, &emu).await;
        if self
            .live
            .read()
            .await
            .get(name)
            .is_some_and(|live| reader_owned_by(live, &pending.token))
        {
            Ok(true)
        } else {
            Err(anyhow!("control reader for {name} exited during startup"))
        }
    }

    /// Publish the emulator, task and token atomically before permitting transport
    /// startup. The returned handoff owns readiness and failed-start cleanup.
    async fn install_reader(
        self: &Arc<Self>,
        name: &str,
        emu: Arc<Mutex<SessionEmu>>,
        attachment: Attachment,
    ) -> Option<PendingAttachment> {
        let reader_token = Arc::new(());
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let (start_tx, start_rx) = tokio::sync::oneshot::channel();

        let handle = {
            let m = self.clone();
            let name = name.to_string();
            let emu = emu.clone();
            let reader_token = reader_token.clone();
            tokio::spawn(async move {
                // Wait until the handle and token are installed before allowing cleanup.
                if start_rx.await.is_ok() {
                    m.run_control(name, emu, reader_token, ready_tx).await;
                }
            })
        };

        let replaced_reader = {
            let mut live = self.live.write().await;
            match live.get_mut(name) {
                // Capture yielded; another caller may have installed a reader meanwhile.
                Some(l) if l.capture.emu.is_none() => {
                    l.capture.emu = Some(emu);
                    l.capture.reader_token = Some(reader_token.clone());
                    l.capture.retry_at = None;
                    replace_reader(l, handle)
                }
                _ => {
                    finish_reader(ReaderDisposition::Abort(handle));
                    return None;
                }
            }
        };
        finish_reader(replaced_reader);
        Some(PendingAttachment {
            manager: self.clone(),
            name: name.to_owned(),
            token: reader_token,
            attachment,
            ready: Some(ready_rx),
            start: Some(start_tx),
            armed: true,
        })
    }

    async fn cleanup_reader_start(
        self: &Arc<Self>,
        name: &str,
        token: &Arc<()>,
        attachment: Attachment,
        terminal: &tokio::sync::OwnedRwLockWriteGuard<()>,
    ) {
        if matches!(attachment, Attachment::Startup) {
            self.mark_down_with_terminal(name, token, terminal).await;
        } else {
            self.release_completed_reader(name, token).await;
        }
    }

    /// Prepare transport without taking lifecycle locks. Failure is reported only
    /// after the child is reaped, so caller-owned cleanup can safely release capture.
    async fn attach_control(
        &self,
        name: &str,
        cols: u16,
        rows: u16,
    ) -> Result<AttachedControl, String> {
        let diagnostic = |error: anyhow::Error| {
            format!(
                "control attach {name}: {}",
                crate::sandbox::sanitize_diagnostic(&error.to_string())
            )
        };
        let (mut child, master) = self
            .tmux
            .control_attach(name, cols, rows)
            .map_err(diagnostic)?;
        let writer = master.try_clone();
        let mut lines = spawn_control_reader(master);
        let handshake = async {
            let pending = wait_for_control_attach(&mut lines).await?;
            let command = crate::tmux::Tmux::capture_command(name, crate::tmux::SCROLLBACK_LINES);
            let mut writer = writer?;
            tokio::task::spawn_blocking(move || {
                use std::io::Write;
                writer.write_all(command.as_bytes())
            })
            .await??;
            fence_snapshot(&mut lines, pending).await
        };
        let handshake = match tokio::time::timeout(CONTROL_ATTACH_TIMEOUT, handshake).await {
            Ok(result) => result.map_err(diagnostic),
            Err(_) => Err(format!(
                "control attach {name} did not become ready within {CONTROL_ATTACH_TIMEOUT:?}"
            )),
        };
        match handshake {
            Ok(FencedSnapshot { screen, pending }) => Ok(AttachedControl {
                child,
                lines,
                snapshot: screen,
                pending,
            }),
            Err(error) => {
                reap_control_child(&mut child, name).await;
                Err(error)
            }
        }
    }

    async fn run_control(
        self: Arc<Self>,
        name: String,
        emu: Arc<Mutex<SessionEmu>>,
        reader_token: Arc<()>,
        ready_tx: tokio::sync::oneshot::Sender<Result<(), String>>,
    ) {
        let dimensions = self
            .live
            .read()
            .await
            .get(&name)
            .map(|live| (live.cols, live.rows));
        let attached = match dimensions {
            Some((cols, rows)) => self.attach_control(&name, cols, rows).await,
            None => Err(format!("session {name} disappeared before control attach")),
        };
        let AttachedControl {
            mut child,
            lines,
            snapshot,
            pending,
        } = match attached {
            Ok(control) => control,
            Err(error) => {
                tracing::error!("{error}");
                drop(ready_tx.send(Err(error)));
                return;
            }
        };
        // Seed before readiness: the attaching caller publishes the first frame.
        if let (Some(screen), Some((_, rows))) = (&snapshot, dimensions)
            && let Ok(mut e) = emu.lock()
        {
            seed_emulator(&mut e, screen, rows);
        }

        drop(ready_tx.send(Ok(())));
        // A pane can die while slopd is offline or between status inspection and
        // attachment. The death hook is not replayed for an already-dead pane.
        // Inspect after the handshake: later deaths will wake this attached client.
        if matches!(self.tmux.pane_exit(&name).await, Ok(Some(_))) {
            reap_control_child(&mut child, &name).await;
        }
        // Drain queued output and perform the ordinary frame/clipboard handoff
        // even when attachment discovers an exit instead of receiving its hook.
        self.run_control_loop(&name, emu, lines, pending).await;

        // Reap before recovery so the client releases the PTY slave.
        // kill_on_drop does not wait; cleanup can race and stall Ctrl+D exit.
        reap_control_child(&mut child, &name).await;
        self.reader_ended(name, reader_token).await;
    }

    async fn run_control_loop(
        &self,
        name: &str,
        emu: Arc<Mutex<SessionEmu>>,
        mut rx: ControlLineReceiver,
        pending: Vec<Vec<u8>>,
    ) {
        let mut watchers_changed = self.signals.watchers_changed.subscribe();
        let mut schedule = DrawSchedule {
            pager: self.live.read().await.get(name).is_some_and(|live| {
                matches!(live.launch.intent.as_str(), "view" | "diff" | "search")
            }),
            ..Default::default()
        };
        schedule.wake(Instant::now(), self.watched(name));

        // Replay handshake output before reading newer bytes from the transport.
        for line in pending {
            if !process_control_line(&emu, &line, &mut schedule, self.watched(name)) {
                self.flush_control_exit(name, &emu, &schedule).await;
                return;
            }
        }

        loop {
            tokio::select! {
                line = rx.recv() => match line {
                    Some(line) => {
                        if !process_control_line(&emu, &line, &mut schedule, self.watched(name)) {
                            break;
                        }
                        // Capture a completed page before feeding the next clear.
                        // Waiting for the queue to go quiet can starve repeated scrolls.
                        if schedule.redraw == RedrawState::Complete {
                            let action = schedule.fire(Instant::now(), self.watched(name));
                            self.handle_control_tick(name, &emu, action).await;
                        }
                    }
                    None => break,
                },
                () = async {
                    match schedule.deadline() {
                        Some(deadline) => tokio::time::sleep_until(deadline).await,
                        None => futures::future::pending().await,
                    }
                } => {
                    if !self.draw_control_output(name, &emu, &mut rx, &mut schedule).await {
                        break;
                    }
                },
                _ = watchers_changed.changed() => {
                    schedule.wake(Instant::now(), self.watched(name));
                },
            }
        }
        if let Some(error) = rx.take_failure() {
            tracing::warn!("control stream {name}: {error}");
        }
        self.flush_control_exit(name, &emu, &schedule).await;
    }

    async fn draw_control_output(
        &self,
        name: &str,
        emu: &Mutex<SessionEmu>,
        rx: &mut ControlLineReceiver,
        schedule: &mut DrawSchedule,
    ) -> bool {
        // select! may choose an expired timer while replacement rows are ready,
        // including lines still in the receiver's current chunk. Feed those bytes
        // before capturing rather than publishing an avoidable partial redraw.
        for _ in 0..DRAW_DRAIN_LINES {
            // Preserve a complete page before feeding the next queued clear.
            if schedule.redraw == RedrawState::Complete {
                break;
            }
            match rx.recv().now_or_never() {
                Some(Some(line)) => {
                    if !process_control_line(emu, &line, schedule, self.watched(name)) {
                        return false;
                    }
                }
                Some(None) => return false,
                None => break,
            }
        }
        // Drained output can start or extend a redraw's settling interval.
        let action = schedule.fire(Instant::now(), self.watched(name));
        self.handle_control_tick(name, emu, action).await;
        true
    }

    // Publication is synchronous once the reader/run identity is validated. There is
    // no desktop I/O or detached work that could outlive this run or reorder writes.
    async fn publish_clipboard(&self, name: &str, emu: &Mutex<SessionEmu>) {
        if !self.watched(name) {
            return;
        }
        let live = self.live.read().await;
        let Some(row) = live.get(name) else { return };
        if !row
            .capture
            .emu
            .as_ref()
            .is_some_and(|current| std::ptr::eq(current.as_ref(), emu))
        {
            return;
        }
        let text = emu.lock().ok().and_then(|mut e| e.take_clip());
        if let Some(text) = text {
            self.emit(Event::Clipboard {
                name: name.to_owned(),
                run_id: row.run_id,
                text,
            });
        }
    }

    async fn flush_control_exit(
        &self,
        name: &str,
        emu: &Arc<Mutex<SessionEmu>>,
        schedule: &DrawSchedule,
    ) {
        if schedule.dirty {
            self.render_and_broadcast(name, emu).await;
        }
        self.publish_clipboard(name, emu).await;
    }

    async fn handle_control_tick(&self, name: &str, emu: &Mutex<SessionEmu>, action: TickAction) {
        if matches!(action, TickAction::Render { .. }) {
            self.render_and_broadcast(name, emu).await;
        }
        if matches!(
            action,
            TickAction::ClipboardOnly | TickAction::Render { clipboard: true }
        ) {
            self.publish_clipboard(name, emu).await;
        }
    }
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "reader_boundary_tests.rs"]
mod boundary_tests;
