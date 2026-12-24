//! Input into a session's pane: key names, raw bytes and pastes. Small requests use the
//! persistent control client (`commands`); a request it never sent runs as its own tmux
//! process, and large pastes stream through `load-buffer` stdin.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::process::Command;

use super::{Tmux, commands, pane_target};

/// Larger pastes load through the process path's stdin instead of one control line.
const CONTROL_PASTE_LIMIT: usize = 4096;

impl Tmux {
    /// Input runs on the persistent control client; a request it never started runs as
    /// its own tmux process instead.
    async fn run_input(&self, session: &str, args: &[&str]) -> Result<String> {
        self.run_control(session, &[args]).await
    }

    /// `keys` are tmux key names (Enter, C-c, Up) or literal text when `literal`.
    pub async fn send_keys(&self, name: &str, keys: &[String], literal: bool) -> Result<()> {
        if literal {
            let text = keys.concat();
            if text.is_empty() {
                return Ok(());
            }
            return self.send_text(name, &text).await;
        }
        // Validate the whole batch before sending anything. tmux recognizes
        // trailing semicolons (including `;` and `;;`) before parsing key names.
        if keys.iter().any(|key| key.ends_with(';')) {
            bail!("tmux key names must not end with a semicolon");
        }
        let target = pane_target(name);
        let shift_enter = if keys.iter().any(|key| key == "S-Enter") {
            // Non-UTF-8 tmux clients sanitize embedded newlines to underscores.
            // Use a printable separator; the key mode cannot contain a colon.
            let mode = self
                .run_input(
                    name,
                    &[
                        "display-message",
                        "-p",
                        "-t",
                        &target,
                        "#{pane_key_mode}:#{pane_current_command}",
                    ],
                )
                .await?;
            let (mode, command) = mode
                .trim_end_matches('\n')
                .split_once(':')
                .context("tmux Shift+Enter foreground metadata")?;
            shift_enter_key(mode, command)
        } else {
            "S-Enter"
        };
        let mut args: Vec<&str> = vec!["send-keys", "-t", &target, "--"];
        args.extend(keys.iter().map(|key| {
            if key == "S-Enter" {
                shift_enter
            } else {
                key.as_str()
            }
        }));
        self.run_input(name, &args).await?;
        Ok(())
    }

    /// Typed text as one `send-keys -l` on the control client, whose quoting keeps every
    /// byte literal. A buffer would serve too, but tmux announces each buffer change to
    /// every control client on the server, waking every session's pane reader per key.
    /// Text too long for one control line, or one the client never sent, pastes through
    /// a buffer instead: in a process's argv even a quoted trailing semicolon can start
    /// another command. Neither path adds paste-mode markers to ordinary key input.
    ///
    /// `send-keys -l` translates each character as a key, and tmux 3.8a drops C0 bytes
    /// for an application in modifyOtherKeys mode 2, which an adopted server with
    /// `extended-keys` on allows (turning the option off later leaves the pane's mode).
    /// So text holding control bytes pastes from a buffer, which writes bytes verbatim;
    /// typed text from the browser is printable, and named keys carry its controls.
    async fn send_text(&self, name: &str, text: &str) -> Result<()> {
        if has_control_bytes(text) {
            return self.paste_buffer(name, text.as_bytes(), false).await;
        }
        if text.len() <= CONTROL_PASTE_LIMIT {
            let target = pane_target(name);
            let send: &[&[u8]] = &[
                b"send-keys",
                b"-l",
                b"-t",
                target.as_bytes(),
                b"--",
                text.as_bytes(),
            ];
            match self.commands.run(&self.socket_args(), name, &[send]).await {
                commands::Delivery::Replied(result) => return result.map(drop),
                commands::Delivery::NotSent => self.note_control_fallback(),
            }
        }
        let paste = self.paste_args(name, false).await?;
        self.load_and_paste(name, text.as_bytes(), &paste).await
    }

    /// `send-keys -H` is hex, so mouse reports and escape sequences reach the app
    /// verbatim.
    pub async fn send_bytes(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let target = pane_target(name);
        let hexes: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut args: Vec<&str> = vec!["send-keys", "-t", &target, "-H"];
        args.extend(hexes.iter().map(String::as_str));
        self.run_input(name, &args).await?;
        Ok(())
    }

    /// Use a separate tmux buffer for each session's large payloads.
    /// Measured with a raw-mode reader on tmux 3.7c: `send-keys -t probe:.0 -H`
    /// delivered 996 bytes; 997 delivered none and failed with "command too long".
    /// Load from stdin and paste in one ordered tmux command list. Paste with `-r`
    /// to preserve newlines. Delete the buffer after use.
    ///
    /// Bracketed paste mode groups a large paste into one terminal event.
    /// This prevents Codex from splitting the paste when PTY reads pause.
    pub async fn paste_bytes(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let _perf = crate::perf::timer("input-paste-tmux");
        self.paste_buffer(name, bytes, true).await
    }

    /// A `bracketed` paste loses any paste markers of its own: one that closes the paste
    /// would leave the rest of the text as typed keys, and a shell runs those.
    pub(super) async fn paste_buffer(
        &self,
        name: &str,
        bytes: &[u8],
        bracketed: bool,
    ) -> Result<()> {
        let unmarked = bracketed.then(|| without_paste_markers(bytes));
        let bytes = unmarked.as_deref().unwrap_or(bytes);
        if unmarked.is_some() && bytes.is_empty() {
            return Ok(());
        }
        let paste = self.paste_args(name, bracketed).await?;
        // Small pastes fit one control line; larger ones stream through stdin below.
        if !bytes.is_empty() && bytes.len() <= CONTROL_PASTE_LIMIT {
            let buf = paste_buffer_name(name);
            let set: &[&[u8]] = &[b"set-buffer", b"-b", buf.as_bytes(), b"--", bytes];
            let paste: Vec<&[u8]> = paste.iter().map(|arg| arg.as_bytes()).collect();
            match self
                .commands
                .run(&self.socket_args(), name, &[set, &paste])
                .await
            {
                commands::Delivery::Replied(result) => return result.map(drop),
                commands::Delivery::NotSent => self.note_control_fallback(),
            }
        }
        self.load_and_paste(name, bytes, &paste).await
    }

    /// `paste-buffer` from the session's buffer, deleting it after use.
    async fn paste_args(&self, name: &str, bracketed: bool) -> Result<Vec<String>> {
        // tmux 3.8 escapes control bytes by default; older servers paste them raw.
        // Query the connected server's command contract rather than the client version.
        let verbatim = self
            .verbatim_paste
            .get_or_try_init(|| async {
                let commands = self.run(&["list-commands"]).await?;
                Ok::<bool, anyhow::Error>(paste_supports_verbatim(&commands))
            })
            .await?;
        let flags: &[&str] = match (*verbatim, bracketed) {
            (true, true) => &["-S", "-p"],
            (true, false) => &["-S"],
            (false, true) => &["-p"],
            (false, false) => &[],
        };
        let mut paste: Vec<String> = ["paste-buffer", "-d", "-r", "-b"].map(String::from).into();
        paste.extend([paste_buffer_name(name), "-t".into(), pane_target(name)]);
        paste.extend(flags.iter().map(|flag| flag.to_string()));
        Ok(paste)
    }

    /// Load `bytes` from a tmux process's stdin and paste them in one ordered command list.
    async fn load_and_paste(&self, name: &str, bytes: &[u8], paste: &[String]) -> Result<()> {
        use tokio::io::AsyncWriteExt;

        let buf = paste_buffer_name(name);
        let mut child = Command::new("tmux")
            .args(self.socket_args())
            .args(["load-buffer", "-b", buf.as_str(), "-"])
            .arg(";")
            .args(paste)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        // Close stdin before waiting. tmux waits for EOF, so an open stream would block completion.
        {
            let mut stdin = child.stdin.take().context("load-buffer stdin")?;
            stdin.write_all(bytes).await?;
            stdin.shutdown().await?;
        }
        let out = child.wait_with_output().await?;
        if !out.status.success() {
            bail!(
                "tmux paste failed: {}",
                crate::sandbox::sanitize_diagnostic(&String::from_utf8_lossy(&out.stderr))
            );
        }
        Ok(())
    }
}

/// `bytes` without `ESC[200~` and `ESC[201~`. Each byte is checked against what is kept so
/// far, so removing one marker never joins the bytes around it into another.
pub(super) fn without_paste_markers(bytes: &[u8]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(bytes.len());
    for &byte in bytes {
        kept.push(byte);
        if byte == b'~' && (kept.ends_with(b"\x1b[200~") || kept.ends_with(b"\x1b[201~")) {
            kept.truncate(kept.len() - b"\x1b[200~".len());
        }
    }
    kept
}

fn paste_buffer_name(name: &str) -> String {
    format!("slopworld-{name}")
}

pub(super) fn shift_enter_key(mode: &str, command: &str) -> &'static str {
    match mode {
        // Honor the format requested by an application, including an enhanced shell.
        "Ext 1" | "Ext 2" => "S-Enter",
        "VT10x" if crate::sandbox::is_shell_command(command) => "Enter",
        // Legacy agents accept CSI-u without negotiating it. In particular, sandboxed
        // agents cannot probe the host tmux socket. Keep their multiline input working.
        // This constant is safe in tmux argv: it cannot end a command with a semicolon.
        _ => "\x1b[13;2u",
    }
}

pub(super) fn paste_supports_verbatim(commands: &str) -> bool {
    commands
        .lines()
        .find(|line| line.starts_with("paste-buffer "))
        .is_some_and(|line| {
            line.split_whitespace()
                .any(|word| word.starts_with("[-") && word.contains('S'))
        })
}

/// C0 controls and DEL, which `send-keys -l` may turn into extended key reports.
fn has_control_bytes(text: &str) -> bool {
    text.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
}
