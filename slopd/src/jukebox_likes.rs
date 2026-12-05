//! The jukebox likes document (`jukebox.toml` in the data root), the file the native
//! mod's Like appended to (`JukeboxLikeWriter`, `JukeboxHistory`). Clients capture what a
//! like records; this module only appends, reads and replaces the document. Each
//! `[[like]]` table is flat; a malformed one is skipped so one bad entry cannot hide
//! the rest.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};

/// One liked track, as the mod writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Like {
    pub at: String,
    pub source: String,
    pub artist: String,
    pub title: String,
    pub original_artist: String,
    pub original_title: String,
}

#[derive(Debug)]
pub(crate) enum LikesError {
    /// The document changed since the editor read it.
    Conflict,
    Storage(anyhow::Error),
}

impl std::fmt::Display for LikesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str(
                "Liked songs changed since they were opened. Reopen the editor and try again.",
            ),
            Self::Storage(error) => write!(f, "{error:#}"),
        }
    }
}

/// Serializes appends and replacements so an edit never drops a concurrent like.
static GATE: Mutex<()> = Mutex::new(());

pub(crate) fn path() -> PathBuf {
    crate::paths::data_root().join("jukebox.toml")
}

/// The document text, empty while it does not exist.
pub(crate) fn read() -> Result<String> {
    read_in(&path())
}

fn read_in(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

pub(crate) fn append(like: &Like) -> Result<()> {
    append_in(&path(), like)
}

fn append_in(path: &Path, like: &Like) -> Result<()> {
    use std::io::Write;
    let _gate = GATE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.write_all(format(like).as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}

/// Replace the document when it still reads as `original` (the mod editor's check).
pub(crate) fn replace(text: &str, original: &str) -> Result<(), LikesError> {
    replace_in(&path(), text, original)
}

fn replace_in(path: &Path, text: &str, original: &str) -> Result<(), LikesError> {
    let _gate = GATE.lock().unwrap_or_else(|p| p.into_inner());
    if read_in(path).map_err(LikesError::Storage)? != original {
        return Err(LikesError::Conflict);
    }
    crate::paths::write_atomic(path, text, None).map_err(LikesError::Storage)
}

fn quote(value: &str) -> String {
    toml::Value::String(value.to_owned()).to_string()
}

pub(crate) fn format(like: &Like) -> String {
    format!(
        "[[like]]\nat = {}\nsource = {}\nartist = {}\ntitle = {}\noriginal_artist = {}\noriginal_title = {}\n\n",
        quote(&like.at),
        quote(&like.source),
        quote(&like.artist),
        quote(&like.title),
        quote(&like.original_artist),
        quote(&like.original_title),
    )
}

fn is_header(line: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix("[[like]]") else {
        return false;
    };
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with('#')
}

/// The likes newest first: the file appends, and history wants the last like on top.
pub(crate) fn parse(text: &str) -> Vec<Like> {
    let mut likes = Vec::new();
    let mut table: Option<Vec<&str>> = None;
    for line in text.lines() {
        if is_header(line) {
            if let Some(lines) = table.take() {
                likes.extend(parse_table(&lines));
            }
            table = Some(Vec::new());
        } else if let Some(lines) = table.as_mut() {
            lines.push(line);
        }
    }
    if let Some(lines) = table {
        likes.extend(parse_table(&lines));
    }
    likes.reverse();
    likes
}

fn parse_table(lines: &[&str]) -> Option<Like> {
    let values: toml::Table = toml::from_str(&lines.join("\n")).ok()?;
    let field = |key: &str| match values.get(key) {
        Some(toml::Value::String(value)) => value.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    };
    Some(Like {
        at: field("at"),
        source: field("source"),
        artist: field("artist"),
        title: field("title"),
        original_artist: field("original_artist"),
        original_title: field("original_title"),
    })
}

#[cfg(test)]
#[path = "jukebox_likes_tests.rs"]
mod tests;
