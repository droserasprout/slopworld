//! Decoding of TOML files that may hold secrets: root settings, credentials, endpoint and peer
//! descriptors, sandbox presets and jukebox stations. Errors reach the journal, API replies and
//! terminals, so they carry the position and the kind of error only.
//!
//! A `toml` error's Display quotes the offending source line, and serde data errors quote the
//! rejected value (`invalid type: string "..."`). This module renders neither: it keeps the
//! reason with every quoted segment blanked, and the line and column.

use serde::de::DeserializeOwned;
use std::fmt;

/// A parse or decode failure without source text or values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Error {
    reason: String,
    position: Option<(usize, usize)>,
}

impl Error {
    /// From the message and span of a `toml` or `toml_edit` error on `text`.
    pub(crate) fn new(message: &str, span: Option<std::ops::Range<usize>>, text: &str) -> Self {
        let reason = blank_quoted(message)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        Self {
            reason,
            position: span.map(|span| position(text, span.start)),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = if self.reason.is_empty() {
            "invalid TOML"
        } else {
            &self.reason
        };
        match self.position {
            Some((line, column)) => write!(f, "{reason} at line {line}, column {column}"),
            None => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

/// `toml::from_str` with an error that never quotes the file.
pub(crate) fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    toml::from_str(text).map_err(|error| Error::new(error.message(), error.span(), text))
}

/// One-based line and character column of a byte offset.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

/// Serde quotes values in backticks (numbers, variants, fields) or double quotes (strings,
/// with Debug escapes); the parser quotes keys and expected tokens the same way. Keep the
/// quotes, drop what they hold; an unterminated quote drops the rest of the message.
fn blank_quoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut quote = None;
    let mut escaped = false;
    for ch in message.chars() {
        match quote {
            None => {
                out.push(ch);
                if ch == '"' || ch == '`' {
                    out.push('…');
                    quote = Some(ch);
                }
            }
            Some(_) if escaped => escaped = false,
            Some('"') if ch == '\\' => escaped = true,
            Some(close) if ch == close => {
                out.push(close);
                quote = None;
            }
            Some(_) => {}
        }
    }
    out
}

#[cfg(test)]
#[path = "secret_toml_tests.rs"]
mod tests;
