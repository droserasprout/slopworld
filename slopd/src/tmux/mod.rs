//! tmux session transport. `metadata` owns per-session recovery options; `server` owns
//! startup and readiness.

mod commands;
mod control;
#[cfg(test)]
mod faults;
mod input;
mod metadata;
mod music;
mod pane;
mod server;
mod stream;
mod titles;

pub use metadata::WorkerMetadata;
pub(crate) use pane::PLACEHOLDER_ARGV;
pub(crate) use stream::{AttachTimeout, Client, PaneEvent, PaneOutput, Subscription};

use std::borrow::Cow;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result, bail};
use tokio::process::{Child, Command};

/// History retained by tmux and requested when attaching a terminal reader.
pub const SCROLLBACK_LINES: u32 = 10_000;

/// Private socket name, cached for the daemon lifetime.
/// `SLOPD_TMUX_SOCKET` overrides `slopworld` for isolated daemon instances.
pub fn tmux_socket() -> &'static str {
    static SOCKET: OnceLock<String> = OnceLock::new();
    SOCKET.get_or_init(|| {
        std::env::var("SLOPD_TMUX_SOCKET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "slopworld".to_string())
    })
}

// tmux otherwise counts newer emoji modifiers as separate wide characters (for example
// 🤝🏻 occupies four cells and 🫱🏻‍🫲🏼 six). Its emoji grapheme handling collapses the
// complete sequence to two cells when modifiers have zero width.
const EMOJI_MODIFIER_WIDTHS: &str = "U+1F3FB-U+1F3FF=0";

/// The colors terminals draw unstyled cells with, as RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalColors {
    pub foreground: [u8; 3],
    pub background: [u8; 3],
}

/// Use a private server socket to keep daemon sessions separate from the user's tmux sessions.
#[derive(Clone)]
pub struct Tmux {
    socket: String,
    verbatim_paste: Arc<tokio::sync::OnceCell<bool>>,
    /// Whether the server holds every title itself (tmux 3.8), so none needs a mark.
    /// Probed with the title hooks; until then titles are marked.
    keeps_titles: Arc<std::sync::atomic::AtomicBool>,
    commands: Arc<commands::CommandClient>,
    terminal_colors: Arc<tokio::sync::Mutex<Option<TerminalColors>>>,
    /// Names this daemon process's startup-input records apart from a previous daemon's.
    instance: Arc<str>,
    #[cfg(test)]
    faults: Arc<faults::TestFaults>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostMetadata {
    pub path: Option<String>,
    pub command: Option<String>,
}

pub struct Screen {
    pub bracketed_paste: bool,
    pub mouse: MouseModes,
    pub lines: Vec<String>,
    pub cx: u16,
    pub cy: u16,
    /// Application title retained by tmux from OSC 0/2 or ESC k.
    /// The tmux server preserves the title after a daemon restart without another title update from the application.
    pub title: String,
    /// Whether the pane uses the alternate screen.
    /// Read this state from tmux to restore the emulator mode after a daemon restart.
    /// Otherwise, `alt_screen` remains false and wheel events scroll history instead of reaching the application.
    pub alt_screen: bool,
    /// Cursor and screen modes an application usually sets once (SW-271).
    pub modes: ScreenModes,
}

impl Screen {
    /// `lines` are the captured rows without the final newline; `metadata` answers `CAPTURE_FORMAT`.
    pub(crate) fn from_capture(lines: Vec<String>, metadata: &str) -> Self {
        let metadata = CaptureMetadata::parse(metadata);
        Self {
            bracketed_paste: metadata.bracketed_paste,
            mouse: metadata.mouse,
            lines,
            cx: metadata.cx,
            cy: metadata.cy,
            title: metadata.title,
            alt_screen: metadata.alt_screen,
            modes: metadata.modes,
        }
    }
}

/// Cursor and screen modes retained by the surviving pane. Applications such as
/// ncurses (`curs_set(0)`), a shell's vi-mode cursor or apt's progress region set
/// these once, so a reattached mirror must replay them. `Default` is a fresh
/// terminal's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenModes {
    /// DECTCEM (`?25`).
    pub cursor_visible: bool,
    /// DECSCUSR shape; `None` is the terminal's default style.
    pub cursor_shape: Option<CursorShape>,
    pub cursor_blinking: bool,
    /// DECSTBM rows, zero-based and inclusive, as tmux reports them.
    pub scroll_region: Option<(u16, u16)>,
    /// DECAWM (`?7`).
    pub autowrap: bool,
    /// IRM (`4`).
    pub insert: bool,
    /// DECOM (`?6`): cursor addressing relative to the scroll region.
    pub origin: bool,
}

impl Default for ScreenModes {
    fn default() -> Self {
        Self {
            cursor_visible: true,
            cursor_shape: None,
            cursor_blinking: false,
            scroll_region: None,
            autowrap: true,
            insert: false,
            origin: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Bar,
}

/// Application mouse tracking and encoding retained by the surviving pane.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MouseModes {
    pub standard: bool,
    pub button: bool,
    pub all: bool,
    pub utf8: bool,
    pub sgr: bool,
}

/// Exact session target; a bare `-t name` falls back to siblings such as `name-2`.
/// `check_name` rejects `$`, which tmux still reads as an id after `=`.
fn session_target(name: &str) -> String {
    format!("={name}")
}

/// The session's current window. Pane-typed commands (`set-option`, `set-hook`) try a
/// bare name as a window first, so `:` forces the session part.
fn window_target(name: &str) -> String {
    format!("={name}:")
}

fn pane_target(name: &str) -> String {
    format!("={name}:.0")
}

/// An argument tmux reads as text. Its argv parser ends a command at an argument's
/// trailing `;`, even after `--`, unless a backslash precedes it. Every argument that
/// carries outside text (paths, commands, option values) goes through this.
fn literal(value: &str) -> Cow<'_, str> {
    match value.strip_suffix(';') {
        Some(rest) => Cow::Owned(format!(r"{rest}\;")),
        None => Cow::Borrowed(value),
    }
}

/// A tmux version as `#{version}` or `tmux -V` spells it: `3.7`, `3.6a` and `next-3.8`
/// give (major, minor); `master` gives none.
pub(crate) fn version_number(version: &str) -> Option<(u32, u32)> {
    let version = version.strip_prefix("next-").unwrap_or(version);
    let (major, rest) = version.split_once('.')?;
    let minor: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// A `-c` start directory for `new-session` and `respawn-pane`. tmux format-expands it,
/// and a `#(...)` there runs a shell job on the tmux server, outside any sandbox; `##`,
/// `#H` or `#{...}` change the path, and tmux then starts the pane in $HOME instead.
fn start_directory(dir: &str) -> String {
    literal(&dir.replace('#', "##")).into_owned()
}

impl Tmux {
    pub fn new(socket: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            verbatim_paste: Arc::default(),
            keeps_titles: Arc::default(),
            commands: Arc::default(),
            terminal_colors: Arc::default(),
            instance: uuid::Uuid::new_v4().simple().to_string().into(),
            #[cfg(test)]
            faults: Arc::default(),
        }
    }

    /// `-u` keeps the client UTF-8 without a UTF-8 locale (the sidecar sets none);
    /// otherwise tmux turns non-ASCII into `_` and breaks host metadata framing.
    ///
    /// `-f /dev/null` keeps the operator's tmux.conf out of the private server: options
    /// such as `pane-base-index 1` break every `=name:.0` target, and others change
    /// session lifetime. tmux reads the file only when a command starts the server, but
    /// every client passes it so no start path can miss it.
    fn socket_args(&self) -> [&str; 5] {
        // Test fixtures supply absolute socket paths instead of using the host's
        // default socket directory. Production keeps its named socket contract.
        #[cfg(test)]
        if std::path::Path::new(&self.socket).is_absolute() {
            return ["-u", "-S", &self.socket, "-f", "/dev/null"];
        }
        ["-u", "-L", &self.socket, "-f", "/dev/null"]
    }

    /// Run a command list in order on the persistent control client, which quotes every
    /// byte. A list it never started runs as one tmux process, where an argument ending
    /// in `;` would end its command, so each such argument is escaped there.
    pub(super) async fn run_control(&self, session: &str, commands: &[&[&str]]) -> Result<String> {
        let lines: Vec<Vec<&[u8]>> = commands
            .iter()
            .map(|args| args.iter().map(|arg| arg.as_bytes()).collect())
            .collect();
        let lines: Vec<&[&[u8]]> = lines.iter().map(Vec::as_slice).collect();
        match self
            .commands
            .run(&self.socket_args(), session, &lines)
            .await
        {
            commands::Delivery::Replied(result) => result,
            commands::Delivery::NotSent => {
                self.note_control_fallback();
                let escaped: Vec<Vec<Cow<'_, str>>> = commands
                    .iter()
                    .map(|args| args.iter().map(|arg| literal(arg)).collect())
                    .collect();
                let mut args: Vec<&str> = Vec::new();
                for command in &escaped {
                    if !args.is_empty() {
                        args.push(";");
                    }
                    args.extend(command.iter().map(AsRef::as_ref));
                }
                self.run(&args).await
            }
        }
    }

    fn note_control_fallback(&self) {
        #[cfg(test)]
        self.commands
            .test
            .fallbacks
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    async fn run(&self, args: &[&str]) -> Result<String> {
        let stdout = self.run_bytes(args).await?;
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    }

    /// Stdout as tmux wrote it, for byte-framed output whose values need not be UTF-8.
    async fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        #[cfg(test)]
        self.faults.take_option_query(args)?;
        let out = Command::new("tmux")
            .args(self.socket_args())
            .args(args)
            .output()
            .await?;
        if !out.status.success() {
            bail!(
                "tmux command failed: {}",
                crate::sandbox::sanitize_diagnostic(&String::from_utf8_lossy(&out.stderr))
            );
        }
        Ok(out.stdout)
    }

    /// tmux exits non-zero when the server isn't running yet, which is not an error.
    pub async fn list(&self) -> Vec<String> {
        self.list_checked().await.unwrap_or_default()
    }

    pub(crate) async fn list_checked(&self) -> Result<Vec<String>> {
        self.list_sessions("#{session_name}").await
    }

    /// One formatted line per session. A running server with no sessions confirms that
    /// a departed pane is absent; other failures, such as no server or no tmux binary,
    /// must not be used as evidence of exit.
    async fn list_sessions(&self, format: &str) -> Result<Vec<String>> {
        #[cfg(test)]
        self.faults.take_list()?;
        let output = Command::new("tmux")
            .args(self.socket_args())
            .args(["list-sessions", "-F", format])
            .output()
            .await?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            if error.trim() == "no sessions" {
                return Ok(Vec::new());
            }
            bail!(
                "tmux command failed: {}",
                crate::sandbox::sanitize_diagnostic(&error)
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect())
    }

    /// Best effort: a failed listing reads as absent. Decisions that would replace or
    /// revoke a running session use `exists_checked` instead.
    pub async fn exists(&self, name: &str) -> bool {
        self.list().await.iter().any(|s| s == name)
    }

    /// Whether the session is listed; an error when tmux cannot be inspected.
    pub(crate) async fn exists_checked(&self, name: &str) -> Result<bool> {
        Ok(self.list_checked().await?.iter().any(|s| s == name))
    }

    /// Session names; a stopped server runs none. Never starts a server, and an
    /// unreadable server is an error, not an empty list.
    pub(crate) async fn list_running(&self) -> Result<Vec<String>> {
        match self.list_checked().await {
            Ok(names) => Ok(names),
            Err(error) if self.server_running().await? => Err(error),
            Err(_) => Ok(Vec::new()),
        }
    }

    pub(crate) async fn running_checked(&self, name: &str) -> Result<bool> {
        Ok(self.list_running().await?.iter().any(|s| s == name))
    }

    /// Kill a session this daemon created, by the identity `spawn` returned. A session
    /// that has since exited is already gone; a reused name is never touched.
    pub(crate) async fn kill_created(&self, id: &str) -> Result<()> {
        if !self
            .list_sessions("#{session_id}")
            .await?
            .iter()
            .any(|line| line == id)
        {
            return Ok(());
        }
        self.kill_target(id).await
    }

    /// The process tmux created for pane zero. A missing pane is a live-state observation, not a
    /// successful launch, so callers keep the saved plan and report the observation as unknown.
    pub async fn pane_pid(&self, name: &str) -> Option<u32> {
        self.run(&[
            "display-message",
            "-p",
            "-t",
            &pane_target(name),
            "#{pane_pid}",
        ])
        .await
        .ok()
        .and_then(|value| value.trim().parse().ok())
    }

    /// Batch the same panes targeted by `name:.0`: pane zero of each session's current
    /// window. Other panes/windows must never overwrite the managed terminal's cwd.
    pub async fn current_host_metadata_all(&self) -> Result<HashMap<String, HostMetadata>> {
        let format = "#{n:session_name}:#{session_name}#{n:pane_current_path}:#{pane_current_path}#{n:pane_current_command}:#{pane_current_command}";
        // Frame on the raw bytes: `n:` counts bytes, and a lossy decode of a value that is
        // not UTF-8 would change its length.
        let output = self
            .run_bytes(&[
                "list-panes",
                "-a",
                "-f",
                "#{&&:#{window_active},#{==:#{pane_index},0}}",
                "-F",
                format,
            ])
            .await?;
        parse_host_metadata_rows(&output)
            .ok_or_else(|| anyhow::anyhow!("invalid tmux host metadata framing"))
    }

    pub async fn current_path(&self, name: &str) -> Option<String> {
        let target = pane_target(name);
        // tmux cannot always inspect the cwd of a sandboxed pane whose immediate
        // process is pasta/bwrap. The launch directory is still useful for links
        // printed by agents started at the project root.
        for format in ["#{pane_current_path}", "#{pane_start_path}"] {
            if let Some(path) = self
                .run(&["display-message", "-p", "-t", &target, format])
                .await
                .ok()
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty())
            {
                return Some(path);
            }
        }
        None
    }

    pub async fn kill(&self, name: &str) -> Result<()> {
        #[cfg(test)]
        self.faults.take_kill()?;
        self.kill_target(&session_target(name)).await
    }

    async fn kill_target(&self, target: &str) -> Result<()> {
        self.run(&["kill-session", "-t", target]).await?;
        Ok(())
    }

    /// `-e` preserves SGR escape sequences.
    /// Capture tmux scrollback to restore history that the emulator loses during a daemon restart.
    pub async fn capture(&self, name: &str, history: u32) -> Result<Screen> {
        let target = pane_target(name);
        let start = format!("-{history}");
        let mut args: Vec<&str> = vec!["capture-pane", "-p", "-e", "-t", &target];
        if history > 0 {
            args.extend(["-S", start.as_str()]);
        }
        let body = self.run(&args).await?;
        let pos = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                titles::CAPTURE_FORMAT,
            ])
            .await
            .unwrap_or_default();

        // Drop the trailing newline to avoid an extra row shifting content above the cursor.
        let body = body.strip_suffix('\n').unwrap_or(&body);
        Ok(Screen::from_capture(
            body.split('\n').map(str::to_string).collect(),
            &pos,
        ))
    }

    /// The same snapshot as `capture`, as one control-client command line. Its two reply
    /// blocks (rows, then `display-message` metadata) feed `Screen::from_capture`.
    fn capture_command(name: &str, history: u32) -> String {
        // tmux parses single quotes like a shell; `'\''` keeps a quote in the name.
        let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
        let target = quote(&pane_target(name));
        let start = if history > 0 {
            format!(" -S -{history}")
        } else {
            String::new()
        };
        format!(
            "capture-pane -p -e -t {target}{start} ; display-message -p -t {target} {}\n",
            quote(titles::CAPTURE_FORMAT)
        )
    }

    /// Use a PTY so the control client's standard streams pass `isatty`.
    /// tmux detaches clients whose streams are not terminals, which would make live sessions appear stopped.
    /// Return the child to keep the connection active. `kill_on_drop` terminates it with the reader task.
    fn control_attach(&self, name: &str, cols: u16, rows: u16) -> Result<(Child, std::fs::File)> {
        #[cfg(test)]
        self.faults.take_attach()?;
        use nix::pty::{Winsize, openpty};

        let ws = Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(Some(&ws), None)?;

        let mut command = Command::new("tmux");
        command
            .args(self.socket_args())
            .args(["-C", "attach", "-t", &session_target(name)]);
        // A real child retaining the PTY exercises timeout cleanup and reaping.
        #[cfg(test)]
        let stalled = self.faults.take_stalled_attach();
        #[cfg(test)]
        if stalled.is_some() {
            command = Command::new("sleep");
            command.arg("60");
        }
        let child = command
            .stdin(Stdio::from(pty.slave.try_clone()?))
            .stdout(Stdio::from(pty.slave.try_clone()?))
            .stderr(Stdio::from(pty.slave))
            .kill_on_drop(true)
            .spawn()?;

        #[cfg(test)]
        if let Some(started) = stalled {
            started
                .send(child.id().context("stalled control child has no PID")?)
                .map_err(|pid| {
                    anyhow::anyhow!("stalled control test receiver dropped for child {pid}")
                })?;
        }
        Ok((child, std::fs::File::from(pty.master)))
    }

    /// Exact window target: tmux matches window names first, and every sandboxed
    /// window is named `bwrap`.
    pub async fn resize(&self, name: &str, cols: u16, rows: u16) -> Result<()> {
        let target = window_target(name);
        let cols = cols.to_string();
        let rows = rows.to_string();
        self.run(&["resize-window", "-t", &target, "-x", &cols, "-y", &rows])
            .await?;
        Ok(())
    }

    /// Read the terminal size that tmux preserves after the daemon stops.
    pub async fn size(&self, name: &str) -> Option<(u16, u16)> {
        let target = window_target(name);
        let out = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                &target,
                "#{window_width} #{window_height}",
            ])
            .await
            .ok()?;
        let mut it = out.split_whitespace();
        let cols = it.next()?.parse().ok()?;
        let rows = it.next()?.parse().ok()?;
        Some((cols, rows))
    }

    /// Report whether the pane's application is on the alternate screen.
    pub async fn alternate_on(&self, name: &str) -> Option<bool> {
        let target = pane_target(name);
        let out = self
            .run(&["display-message", "-p", "-t", &target, "#{alternate_on}"])
            .await
            .ok()?;
        Some(out.trim() == "1")
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CaptureMetadata {
    bracketed_paste: bool,
    cx: u16,
    cy: u16,
    alt_screen: bool,
    mouse: MouseModes,
    modes: ScreenModes,
    title: String,
}

impl CaptureMetadata {
    /// Preserve title spaces; missing or malformed fields use startup defaults.
    fn parse(response: &str) -> Self {
        let mut fields = response.splitn(18, ' ');
        let mut next = || fields.next().map(str::trim_end);
        let bracketed_paste = next() == Some("1");
        let cx = next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let cy = next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let alt_screen = next() == Some("1");
        let mouse = MouseModes {
            standard: next() == Some("1"),
            button: next() == Some("1"),
            all: next() == Some("1"),
            utf8: next() == Some("1"),
            sgr: next() == Some("1"),
        };
        let defaults = ScreenModes::default();
        let cursor_visible = next() != Some("0");
        let cursor_shape = match next() {
            Some("block") => Some(CursorShape::Block),
            Some("underline") => Some(CursorShape::Underline),
            Some("bar") => Some(CursorShape::Bar),
            _ => defaults.cursor_shape,
        };
        let cursor_blinking = next() == Some("1");
        let upper: Option<u16> = next().and_then(|v| v.parse().ok());
        let lower: Option<u16> = next().and_then(|v| v.parse().ok());
        let modes = ScreenModes {
            cursor_visible,
            cursor_shape,
            cursor_blinking,
            scroll_region: upper.zip(lower).filter(|(upper, lower)| upper < lower),
            autowrap: next() != Some("0"),
            insert: next() == Some("1"),
            origin: next() == Some("1"),
        };
        Self {
            bracketed_paste,
            cx,
            cy,
            alt_screen,
            mouse,
            modes,
            title: clean_title(fields.next().unwrap_or("")),
        }
    }
}

/// Strip controls so restored titles cannot inject escape sequences. tmux takes any APC
/// string as a pane title, so a Kitty graphics command such as Claude Code's support query
/// (ESC _ Gi=31,a=q;AAAA ESC \) lands there too; that is no title. The live stream's own
/// title replaces it at the application's next title update.
fn clean_title(s: &str) -> String {
    let title = crate::emu::clean_title(s, 512);
    if is_graphics_command(&title) {
        return String::new();
    }
    title
}

/// `G`, one key letter and `=`, with no spaces anywhere: base64 payloads carry none.
fn is_graphics_command(title: &str) -> bool {
    let mut bytes = title.bytes();
    bytes.next() == Some(b'G')
        && bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        && bytes.next() == Some(b'=')
        && !title.contains(char::is_whitespace)
}

/// One row per session. A value that is not UTF-8 never fails the batch: a session name
/// that is not UTF-8 is not one of ours, a path that is not UTF-8 stays unknown rather
/// than becoming a different path, and a command only needs to read as a shell or not.
fn parse_host_metadata_rows(mut output: &[u8]) -> Option<HashMap<String, HostMetadata>> {
    let mut rows = HashMap::new();
    while !output.is_empty() {
        let (name, rest) = parse_length_framed_field(output)?;
        let (path, rest) = parse_length_framed_field(rest)?;
        let (command, rest) = parse_length_framed_field(rest)?;
        if rest.is_empty() {
            output = rest;
        } else {
            output = rest.strip_prefix(b"\n")?;
        }
        let Ok(name) = std::str::from_utf8(name) else {
            continue;
        };
        if name.is_empty() {
            return None;
        }
        let path = std::str::from_utf8(path)
            .ok()
            .filter(|path| !path.is_empty());
        let command = (!command.is_empty()).then(|| String::from_utf8_lossy(command));
        if path.is_some() || command.is_some() {
            rows.insert(
                name.to_owned(),
                HostMetadata {
                    path: path.map(str::to_owned),
                    command: command.map(Cow::into_owned),
                },
            );
        }
    }
    Some(rows)
}

/// tmux's `n:` format modifier reports a field's byte length. Framing values by that length
/// keeps tabs, newlines and colons inside either value from changing where the next field starts.
fn parse_length_framed_field(input: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = input.iter().position(|&byte| byte == b':')?;
    let length = std::str::from_utf8(input.get(..colon)?)
        .ok()?
        .parse::<usize>()
        .ok()?;
    let value_start = colon + 1;
    let value_end = value_start.checked_add(length)?;
    let value = input.get(value_start..value_end)?;
    let rest = input.get(value_end..)?;
    Some((value, rest))
}

#[cfg(test)]
mod tests;
