//! Terminal input, emulator readers, screen frames and scroll capture.

use super::*;
use anyhow::anyhow;

mod exit;
mod images;

const CONTROL_ATTACH_TIMEOUT: Duration = Duration::from_secs(5);

// Limit queued transport bytes without limiting line size.
// tmux escapes newlines inside %output. The asynchronous receiver joins fixed-size chunks into control lines.
// This preserves every terminal byte, including long logical lines.
const CONTROL_QUEUE_CHUNK_BYTES: usize = 16 * 1024;
const CONTROL_QUEUE_CHUNKS: usize = 256;

enum ControlLine {
    Output {
        redraw_clear: bool,
        pager_prompt: bool,
    },
    Exit,
    Ignore,
}

#[derive(Default, PartialEq, Eq)]
struct FrameMeta {
    cursor_shape: u8,
    cursor_blink: bool,
    app_mouse: bool,
    app_drag: bool,
    alt_screen: bool,
    title: String,
}

struct FrameSnapshot {
    identity: String,
    emu: Option<Arc<Mutex<SessionEmu>>>,
    content_hash: u64,
    activity_hash: u64,
    state: State,
    activity_at: Option<tokio::time::Instant>,
    run_id: u64,
    seq: u64,
    history: u32,
    cursor: (u16, u16),
    meta: FrameMeta,
    cols: u16,
    rows: u16,
    initial: bool,
    dimensions_changed: bool,
    sizing: bool,
}

impl FrameSnapshot {
    fn owns(&self, live: &Live) -> bool {
        self.same_mirror(live)
            && self.seq == live.seq
            && (self.cols, self.rows) == (live.cols, live.rows)
    }

    fn same_mirror(&self, live: &Live) -> bool {
        self.identity == live.cfg.state_id
            && self.run_id == live.run_id
            && match (&self.emu, &live.capture.emu) {
                (Some(captured), Some(current)) => Arc::ptr_eq(captured, current),
                (None, None) => true,
                _ => false,
            }
    }

    fn from_live(l: &Live) -> Self {
        let (cursor, meta) = l
            .screen
            .as_ref()
            .map(|s| {
                (
                    (s.cx, s.cy),
                    FrameMeta {
                        cursor_shape: s.cursor_shape,
                        cursor_blink: s.cursor_blink,
                        app_mouse: s.app_mouse,
                        app_drag: s.app_drag,
                        alt_screen: s.alt_screen,
                        title: s.title.clone(),
                    },
                )
            })
            .unwrap_or_default();

        Self {
            identity: l.cfg.state_id.clone(),
            emu: l.capture.emu.clone(),
            content_hash: l.hash,
            activity_hash: l.activity_hash,
            state: l.state,
            activity_at: l.activity_at,
            run_id: l.run_id,
            seq: l.seq,
            history: l.screen.as_ref().map_or(0, |screen| screen.history),
            cursor,
            meta,
            cols: l.cols,
            rows: l.rows,
            initial: l.screen.is_none(),
            dimensions_changed: l
                .screen
                .as_ref()
                .is_some_and(|s| (s.cols, s.rows) != (l.cols, l.rows)),
            sizing: l.capture.sizing,
        }
    }
}

struct FrameDelta {
    content_hash: u64,
    activity_hash: u64,
    activity_changed: bool,
    screen_changed: bool,
    next_state: State,
    title_moved: bool,
    bell: bool,
}

mod frame;
mod input;
mod prompts;
mod reader;
mod scroll;
pub(super) use scroll::CachedScroll;
mod title;

struct ControlLineReceiver {
    rx: mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
    // Consumed bytes stay in place until the current chunk has been scanned.
    consumed: usize,
    searched: usize,
    failure: Arc<Mutex<Option<std::io::Error>>>,
}

impl ControlLineReceiver {
    fn new(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx,
            pending: Vec::new(),
            consumed: 0,
            searched: 0,
            failure: Arc::default(),
        }
    }

    fn take_failure(&self) -> Option<std::io::Error> {
        self.failure
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    // Read chunks from the bounded channel and return tmux control lines separated by newlines.
    // Only the current logical line can grow here.
    // Limit queued transport memory to CONTROL_QUEUE_CHUNKS * CONTROL_QUEUE_CHUNK_BYTES.
    async fn recv(&mut self) -> Option<Vec<u8>> {
        loop {
            if let Some(offset) = self
                .pending
                .get(self.searched..)?
                .iter()
                .position(|&byte| byte == b'\n')
            {
                let end = self.searched + offset;
                let mut line = self.pending.get(self.consumed..end)?.to_vec();
                self.consumed = end + 1;
                self.searched = self.consumed;
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                // Release a large line allocation after sending its bytes to the emulator.
                // The next small chunk can use a new buffer without retaining the previous capacity.
                if self.pending.len() - self.consumed < CONTROL_QUEUE_CHUNK_BYTES
                    && self.pending.capacity() > CONTROL_QUEUE_CHUNK_BYTES * 2
                {
                    self.compact_pending();
                    self.pending.shrink_to_fit();
                }
                return Some(line);
            }

            // Preserve the scan cursor across awaits and select! cancellation.
            // This scans each byte once without scanning earlier chunks again.
            self.searched = self.pending.len();
            // Move only the unfinished line, once per chunk rather than once per line.
            // Commit both cursors before awaiting so cancellation preserves the scan.
            self.compact_pending();
            match self.rx.recv().await {
                Some(chunk) => self.pending.extend_from_slice(&chunk),
                None => {
                    if self.pending.is_empty() {
                        return None;
                    }
                    if self.pending.last() == Some(&b'\r') {
                        self.pending.pop();
                    }
                    self.searched = 0;
                    return Some(std::mem::take(&mut self.pending));
                }
            }
        }
    }

    fn compact_pending(&mut self) {
        if self.consumed == 0 {
            return;
        }
        drop(self.pending.drain(..self.consumed));
        self.searched -= self.consumed;
        self.consumed = 0;
    }
}

async fn wait_for_control_attach(rx: &mut ControlLineReceiver) -> Result<Vec<Vec<u8>>> {
    let mut pending = Vec::new();
    while let Some(line) = rx.recv().await {
        if line.starts_with(b"%end") {
            return Ok(pending);
        }
        if line.starts_with(b"%error") {
            let detail = pending
                .iter()
                .rev()
                .filter_map(|line| std::str::from_utf8(line).ok())
                .find(|line| !line.starts_with('%') && !line.trim().is_empty())
                .unwrap_or("tmux rejected control attach");
            return Err(anyhow!(detail.to_string()));
        }
        if line.starts_with(b"%exit") {
            return Err(anyhow!("control client exited before attach completed"));
        }
        pending.push(line);
    }
    if let Some(error) = rx.take_failure() {
        return Err(error.into());
    }
    Err(anyhow!("control client closed before attach completed"))
}

/// The attach snapshot and the transport lines to replay after seeding it.
struct FencedSnapshot {
    screen: Option<crate::tmux::Screen>,
    pending: Vec<Vec<u8>>,
}

/// Read the replies to `Tmux::capture_command` sent through the attached client. tmux
/// orders replies among `%output` records: output before the rows is already in them,
/// so only later output is replayed. Without rows every buffered record is kept.
async fn fence_snapshot(
    rx: &mut ControlLineReceiver,
    mut pending: Vec<Vec<u8>>,
) -> Result<FencedSnapshot> {
    async fn next(rx: &mut ControlLineReceiver) -> Result<Vec<u8>> {
        match rx.recv().await {
            Some(line) => Ok(line),
            None => Err(rx.take_failure().map_or_else(
                || anyhow!("control client closed during the attach snapshot"),
                Into::into,
            )),
        }
    }
    let mut replies: Vec<Option<Vec<String>>> = Vec::with_capacity(2);
    while replies.len() < 2 {
        let line = next(rx).await?;
        if let Some(tag) = line.strip_prefix(b"%begin") {
            // Match the closing guard exactly: reply rows may start with `%end` text.
            let tag = tag.to_vec();
            let mut rows = Vec::new();
            let reply = loop {
                let line = next(rx).await?;
                if line.strip_prefix(b"%end") == Some(tag.as_slice()) {
                    break Some(rows);
                }
                if line.strip_prefix(b"%error") == Some(tag.as_slice()) {
                    break None;
                }
                rows.push(String::from_utf8_lossy(&line).into_owned());
            };
            if replies.is_empty() && reply.is_some() {
                pending.retain(|line| crate::tmux::control::parse_output(line).is_none());
            }
            replies.push(reply);
        } else {
            let exit = line.starts_with(b"%exit");
            pending.push(line);
            if exit {
                // The reader loop handles exit; this snapshot can no longer be fenced.
                return Ok(FencedSnapshot {
                    screen: None,
                    pending,
                });
            }
        }
    }
    let mut replies = replies.into_iter();
    let rows = replies.next().flatten();
    let metadata = replies.next().flatten().unwrap_or_default().join("\n");
    let screen = rows.map(|rows| crate::tmux::Screen::from_capture(rows, &metadata));
    Ok(FencedSnapshot { screen, pending })
}

fn spawn_control_reader(master: std::fs::File) -> ControlLineReceiver {
    let (tx, rx) = mpsc::channel::<Vec<u8>>(CONTROL_QUEUE_CHUNKS);
    let receiver = ControlLineReceiver::new(rx);
    let failure = receiver.failure.clone();
    std::thread::spawn(move || {
        use std::io::Read;

        let mut reader = std::io::BufReader::new(master);
        let mut chunk = vec![0u8; CONTROL_QUEUE_CHUNK_BYTES];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    let mut data =
                        std::mem::replace(&mut chunk, vec![0u8; CONTROL_QUEUE_CHUNK_BYTES]);
                    data.truncate(n);
                    // blocking_send applies backpressure without dropping terminal bytes. If
                    // the async receiver is cancelled, it returns immediately and releases the
                    // reader thread even when the queue was full.
                    if tx.blocking_send(data).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    *failure.lock().unwrap_or_else(|error| error.into_inner()) = Some(error);
                    break;
                }
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests;
