//! Shared Anthropic cache identity, bounded locking, and request deduplication.
//! providers owns credentials and HTTP; polling owns per-daemon retry schedules.

use super::providers::{self, AnthropicCreds, PollErr, RATE_LIMIT_FLOOR_SECS, anthropic_usage_url};
use crate::clock::unix_ms;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const USAGE_CACHE_TTL: Duration = Duration::from_secs(300);
const USAGE_CACHE_VERSION: u32 = 2;
const CACHE_LOCK_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Deserialize, Serialize)]
struct AnthropicUsageCache {
    version: u32,
    /// Lowercase SHA-256 hex of the access token the body and backoff were read with.
    token_sha256: String,
    fetched_ms: u64,
    body: Value,
    /// Set only after a 429, so another daemon can observe the same upstream backoff.
    #[serde(default)]
    retry_until_ms: Option<u64>,
}

/// One account's cache entry: its files and the token identity its contents must match.
struct CacheSlot {
    cache: PathBuf,
    lock: PathBuf,
    identity: String,
}

/// Cache and lock files live under XDG's cache root, one pair per credentials path and
/// endpoint, so a token refresh rewrites the same pair instead of leaving a new one behind.
fn anthropic_cache_slot(creds: &AnthropicCreds) -> CacheSlot {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in creds
        .path
        .to_string_lossy()
        .bytes()
        .chain([0u8])
        .chain(anthropic_usage_url().bytes())
    {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    let base = crate::paths::cache_root().join(format!(".anthropic-usage-{hash:016x}"));

    // The file stores the access token's SHA-256, never the token. An entry written under
    // another token is a miss for body and backoff alike: an account switch at the same path
    // cannot reuse data, and a rotation conservatively refetches once.
    let identity = <sha2::Sha256 as sha2::Digest>::digest(creds.token.as_bytes());
    CacheSlot {
        cache: base.with_extension("json"),
        lock: base.with_extension("lock"),
        identity: identity.iter().map(|byte| format!("{byte:02x}")).collect(),
    }
}

impl AnthropicUsageCache {
    /// Validate the format and token before either successful data or shared retry state is used.
    fn read(path: &Path, identity: &str) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let cache = serde_json::from_str::<Self>(&text).ok()?;
        (cache.version == USAGE_CACHE_VERSION && cache.token_sha256 == identity).then_some(cache)
    }

    /// The cached body with its original fetch time, so readers do not age it from now.
    fn fresh_body(self) -> Option<(Value, u64)> {
        if self.body.is_null() {
            return None;
        }
        let age = unix_ms().checked_sub(self.fetched_ms)?;
        (age < crate::clock::duration_ms(USAGE_CACHE_TTL)).then_some((self.body, self.fetched_ms))
    }

    fn retry_delay(&self) -> Option<u64> {
        let remaining_ms = self.retry_until_ms?.checked_sub(unix_ms())?;
        (remaining_ms > 0).then(|| remaining_ms.saturating_add(999) / 1000)
    }
}

#[cfg(test)]
fn fresh_anthropic_cache(slot: &CacheSlot) -> Option<Value> {
    Some(
        AnthropicUsageCache::read(&slot.cache, &slot.identity)?
            .fresh_body()?
            .0,
    )
}

#[cfg(test)]
fn cached_anthropic_retry(slot: &CacheSlot) -> Option<u64> {
    AnthropicUsageCache::read(&slot.cache, &slot.identity)?.retry_delay()
}

/// Bound contention so another daemon cannot stall all provider polling. The caller
/// skips the request on timeout; other filesystem failures allow an uncached request.
fn lock_anthropic_cache(path: &Path) -> std::io::Result<nix::fcntl::Flock<File>> {
    lock_with_timeout(path, CACHE_LOCK_TIMEOUT)
}

fn lock_with_timeout(path: &Path, timeout: Duration) -> std::io::Result<nix::fcntl::Flock<File>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    let deadline = Instant::now() + timeout;
    loop {
        match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
            Ok(lock) => return Ok(lock),
            Err((returned, error)) => {
                file = returned;
                if error != nix::errno::Errno::EWOULDBLOCK {
                    return Err(std::io::Error::from_raw_os_error(error as i32));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Anthropic usage cache is busy",
                    ));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
        }
    }
}

fn save_anthropic_cache(slot: &CacheSlot, body: &Value, retry_until_ms: Option<u64>) {
    let path = &slot.cache;
    let Some(parent) = path.parent() else { return };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }

    let tmp = path.with_extension("json.tmp");
    let cache = AnthropicUsageCache {
        version: USAGE_CACHE_VERSION,
        token_sha256: slot.identity.clone(),
        fetched_ms: unix_ms(),
        body: body.clone(),
        retry_until_ms,
    };
    let Ok(text) = serde_json::to_string(&cache) else {
        return;
    };
    if std::fs::write(&tmp, text).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        drop(std::fs::set_permissions(
            &tmp,
            std::fs::Permissions::from_mode(0o600),
        ));
    }
    drop(std::fs::rename(tmp, path));
}

fn save_anthropic_rate_limit(slot: &CacheSlot, delay: u64) {
    let delay = delay.max(RATE_LIMIT_FLOOR_SECS);
    save_anthropic_cache(
        slot,
        &Value::Null,
        Some(unix_ms().saturating_add(delay.saturating_mul(1_000))),
    );
}

/// Check both cache answers together, before and after acquiring the request guard.
fn cached_response(slot: &CacheSlot) -> Option<Result<(Value, u64), PollErr>> {
    let cache = AnthropicUsageCache::read(&slot.cache, &slot.identity)?;
    if let Some(delay) = cache.retry_delay() {
        return Some(Err(PollErr {
            msg: "Anthropic usage polling is in shared rate-limit backoff".into(),
            retry_after: Some(delay),
        }));
    }
    cache.fresh_body().map(Ok)
}

pub(super) fn fetch(creds: &AnthropicCreds) -> Result<(Value, u64), PollErr> {
    let slot = anthropic_cache_slot(creds);
    if let Some(answer) = cached_response(&slot) {
        return answer;
    }
    let lock = match lock_anthropic_cache(&slot.lock) {
        Ok(lock) => Some(lock),
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            // A held lock means another request may still be active. Do not duplicate it.
            return cached_response(&slot).unwrap_or_else(|| Err(PollErr::new(error)));
        }
        Err(_) => None,
    };
    if lock.is_some() {
        // Another daemon may have published while this one waited. Keep the guard
        // alive through the request and cache save, including the rate-limit path.
        if let Some(answer) = cached_response(&slot) {
            return answer;
        }
    }
    let fetched_ms = unix_ms();
    let body = match providers::fetch_anthropic_usage(creds) {
        Ok(body) => body,
        Err(error) => {
            if let Some(delay) = error.retry_after
                && lock.is_some()
            {
                save_anthropic_rate_limit(&slot, delay);
            }
            return Err(error);
        }
    };
    if lock.is_some() {
        save_anthropic_cache(&slot, &body, None);
    }
    Ok((body, fetched_ms))
}

#[cfg(test)]
#[path = "anthropic_cache_tests.rs"]
mod tests;
