//! Commands that a Codex turn left running, read from the process list. Codex names them in
//! no hook, unlike Claude, so `task`'s Stop hook sends them along.
//!
//! A command is a direct child of the `codex` process. So are its MCP servers, its helpers
//! and its other hooks, and a hook looks the same in session and terminal. Only commands
//! have [`MARKER`] in their environment (Codex 0.180).

use std::fs;
use std::path::Path;

const MARKER: &str = "CODEX_TOOL_CALL_ID";
/// How far above the hook `codex` may be: a shell or a wrapper can stand in between.
const MAX_DEPTH: usize = 8;
/// Longest command text sent, in characters.
const MAX_TEXT: usize = 200;

/// The commands still running under the Codex that started this hook, oldest process ID
/// first. Empty when the process list cannot be read, so that a Stop is never held for it.
pub(super) fn running() -> Vec<String> {
    let inherited = std::env::var(MARKER).ok();
    list(
        Path::new("/proc"),
        std::process::id(),
        inherited.as_deref().unwrap_or_default(),
    )
    .unwrap_or_default()
}

/// `inherited` is the hook's own marker: a Codex that another Codex's command started hands
/// that one to all its children.
fn list(proc: &Path, hook: u32, inherited: &str) -> Option<Vec<String>> {
    let codex = codex_above(proc, hook)?;
    let mut children: Vec<u32> = fs::read_dir(proc)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter(|pid| stat(proc, *pid).is_some_and(|(_, parent)| parent == codex))
        .collect();
    children.sort_unstable();
    Some(
        children
            .into_iter()
            .filter_map(|pid| command(proc, pid, inherited))
            .collect(),
    )
}

fn codex_above(proc: &Path, hook: u32) -> Option<u32> {
    let mut pid = stat(proc, hook)?.1;
    for _ in 0..MAX_DEPTH {
        let (name, parent) = stat(proc, pid)?;
        if name == "codex" {
            return Some(pid);
        }
        pid = parent;
    }
    None
}

/// A process's name and parent. The name may itself hold spaces and parentheses.
fn stat(proc: &Path, pid: u32) -> Option<(String, u32)> {
    let text = fs::read(proc.join(pid.to_string()).join("stat")).ok()?;
    let text = String::from_utf8_lossy(&text);
    let (head, rest) = text.rsplit_once(") ")?;
    let (_, name) = head.split_once(" (")?;
    let parent = rest.split_whitespace().nth(1)?.parse().ok()?;
    Some((name.to_owned(), parent))
}

/// The text of a child that is a command; `None` for any other, and for one that has exited.
fn command(proc: &Path, pid: u32, inherited: &str) -> Option<String> {
    let dir = proc.join(pid.to_string());
    let environ = fs::read(dir.join("environ")).ok()?;
    let marker = environ
        .split(|byte| *byte == 0)
        .find_map(|variable| variable.strip_prefix(MARKER.as_bytes())?.strip_prefix(b"="))?;
    if marker == inherited.as_bytes() {
        return None;
    }
    let line = fs::read(dir.join("cmdline")).ok()?;
    let line = String::from_utf8_lossy(&line);
    let args: Vec<&str> = line.trim_end_matches('\0').split('\0').collect();
    // Codex runs commands through a shell; its wrapper says nothing to the agent.
    let text = match args.as_slice() {
        [_, "-c" | "-lc", script, ..] => (*script).to_owned(),
        args => args.join(" "),
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(match text.char_indices().nth(MAX_TEXT) {
        Some((cut, _)) => format!("{}…", text.split_at(cut).0),
        None => text,
    })
}

#[cfg(test)]
#[path = "codex_commands_tests.rs"]
mod tests;
