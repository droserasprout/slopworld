//! Bounded ripgrep execution, record decoding, and UTF-8 previews.
//! Each run is limited in time, threads and concurrency; a dropped request kills its run.
use anyhow::{Context, bail};
use base64::Engine;
use serde::Deserialize;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt};
use tokio::sync::Semaphore;

#[derive(Debug, Default)]
pub(crate) struct SearchOptions {
    pub(crate) q: String,
    pub(crate) include: String,
    pub(crate) exclude: String,
    pub(crate) regex: bool,
    pub(crate) case: bool,
    pub(crate) word: bool,
    pub(crate) hidden: bool,
    pub(crate) gitignore: bool,
    pub(crate) limit: Option<usize>,
}
#[derive(Debug)]
pub(crate) struct SearchMatch {
    pub(crate) path: String,
    pub(crate) line: u64,
    pub(crate) column: u64,
    pub(crate) text: String,
}
#[derive(Debug)]
pub(crate) struct SearchResult {
    pub(crate) matches: Vec<SearchMatch>,
    pub(crate) truncated: bool,
}
#[derive(Debug)]
pub(crate) struct MissingOutput;
impl std::fmt::Display for MissingOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The daemon could not read ripgrep output.")
    }
}
impl std::error::Error for MissingOutput {}

/// Default and maximum matching lines returned per checkout.
pub(crate) const SEARCH_LIMIT: usize = 1_000;
/// Bound memory used for one ripgrep JSON event, including escaped match text.
pub(crate) const SEARCH_RECORD_LIMIT: usize = 64 * 1024;
// `rg --max-columns` limits text output, but JSON matches contain complete lines.
// Generated or minified files can produce sidebar rows with tens of thousands of characters.
// Limit preview length. Center the preview near the first match when space permits.
pub(crate) const SEARCH_TEXT_LIMIT: usize = 1_000;
/// Shown in place of a matching line whose record exceeds [`SEARCH_RECORD_LIMIT`]. The row
/// still names the file and line so it can be opened; the search goes on past it.
pub(crate) const LONG_LINE_TEXT: &str = "(line too long to preview)";
/// How long one checkout's scan may run. A scan cut short returns what it found so far,
/// marked truncated, as one that reached the match limit does.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Clients search every selected checkout at once; the rest wait for a turn. With
/// `--threads=2` each, searches use at most eight cores.
static SEARCHES: Semaphore = Semaphore::const_new(4);

pub(crate) fn search_preview(text: &str, column: usize) -> String {
    let text = text.trim_end_matches(['\r', '\n']);
    if text.len() <= SEARCH_TEXT_LIMIT {
        return text.to_string();
    }

    // `column` is a byte offset from ripgrep. Do not slice through a UTF-8 codepoint even when
    // a match began at a non-ASCII character.
    let boundary = |at: usize| {
        let mut at = at.min(text.len());
        while at > 0 && !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let match_at = boundary(column.saturating_sub(1));
    let begin = boundary(match_at.saturating_sub(SEARCH_TEXT_LIMIT / 2));
    let end = boundary((begin + SEARCH_TEXT_LIMIT).min(text.len()));
    let mut out = String::with_capacity(end - begin + 6);
    if begin > 0 {
        out.push('…');
    }
    if let Some(preview) = text.get(begin..end) {
        out.push_str(preview);
    }
    if end < text.len() {
        out.push('…');
    }
    out
}

pub(crate) fn build_rg_command(
    path: &std::path::Path,
    q: &SearchOptions,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("rg");
    cmd.current_dir(path)
        // UI request fields own search policy, independently of the daemon's environment.
        .arg("--no-config")
        .arg("--json")
        .arg("--line-number")
        .arg("--color=never")
        .arg("--max-columns=1000")
        .arg("--max-columns-preview")
        .arg("--threads=2")
        .arg("--no-messages");
    if !q.regex {
        cmd.arg("--fixed-strings");
    }
    if q.case {
        cmd.arg("--case-sensitive");
    } else {
        cmd.arg("--ignore-case");
    }
    if q.word {
        cmd.arg("--word-regexp");
    }
    if !q.gitignore {
        cmd.arg("--no-ignore");
    }
    if q.hidden {
        cmd.arg("--hidden");
    }
    // Only negative globs belong here: positive globs override ignore and hidden
    // policies. Inclusion is applied to returned paths before the result limit.
    add_exclusion(&mut cmd, &q.exclude);
    // Unanchored, so it matches Git metadata at any depth, as file finding does: a nested
    // repository's `.git` folder, or the `.git` file of a submodule or linked worktree.
    cmd.arg("--glob=!.git")
        .arg("--")
        .arg(&q.q)
        .arg(".")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    cmd
}

fn add_exclusion(cmd: &mut tokio::process::Command, pattern: &str) {
    let pattern = pattern.trim_end_matches('/');
    if pattern.is_empty() {
        return;
    }
    cmd.arg("--glob").arg(format!("!{pattern}"));
    if !pattern.contains(['*', '?', '[', '{', '\\']) {
        let anywhere = if pattern.contains('/') { "" } else { "**/" };
        cmd.arg("--glob").arg(format!("!{anywhere}{pattern}/**"));
    }
}

fn include_filter(pattern: &str) -> Result<Option<globset::GlobSet>, globset::Error> {
    let pattern = pattern.trim().trim_end_matches('/');
    if pattern.is_empty() {
        return Ok(None);
    }
    let anywhere = if pattern.contains('/') { "" } else { "**/" };
    let mut patterns = vec![format!("{anywhere}{}", pattern.trim_start_matches('/'))];
    if !pattern.contains(['*', '?', '[', '{', '\\']) {
        patterns.push(format!("{anywhere}{}/**", pattern.trim_start_matches('/')));
    }
    let mut builder = globset::GlobSetBuilder::new();
    for pattern in patterns {
        builder.add(
            globset::GlobBuilder::new(&pattern)
                .literal_separator(true)
                .build()?,
        );
    }
    builder.build().map(Some)
}

enum SearchRecord {
    Line(Vec<u8>),
    /// The whole chunks read before one would pass the limit, often none;
    /// the rest of the record is still unread.
    TooLarge(Vec<u8>),
}

/// Read one newline-delimited record without retaining more than `limit` bytes.
/// The rest of an oversized record is left unread for the caller to drain.
async fn read_search_record<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<Option<SearchRecord>> {
    let mut record = Vec::with_capacity(limit.min(4096));
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(if record.is_empty() {
                None
            } else {
                Some(SearchRecord::Line(record))
            });
        }

        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(available.len(), |index| index + 1);
        if record.len().saturating_add(count) > limit {
            return Ok(Some(SearchRecord::TooLarge(record)));
        }
        let Some(chunk) = available.get(..count) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "ripgrep output length exceeded the available bytes",
            ));
        };
        record.extend_from_slice(chunk);
        reader.consume(count);
        if newline.is_some() {
            return Ok(Some(SearchRecord::Line(record)));
        }
    }
}

async fn stop_search_child(child: &mut tokio::process::Child) {
    drop(child.kill().await);
    drop(child.wait().await);
}

/// Drain the rest of an oversized record without allocating its matching line,
/// passing each chunk to `scan`.
async fn discard_search_record<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    scan: &mut LineNumberScan,
) -> std::io::Result<()> {
    loop {
        let available = reader.fill_buf().await?;
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.map_or(available.len(), |index| index + 1);
        if let Some(chunk) = available.get(..count) {
            scan.feed(chunk);
        }
        reader.consume(count);
        if count == 0 || newline.is_some() {
            return Ok(());
        }
    }
}

/// Find a match record's `line_number` while it streams past in chunks.
/// Inside a JSON string every quote is escaped, so the first unescaped
/// `"line_number":` is the field itself, not text from the line or path.
#[derive(Default)]
struct LineNumberScan {
    carry: Vec<u8>,
    found: Option<u64>,
}

impl LineNumberScan {
    const KEY: &'static [u8] = b"\"line_number\":";

    fn feed(&mut self, chunk: &[u8]) {
        if self.found.is_some() {
            return;
        }
        let mut window = std::mem::take(&mut self.carry);
        window.extend_from_slice(chunk);
        let Some(at) = window
            .windows(Self::KEY.len())
            .position(|candidate| candidate == Self::KEY)
        else {
            // Keep a partial key that may continue in the next chunk.
            let keep = window.len().saturating_sub(Self::KEY.len() - 1);
            self.carry = window.split_off(keep);
            return;
        };
        let digits = window.get(at + Self::KEY.len()..).unwrap_or_default();
        let length = digits.iter().take_while(|b| b.is_ascii_digit()).count();
        if length == digits.len() {
            // The number may continue in the next chunk.
            self.carry = window.split_off(at);
        } else {
            self.found = digits
                .get(..length)
                .and_then(|digits| std::str::from_utf8(digits).ok())
                .and_then(|digits| digits.parse().ok());
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RgText {
    Text(String),
    Bytes(String),
}

impl RgText {
    fn decode(self) -> anyhow::Result<Vec<u8>> {
        match self {
            Self::Text(text) => Ok(text.into_bytes()),
            Self::Bytes(bytes) => Ok(base64::engine::general_purpose::STANDARD.decode(bytes)?),
        }
    }

    fn path(self) -> anyhow::Result<String> {
        let path = String::from_utf8(self.decode()?).context(
            "Search encountered a filename that is not valid UTF-8. Rename it using a terminal.",
        )?;
        Ok(path.strip_prefix("./").unwrap_or(&path).to_owned())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RgEvent {
    Begin {
        data: RgBegin,
    },
    Match {
        data: RgMatch,
    },
    /// Closes every scan that ran to its end.
    Summary {},
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct RgBegin {
    path: RgText,
}

#[derive(Deserialize)]
struct RgMatch {
    path: RgText,
    lines: RgText,
    line_number: u64,
    submatches: Vec<RgSubmatch>,
}

#[derive(Deserialize)]
struct RgSubmatch {
    start: usize,
}

impl RgMatch {
    fn into_match(self) -> anyhow::Result<SearchMatch> {
        let path = self.path.path()?;
        let bytes = self.lines.decode()?;
        let start = self
            .submatches
            .first()
            .ok_or_else(|| anyhow::anyhow!("Ripgrep returned a match without a location."))?
            .start;
        let prefix = bytes
            .get(..start)
            .context("Ripgrep returned an invalid match location.")?;
        let text = String::from_utf8_lossy(&bytes);
        // Replacement characters change byte lengths. Center the preview using the
        // display offset, but keep the original source byte column on the wire.
        let display_start = String::from_utf8_lossy(prefix).len();
        Ok(SearchMatch {
            path,
            line: self.line_number,
            column: start.saturating_add(1) as u64,
            text: search_preview(&text, display_start.saturating_add(1)),
        })
    }
}

#[derive(Debug)]
enum Decoded {
    Match(SearchMatch),
    Summary,
    Other,
}

/// The file whose records ripgrep is currently emitting, from its `begin` record.
struct CurrentFile {
    path: String,
    included: bool,
}

/// Decode events strictly: malformed matches must not become empty actionable paths.
fn decode_event(
    record: &[u8],
    include: Option<&globset::GlobSet>,
    file: &mut CurrentFile,
) -> anyhow::Result<Decoded> {
    Ok(match serde_json::from_slice::<RgEvent>(record)? {
        RgEvent::Begin { data } => {
            let path = data.path.path()?;
            file.included = include.is_none_or(|filter| filter.is_match(&path));
            file.path = path;
            Decoded::Other
        }
        RgEvent::Match { data } if file.included => Decoded::Match(data.into_match()?),
        RgEvent::Summary {} => Decoded::Summary,
        _ => Decoded::Other,
    })
}

/// Search one project without sending patterns or paths through a shell.
/// `rg --json` distinguishes filenames from matching text.
/// Bound each record while reading and stop at the UI or record limit.
/// This bounds the memory needed for repository search results.
pub(crate) async fn search(
    dir: &std::path::Path,
    q: &SearchOptions,
) -> anyhow::Result<SearchResult> {
    if q.q.is_empty() {
        bail!("A search query is required.");
    }
    let limit = q.limit.unwrap_or(SEARCH_LIMIT).clamp(1, SEARCH_LIMIT);
    let include = include_filter(&q.include)?;

    // The time limit starts once the scan does, not while it waits for a turn.
    let _permit = SEARCHES.acquire().await?;
    let mut child = build_rg_command(dir, q)
        .spawn()
        .map_err(|error| anyhow::anyhow!("The daemon could not start ripgrep: {error}"))?;
    collect_search_output(&mut child, include.as_ref(), limit, SEARCH_TIMEOUT).await
}

/// Every early scan exit, the time limit included, stops and reaps the child before
/// returning. Only a fully drained stdout may wait for normal completion; cancellation
/// uses kill_on_drop.
async fn collect_search_output(
    child: &mut tokio::process::Child,
    include: Option<&globset::GlobSet>,
    limit: usize,
    timeout: Duration,
) -> anyhow::Result<SearchResult> {
    use tokio::io::BufReader;

    let mut complete = false;
    // Outside the reading future, so a scan stopped by the time limit keeps its matches.
    let mut matches = Vec::new();
    let reading = async {
        let stdout = child.stdout.take().ok_or(MissingOutput)?;
        let mut reader = BufReader::new(stdout);
        let mut truncated = false;
        let mut file = CurrentFile {
            path: String::new(),
            included: true,
        };

        while let Some(record) = read_search_record(&mut reader, SEARCH_RECORD_LIMIT).await? {
            let decoded = match record {
                SearchRecord::Line(record) => decode_event(&record, include, &mut file)?,
                // A minified bundle or lockfile line: skip its text, keep searching, and
                // list the line without a preview if its file is selected.
                SearchRecord::TooLarge(prefix) => {
                    let mut scan = LineNumberScan::default();
                    scan.feed(&prefix);
                    discard_search_record(&mut reader, &mut scan).await?;
                    // Only match records carry a line number (no context lines are
                    // requested), whatever order their fields arrive in.
                    let Some(line) = scan.found.filter(|_| file.included) else {
                        continue;
                    };
                    Decoded::Match(SearchMatch {
                        path: file.path.clone(),
                        line,
                        column: 1,
                        text: LONG_LINE_TEXT.to_owned(),
                    })
                }
            };
            let matched = match decoded {
                Decoded::Match(matched) => matched,
                Decoded::Summary => {
                    complete = true;
                    continue;
                }
                Decoded::Other => continue,
            };
            // One extra matching row proves truncation; exactly limit rows may be complete.
            if matches.len() >= limit {
                truncated = true;
                break;
            }
            matches.push(matched);
        }
        anyhow::Ok(truncated)
    };
    // Running out of time cuts the scan short like the match limit does.
    let read = tokio::time::timeout(timeout, reading)
        .await
        .unwrap_or(Ok(true));

    let truncated = match read {
        Ok(false) => {
            let status = child.wait().await?;
            // 1 means no matches. 2 also covers a complete scan past an unreadable folder or
            // file; one that could not start, as for an invalid pattern, prints no summary.
            if !(matches!(status.code(), Some(0 | 1)) || status.code() == Some(2) && complete) {
                bail!("Ripgrep exited with status {status}.");
            }
            false
        }
        Ok(true) => {
            stop_search_child(child).await;
            true
        }
        Err(error) => {
            stop_search_child(child).await;
            return Err(error);
        }
    };
    Ok(SearchResult { matches, truncated })
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
