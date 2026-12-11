//! Pane output subscription over a tmux control-mode client.
//! Callers see terminal bytes, the pane's exit and a snapshot fenced against that output;
//! control-mode framing, the attach handshake and the capture command stay here.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use tokio::process::Child;
use tokio::sync::mpsc;

use super::{SCROLLBACK_LINES, Screen, Tmux, control::parse_output};

const ATTACH_TIMEOUT: Duration = Duration::from_secs(5);

// Limit queued transport bytes without limiting line size.
// tmux escapes newlines inside %output. The asynchronous receiver joins fixed-size chunks into control lines.
// This preserves every terminal byte, including long logical lines.
pub(super) const QUEUE_CHUNK_BYTES: usize = 16 * 1024;
const QUEUE_CHUNKS: usize = 256;

/// What a subscribed pane produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaneEvent {
    /// Raw terminal bytes. A UTF-8 character can be split across events.
    Output(Vec<u8>),
    /// The client detached: the pane exited or its session ended.
    Exit,
}

impl PaneEvent {
    /// Decode one control-mode line. Command replies and notifications other than
    /// pane output and exit carry nothing for the terminal mirror.
    pub(crate) fn decode(line: &[u8]) -> Option<Self> {
        if let Some(bytes) = parse_output(line) {
            Some(Self::Output(bytes))
        } else if line.starts_with(b"%exit") {
            Some(Self::Exit)
        } else {
            None
        }
    }
}

/// The handshake did not finish in time. Its text holds no tmux output, so callers
/// that redact transport errors can still report it.
#[derive(Debug)]
pub(crate) struct AttachTimeout(Duration);

impl std::fmt::Display for AttachTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "did not become ready within {:?}", self.0)
    }
}

impl std::error::Error for AttachTimeout {}

/// A live subscription. Output after `snapshot` is in `replay`, then in `output`.
pub(crate) struct Subscription {
    pub(crate) client: Client,
    pub(crate) output: PaneOutput,
    /// The pane as tmux held it when output was fenced; `None` if capture failed.
    pub(crate) snapshot: Option<Screen>,
    /// Events received during the handshake that the snapshot does not contain.
    pub(crate) replay: Vec<PaneEvent>,
}

/// The control client process that keeps the subscription attached.
pub(crate) struct Client {
    child: Child,
}

impl Client {
    /// Stop the client and wait for it so it releases the PTY slave.
    /// `kill_on_drop` does not wait, and cleanup could otherwise race process exit.
    pub(crate) async fn stop(&mut self) -> std::io::Result<()> {
        self.child.kill().await
    }
}

/// Pane events in arrival order.
pub(crate) struct PaneOutput {
    lines: LineReceiver,
}

impl PaneOutput {
    /// Cancel-safe: a cancelled call loses no event, including one split across reads.
    pub(crate) async fn recv(&mut self) -> Option<PaneEvent> {
        loop {
            let line = self.lines.recv().await?;
            if let Some(event) = PaneEvent::decode(&line) {
                return Some(event);
            }
        }
    }

    /// The transport read error that ended the stream, if any.
    pub(crate) fn take_failure(&self) -> Option<std::io::Error> {
        self.lines.take_failure()
    }

    /// Control-mode transport chunks, as the reader thread queues them.
    #[cfg(test)]
    pub(crate) fn from_chunks(rx: mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            lines: LineReceiver::new(rx),
        }
    }
}

impl Tmux {
    /// Attach a control client at the given size, fence a capture against its output,
    /// and return both. Failure stops and reaps the client before returning.
    pub(crate) async fn subscribe(&self, name: &str, cols: u16, rows: u16) -> Result<Subscription> {
        // A stalled test child always runs out the clock, so tests need not wait for all of it.
        #[cfg(test)]
        let limit = if self.faults.next_attach_stalls() {
            Duration::from_secs(1)
        } else {
            ATTACH_TIMEOUT
        };
        #[cfg(not(test))]
        let limit = ATTACH_TIMEOUT;
        let (child, master) = self.control_attach(name, cols, rows)?;
        let mut client = Client { child };
        let writer = master.try_clone();
        let mut lines = spawn_line_reader(master);
        let handshake = async {
            let pending = wait_for_attach(&mut lines).await?;
            let command = Tmux::capture_command(name, SCROLLBACK_LINES);
            let mut writer = writer?;
            tokio::task::spawn_blocking(move || {
                use std::io::Write;
                writer.write_all(command.as_bytes())
            })
            .await??;
            fence_snapshot(&mut lines, pending).await
        };
        let handshake = match tokio::time::timeout(limit, handshake).await {
            Ok(result) => result,
            Err(_) => Err(AttachTimeout(limit).into()),
        };
        match handshake {
            Ok(FencedSnapshot { screen, pending }) => Ok(Subscription {
                client,
                output: PaneOutput { lines },
                snapshot: screen,
                replay: pending
                    .iter()
                    .filter_map(|line| PaneEvent::decode(line))
                    .collect(),
            }),
            Err(error) => {
                if let Err(stop) = client.stop().await {
                    tracing::debug!("stopping control client for {name}: {stop}");
                }
                Err(error)
            }
        }
    }
}

struct LineReceiver {
    rx: mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
    // Consumed bytes stay in place until the current chunk has been scanned.
    consumed: usize,
    searched: usize,
    failure: Arc<Mutex<Option<std::io::Error>>>,
}

impl LineReceiver {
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
    // Limit queued transport memory to QUEUE_CHUNKS * QUEUE_CHUNK_BYTES.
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
                if self.pending.len() - self.consumed < QUEUE_CHUNK_BYTES
                    && self.pending.capacity() > QUEUE_CHUNK_BYTES * 2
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

async fn wait_for_attach(rx: &mut LineReceiver) -> Result<Vec<Vec<u8>>> {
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
    screen: Option<Screen>,
    pending: Vec<Vec<u8>>,
}

/// Read the replies to `Tmux::capture_command` sent through the attached client. tmux
/// orders replies among `%output` records: output before the rows is already in them,
/// so only later output is replayed. Without rows every buffered record is kept.
async fn fence_snapshot(
    rx: &mut LineReceiver,
    mut pending: Vec<Vec<u8>>,
) -> Result<FencedSnapshot> {
    async fn next(rx: &mut LineReceiver) -> Result<Vec<u8>> {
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
                pending.retain(|line| parse_output(line).is_none());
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
    let screen = rows.map(|rows| Screen::from_capture(rows, &metadata));
    Ok(FencedSnapshot { screen, pending })
}

fn spawn_line_reader(master: std::fs::File) -> LineReceiver {
    let (tx, rx) = mpsc::channel::<Vec<u8>>(QUEUE_CHUNKS);
    let receiver = LineReceiver::new(rx);
    let failure = receiver.failure.clone();
    std::thread::spawn(move || {
        use std::io::Read;

        let mut reader = std::io::BufReader::new(master);
        let mut chunk = vec![0u8; QUEUE_CHUNK_BYTES];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    let mut data = std::mem::replace(&mut chunk, vec![0u8; QUEUE_CHUNK_BYTES]);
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
#[path = "stream_tests.rs"]
mod tests;
