//! Fuzzy file-name lookup in one checkout: a bounded ripgrep listing, kept for a few
//! seconds and shared between requests, then ranking.
//! `search` owns matching inside files; `browse` owns single directories.

use crate::process::{BoundedOutput, CaptureLimits, TimedOut, run_bounded};
use anyhow::{Context, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::{OnceCell, Semaphore};

/// Default and maximum files returned per checkout.
pub(crate) const FIND_LIMIT: usize = 100;
/// Bound the ranking work per path; real queries are a few words.
pub(crate) const QUERY_LIMIT: usize = 256;
/// Bytes of file paths read per checkout, about 200,000 files.
const LISTING_LIMIT: usize = 16 * 1024 * 1024;
const TIMEOUT: Duration = crate::clock::budget(Duration::from_secs(5));
/// Clients ask about every shown checkout at once, again after each pause in typing.
static LISTINGS: Semaphore = Semaphore::const_new(4);
/// How long a finished listing answers later pauses in the same typing. Short, because a
/// file created meanwhile stays unlisted until then.
const LISTING_TTL: Duration = crate::clock::budget(Duration::from_secs(5));

/// One checkout's listing with or without hidden files.
type ListingKey = (PathBuf, bool);
type ListingCell = Arc<OnceCell<Arc<Listing>>>;
/// A listing being read or recently read, per checkout and `hidden`. Concurrent requests
/// share one walk. The lock is held only to look up or remove an entry, never across I/O.
static CACHE: LazyLock<Mutex<HashMap<ListingKey, ListingCell>>> = LazyLock::new(Mutex::default);

/// NUL-terminated relative paths, possibly cut short at [`LISTING_LIMIT`].
struct Listing {
    paths: Vec<u8>,
    truncated: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FoundFile {
    pub(crate) path: String,
    /// Comparable between checkouts for the same query; higher is better.
    pub(crate) score: i32,
}

#[derive(Debug)]
pub(crate) struct FoundFiles {
    pub(crate) files: Vec<FoundFile>,
    pub(crate) truncated: bool,
}

/// Dropping the future kills a listing no other request waits for, so an abandoned request
/// costs nothing more.
pub(crate) async fn find(
    dir: &Path,
    query: &str,
    hidden: bool,
    limit: Option<usize>,
) -> anyhow::Result<FoundFiles> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        bail!("A file name is required.");
    }
    if query.len() > QUERY_LIMIT {
        bail!("The file name is too long.");
    }
    let limit = limit.unwrap_or(FIND_LIMIT).clamp(1, FIND_LIMIT);

    let listing = cached_listing(dir, hidden, LISTING_TTL).await?;
    let truncated = listing.truncated;
    // A large checkout takes milliseconds to rank, too long for an async thread.
    let mut found = tokio::task::spawn_blocking(move || rank(&listing.paths, &terms, limit))
        .await
        .context("ranking file names")?;
    found.truncated |= truncated;
    Ok(found)
}

/// The listing for `(dir, hidden)`: a fresh one from the cache, the one another request is
/// reading, or a new walk kept for `ttl`. If the request that walks is dropped, a waiting one
/// walks instead; if every request is dropped mid-walk, the empty cell stays until the next
/// request for that key walks into it.
async fn cached_listing(dir: &Path, hidden: bool, ttl: Duration) -> anyhow::Result<Arc<Listing>> {
    let key = (dir.to_path_buf(), hidden);
    let cell = cache().entry(key.clone()).or_default().clone();
    let walked = cell
        .get_or_try_init(|| async {
            let _permit = LISTINGS.acquire().await?;
            let output = list(dir, hidden, LISTING_LIMIT).await?;
            forget_later(key.clone(), cell.clone(), ttl);
            Ok::<_, anyhow::Error>(Arc::new(Listing {
                paths: output.stdout,
                truncated: output.stdout_truncated,
            }))
        })
        .await;
    match walked {
        Ok(listing) => Ok(listing.clone()),
        Err(error) => {
            // Failures are not kept: the next request walks again. Requests already waiting on
            // this cell retry the walk one after another; a broken checkout fails fast.
            forget(&key, &cell);
            Err(error)
        }
    }
}

fn cache() -> std::sync::MutexGuard<'static, HashMap<ListingKey, ListingCell>> {
    CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Drop `cell` after `ttl`, unless a newer walk replaced it.
fn forget_later(key: ListingKey, cell: ListingCell, ttl: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(ttl).await;
        forget(&key, &cell);
    });
}

fn forget(key: &ListingKey, cell: &ListingCell) {
    let mut cache = cache();
    if cache.get(key).is_some_and(|held| Arc::ptr_eq(held, cell)) {
        cache.remove(key);
    }
}

/// The checkout's files as NUL-terminated relative paths.
async fn list(dir: &Path, hidden: bool, bytes: usize) -> anyhow::Result<BoundedOutput> {
    let mut command = tokio::process::Command::new("rg");
    command.current_dir(dir).args([
        "--no-config",
        "--files",
        "--null",
        "--threads=2",
        "--no-messages",
        "--glob=!.git",
    ]);
    if hidden {
        command.arg("--hidden");
    }
    let limits = CaptureLimits {
        stdout: bytes,
        stderr: 16 * 1024,
    };
    let output = run_bounded(&mut command, TIMEOUT, limits)
        .await
        .map_err(|error| {
            if error.is::<TimedOut>() {
                anyhow::anyhow!("Listing the checkout's files took too long.")
            } else {
                anyhow::anyhow!("The daemon could not list files with ripgrep: {error}")
            }
        })?;
    // 1 means no files. 2 also covers one unreadable folder among readable ones.
    match output.status.code() {
        Some(0 | 1) => Ok(output),
        Some(2) if !output.stdout.is_empty() => Ok(output),
        _ => bail!("Ripgrep exited with status {}.", output.status),
    }
}

fn rank(listing: &[u8], terms: &[String], limit: usize) -> FoundFiles {
    // A listing cut short ends inside a path; only terminated ones are whole.
    let end = listing
        .iter()
        .rposition(|byte| *byte == 0)
        .unwrap_or_default();
    let mut files: Vec<(i32, &str)> = listing
        .get(..end)
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter_map(|path| std::str::from_utf8(path).ok())
        .filter(|path| !path.is_empty())
        .filter_map(|path| Some((score(path, terms)?, path)))
        .collect();
    files.sort_unstable_by(|(a, left), (b, right)| {
        b.cmp(a)
            .then(left.len().cmp(&right.len()))
            .then(left.cmp(right))
    });
    let truncated = files.len() > limit;
    files.truncate(limit);
    FoundFiles {
        files: files
            .into_iter()
            .map(|(score, path)| FoundFile {
                path: path.to_owned(),
                score,
            })
            .collect(),
        truncated,
    }
}

/// `None` unless every term matches. The client filters held results by the same rule:
/// each term is a case-insensitive subsequence of the path, in any order of terms.
fn score(path: &str, terms: &[String]) -> Option<i32> {
    let lower = path.to_lowercase();
    // Lowercasing may move offsets outside ASCII; such a path just loses its camel humps.
    let cased = if path.is_ascii() { path } else { &lower };
    terms
        .iter()
        .map(|term| term_score(cased, &lower, term))
        .sum()
}

/// Tiers: the file name whole, its start, a word in it, any part, its initials; then the
/// folders; then scattered letters, the closer together the better.
fn term_score(cased: &str, lower: &str, term: &str) -> Option<i32> {
    let name_at = lower.rfind('/').map_or(0, |slash| slash + 1);
    let name = lower.get(name_at..).unwrap_or_default();
    let cased_name = cased.get(name_at..).unwrap_or_default();

    if name == term {
        return Some(1000);
    }
    if name.split('.').next() == Some(term) {
        return Some(950);
    }
    if name.starts_with(term) {
        return Some(800);
    }
    if let Some(at_word) = contains(cased_name, name, term) {
        return Some(if at_word { 700 } else { 600 });
    }
    if term.len() > 1 && initials(cased_name).starts_with(term) {
        return Some(550);
    }
    if let Some(at_word) = contains(cased, lower, term) {
        return Some(if at_word { 450 } else { 400 });
    }
    if let Some(gaps) = scattered(name, term) {
        return Some(300_i32.saturating_sub(gaps).max(150));
    }
    let gaps = scattered(lower, term)?;
    Some(100_i32.saturating_sub(gaps).max(1))
}

/// Whether some occurrence starts a word; `None` without any.
fn contains(cased: &str, lower: &str, term: &str) -> Option<bool> {
    let mut found = None;
    for (at, _) in lower.match_indices(term) {
        if starts_word(cased.as_bytes(), at) {
            return Some(true);
        }
        found = Some(false);
    }
    found
}

fn starts_word(text: &[u8], at: usize) -> bool {
    let Some(previous) = at.checked_sub(1).and_then(|before| text.get(before)) else {
        return true;
    };
    let hump = previous.is_ascii_lowercase() && text.get(at).is_some_and(u8::is_ascii_uppercase);
    hump || (previous.is_ascii() && !previous.is_ascii_alphanumeric())
}

/// "CommandPalette.tsx" gives "cpt".
fn initials(name: &str) -> String {
    name.char_indices()
        .filter(|(at, ch)| ch.is_alphanumeric() && starts_word(name.as_bytes(), *at))
        .flat_map(|(_, ch)| ch.to_lowercase())
        .collect()
}

/// Characters between the first and last letter that are not part of the term.
fn scattered(text: &str, term: &str) -> Option<i32> {
    let mut wanted = term.chars().rev().peekable();
    let mut gaps = 0_i32;
    let mut started = false;
    // From the end, where the more telling part of a path is.
    for ch in text.chars().rev() {
        let Some(next) = wanted.peek() else { break };
        if ch == *next {
            wanted.next();
            started = true;
        } else if started {
            gaps = gaps.saturating_add(1);
        }
    }
    wanted.peek().is_none().then_some(gaps)
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
