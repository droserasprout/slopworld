//! Persistent `tmux -C` command client for per-keystroke input and title marks. `mod.rs`
//! builds the commands and owns the per-call process fallback; `control` decodes reader
//! output.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

/// Result of offering commands to the control client.
pub(super) enum Delivery {
    /// tmux ran the commands; the text is their output, as a process would print it.
    Replied(Result<String>),
    /// No command started, so the caller may run the request another way.
    NotSent,
}

/// One control client per tmux server, started on demand and replaced after it exits.
#[derive(Default)]
pub(super) struct CommandClient {
    slot: Mutex<Slot>,
    #[cfg(test)]
    pub(super) test: TestControls,
}

#[cfg(test)]
#[derive(Default)]
pub(super) struct TestControls {
    /// Shell script run in place of the next tmux control client.
    pub(super) fake_next: Mutex<Option<String>>,
    pub(super) connects: std::sync::atomic::AtomicUsize,
    pub(super) fallbacks: std::sync::atomic::AtomicUsize,
    /// Offer nothing to the control client, as before it existed.
    pub(super) disabled: std::sync::atomic::AtomicBool,
}

#[derive(Default)]
struct Slot {
    connection: Option<Connection>,
    retry_at: Option<Instant>,
    delay: Duration,
}

impl Slot {
    // A client that cannot start (refused attach, old tmux) is retried at growing intervals.
    fn back_off(&mut self) {
        self.delay = (self.delay * 2).clamp(Duration::from_secs(2), Duration::from_secs(60));
        self.retry_at = Some(Instant::now() + self.delay);
    }
}

struct Connection {
    requests: mpsc::UnboundedSender<Request>,
    pending: Arc<Mutex<Pending>>,
}

struct Request {
    line: String,
    waiter: Waiter,
}

/// Replies come back in the order requests were written. Each line holds one
/// command, so it produces exactly one `%begin` block flagged as ours.
#[derive(Default)]
struct Pending {
    closed: bool,
    answered: bool,
    waiters: VecDeque<Waiter>,
}

struct Waiter {
    commands: usize,
    begun: bool,
    output: String,
    error: Option<String>,
    reply: oneshot::Sender<Delivery>,
}

impl CommandClient {
    /// Run commands in order on the control client, connecting through `session`
    /// when no client is live. A caller cancelled while waiting leaves its reply
    /// slot in place, so later callers still receive their own replies.
    pub(super) async fn run(
        &self,
        socket_args: &[&str],
        session: &str,
        commands: &[&[&[u8]]],
    ) -> Delivery {
        #[cfg(test)]
        if self.test.disabled.load(std::sync::atomic::Ordering::SeqCst) {
            return Delivery::NotSent;
        }
        let Some(line) = commands
            .iter()
            .map(|args| command_line(args))
            .collect::<Option<Vec<_>>>()
        else {
            return Delivery::NotSent;
        };
        let (reply, answer) = oneshot::channel();
        let request = Request {
            line: line.concat(),
            waiter: Waiter {
                commands: commands.len(),
                begun: false,
                output: String::new(),
                error: None,
                reply,
            },
        };
        {
            let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            if slot.connection.as_ref().is_none_or(Connection::closed) {
                // Only a client that never answered counts as a failed start.
                if let Some(old) = slot.connection.take() {
                    if old.answered() {
                        *slot = Slot::default();
                    } else {
                        slot.back_off();
                    }
                }
                if slot.retry_at.is_some_and(|at| Instant::now() < at) {
                    return Delivery::NotSent;
                }
                slot.connection = match self.connect(socket_args, session) {
                    Ok(live) => Some(live),
                    Err(error) => {
                        tracing::debug!("cannot start tmux command client: {error:#}");
                        slot.back_off();
                        None
                    }
                };
            }
            let Some(live) = slot.connection.as_ref() else {
                return Delivery::NotSent;
            };
            if live.requests.send(request).is_err() {
                return Delivery::NotSent;
            }
        }
        // A dropped sender means the writer retired the request unwritten.
        answer.await.unwrap_or(Delivery::NotSent)
    }

    #[cfg(test)]
    pub(super) fn expire_backoff_for_test(&self) {
        self.slot.lock().unwrap().retry_at = None;
    }

    /// Attach without output or sizing influence; any session can carry commands
    /// that name their own targets.
    fn connect(&self, socket_args: &[&str], session: &str) -> Result<Connection> {
        #[cfg(test)]
        self.test
            .connects
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut command = Command::new("tmux");
        command.args(socket_args).args([
            "-C",
            "attach-session",
            "-t",
            &super::session_target(session),
            "-f",
            "ignore-size,no-output",
        ]);
        #[cfg(test)]
        let fake = self
            .test
            .fake_next
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        #[cfg(test)]
        if let Some(script) = fake {
            command = Command::new("sh");
            command.args(["-c", &script]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let pending = Arc::new(Mutex::new(Pending::default()));
        let (requests, queued) = mpsc::unbounded_channel();
        tokio::spawn(write_requests(queued, stdin, Arc::clone(&pending)));
        tokio::spawn(read_replies(child, stdout, Arc::clone(&pending)));
        Ok(Connection { requests, pending })
    }
}

impl Connection {
    fn answered(&self) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .answered
    }

    fn closed(&self) -> bool {
        self.requests.is_closed()
            || self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .closed
    }
}

/// The only writer, so a cancelled caller can never leave a partial line behind.
/// Exiting drops stdin, which ends the client and lets the reader resolve waiters.
async fn write_requests(
    mut queued: mpsc::UnboundedReceiver<Request>,
    mut stdin: ChildStdin,
    pending: Arc<Mutex<Pending>>,
) {
    while let Some(request) = queued.recv().await {
        {
            let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.closed {
                return;
            }
            // Queue before writing so the reader cannot see a reply without its waiter.
            pending.waiters.push_back(request.waiter);
        }
        if stdin.write_all(request.line.as_bytes()).await.is_err() {
            return;
        }
    }
}

async fn read_replies(mut child: Child, stdout: ChildStdout, pending: Arc<Mutex<Pending>>) {
    let mut lines = BufReader::new(stdout);
    let mut line = Vec::new();
    // The guard is `time number flags`; only the matching `%end` or `%error` closes a block.
    let mut block: Option<(Vec<u8>, bool)> = None;
    loop {
        line.clear();
        match lines.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        match block.take() {
            None => {
                let Some(guard) = line.strip_prefix(b"%begin ".as_slice()) else {
                    continue;
                };
                // tmux sets flag 1 on commands read from this client; hooks use 0.
                let ours = guard
                    .rsplit(|&b| b == b' ')
                    .next()
                    .and_then(|flags| std::str::from_utf8(flags).ok()?.parse::<u32>().ok())
                    .is_some_and(|flags| flags & 1 != 0);
                if ours && !begin(&pending) {
                    tracing::warn!("tmux command client replied without a request");
                    break;
                }
                block = Some((guard.to_vec(), ours));
            }
            Some((guard, ours)) => {
                let end = line.strip_prefix(b"%end ".as_slice()) == Some(guard.as_slice());
                let error = line.strip_prefix(b"%error ".as_slice()) == Some(guard.as_slice());
                if end || error {
                    if ours {
                        finish(&pending, error);
                    }
                    continue;
                }
                if ours {
                    append(&pending, &line);
                }
                block = Some((guard, ours));
            }
        }
    }
    close(&pending);
    drop(child.start_kill());
    drop(child.wait().await);
}

fn begin(pending: &Mutex<Pending>) -> bool {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    let Some(waiter) = pending.waiters.front_mut() else {
        return false;
    };
    waiter.begun = true;
    true
}

fn append(pending: &Mutex<Pending>, line: &[u8]) {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(waiter) = pending.waiters.front_mut() {
        waiter.output.push_str(&String::from_utf8_lossy(line));
        waiter.output.push('\n');
    }
}

fn finish(pending: &Mutex<Pending>, failed: bool) {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    let Some(waiter) = pending.waiters.front_mut() else {
        return;
    };
    waiter.begun = false;
    waiter.commands = waiter.commands.saturating_sub(1);
    if failed && waiter.error.is_none() {
        waiter.error = Some(std::mem::take(&mut waiter.output));
    }
    if waiter.commands > 0 {
        return;
    }
    let Some(waiter) = pending.waiters.pop_front() else {
        return;
    };
    pending.answered = true;
    let result = match waiter.error {
        Some(error) => Err(anyhow!(
            "tmux command failed: {}",
            crate::sandbox::sanitize_diagnostic(&error)
        )),
        None => Ok(waiter.output),
    };
    // The caller may have been cancelled; its slot still had to be consumed.
    drop(waiter.reply.send(Delivery::Replied(result)));
}

/// tmux prints `%begin` before a command runs and flushes output before exiting, so
/// a request with no command in progress never ran its remaining commands. Requests
/// must be safe to repeat after any completed prefix (only `set-buffer` precedes).
fn close(pending: &Mutex<Pending>) {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    pending.closed = true;
    for waiter in pending.waiters.drain(..) {
        let delivery = if waiter.begun {
            Delivery::Replied(Err(anyhow!(
                "tmux command client exited while a command was running"
            )))
        } else {
            Delivery::NotSent
        };
        drop(waiter.reply.send(delivery));
    }
}

/// Quote every argument so the control parser yields it unchanged: bytes outside a
/// small safe set become octal escapes. NUL cannot be represented, so it returns `None`.
fn command_line(args: &[&[u8]]) -> Option<String> {
    let mut line = String::new();
    for arg in args {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push('"');
        for &byte in *arg {
            match byte {
                0 => return None,
                b'a'..=b'z'
                | b'A'..=b'Z'
                | b'0'..=b'9'
                | b'-'
                | b'_'
                | b'.'
                | b'/'
                | b':'
                | b'='
                | b','
                | b' ' => line.push(char::from(byte)),
                _ => line.push_str(&format!("\\{byte:03o}")),
            }
        }
        line.push('"');
    }
    line.push('\n');
    Some(line)
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
