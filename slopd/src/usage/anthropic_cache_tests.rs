use super::super::test_http::{credentials, server, server_for};
use super::*;
use serde_json::json;

#[test]
fn anthropic_fetch_reuses_cached_success_and_shared_backoff() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let creds_path = root.join("creds");
    let body = json!({"five_hour":{"utilization":42}});
    let (url, handle) = server(200, "", &body.to_string());
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let fetch_cached = || fetch(&credentials(&creds_path));
    let first = fetch_cached().unwrap_or_else(|e| panic!("{e}"));
    handle.join().unwrap();
    assert_eq!(first.0, body);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let asked = crate::clock::unix_ms();
    let second = fetch_cached().unwrap_or_else(|e| panic!("cache miss: {e}"));
    assert_eq!(second.0, body);
    assert!(second.1 < asked);
    let cache = anthropic_cache_slot(&credentials(&creds_path)).cache;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(!cache.with_extension("json.tmp").exists());

    let (url, handle) = server(429, "Retry-After: 900\r\n", "{}");
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    assert_ne!(anthropic_cache_slot(&credentials(&creds_path)).cache, cache);
    assert_eq!(fetch_cached().err().unwrap().retry_after, Some(900));
    handle.join().unwrap();
    let error = fetch_cached().expect_err("shared backoff");
    assert!(error.msg.contains("shared rate-limit backoff"));
    assert!(matches!(error.retry_after, Some(895..=900)));
    assert!(fresh_anthropic_cache(&anthropic_cache_slot(&credentials(&creds_path))).is_none());
}

#[test]
fn anthropic_cache_rejects_stale_future_unknown_and_corrupt_entries() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let slot = CacheSlot {
        cache: root.join("cache.json"),
        lock: root.join("cache.lock"),
        identity: "aa".into(),
    };
    let path = &slot.cache;
    assert!(fresh_anthropic_cache(&slot).is_none());
    assert!(cached_anthropic_retry(&slot).is_none());
    std::fs::write(path, "bad json").unwrap();
    assert!(fresh_anthropic_cache(&slot).is_none());
    assert!(cached_anthropic_retry(&slot).is_none());
    let v = USAGE_CACHE_VERSION;
    for (version, fetched_ms, body) in [
        (v + 1, unix_ms(), json!({"test":1})),
        (v, unix_ms() + 60_000, json!({"test":1})),
        (v, unix_ms() - 600_000, json!({"test":1})),
        (v, unix_ms(), Value::Null),
    ] {
        let cache = AnthropicUsageCache {
            version,
            token_sha256: slot.identity.clone(),
            fetched_ms,
            body,
            retry_until_ms: Some(if version != USAGE_CACHE_VERSION {
                unix_ms() + 60_000
            } else {
                unix_ms() - 1000
            }),
        };
        std::fs::write(path, serde_json::to_string(&cache).unwrap()).unwrap();
        assert!(fresh_anthropic_cache(&slot).is_none());
        assert!(cached_anthropic_retry(&slot).is_none());
    }
}

#[test]
fn cache_keys_separate_accounts_and_endpoints_and_lock_failure_still_fetches() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let one = root.join("one");
    let two = root.join("two");
    let (url, handle) = server(200, "", "{\"ok\":true}");
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    assert_ne!(
        anthropic_cache_slot(&credentials(&one)).cache,
        anthropic_cache_slot(&credentials(&two)).cache
    );
    let CacheSlot { cache, lock, .. } = anthropic_cache_slot(&credentials(&one));
    std::fs::create_dir(&lock).unwrap();
    let response = fetch(&credentials(&one)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(response.0, json!({"ok":true}));
    handle.join().unwrap();
    assert!(!cache.exists());
}

#[test]
fn anthropic_cache_shares_successes_and_rate_limit_backoff() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let slot = CacheSlot {
        cache: root.join("cache.json"),
        lock: root.join("cache.lock"),
        identity: "aa".into(),
    };
    let body = serde_json::json!({"five_hour": {"utilization": 12}});

    save_anthropic_cache(&slot, &body, None);
    assert_eq!(fresh_anthropic_cache(&slot), Some(body));

    save_anthropic_rate_limit(&slot, RATE_LIMIT_FLOOR_SECS);
    assert!(fresh_anthropic_cache(&slot).is_none());
    assert!(cached_anthropic_retry(&slot).is_some_and(|seconds| seconds > 0));
}

#[test]
fn cache_lock_bootstraps_parent_and_bounds_contention() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let path = root.join("cold/cache/usage.lock");
    let held = lock_anthropic_cache(&path).unwrap();
    let contender = std::thread::spawn({
        let path = path.clone();
        move || lock_with_timeout(&path, Duration::ZERO)
    });
    assert_eq!(
        contender.join().unwrap().unwrap_err().kind(),
        std::io::ErrorKind::TimedOut
    );
    drop(held);
    lock_with_timeout(&path, Duration::ZERO).unwrap();
}

#[test]
fn contended_cache_defers_without_an_outbound_request() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    crate::test_support::set_env(
        "SLOPD_USAGE_URL",
        format!("http://{}/usage", listener.local_addr().unwrap()),
    );
    let creds = credentials(&root.join("creds"));
    let held = lock_anthropic_cache(&anthropic_cache_slot(&creds).lock).unwrap();
    let before = Instant::now();
    let error = fetch(&creds).expect_err("busy cache must defer request");
    assert!(error.msg.contains("cache is busy"));
    assert!(before.elapsed() < Duration::from_secs(20));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(held);
}

#[test]
fn changed_credentials_at_the_same_path_cannot_reuse_success_or_backoff() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    for rate_limited in [false, true] {
        let body = json!({"five_hour":{"utilization":77}});
        let (url, handle) = server(200, "", &body.to_string());
        crate::test_support::set_env("SLOPD_USAGE_URL", url);
        let old = credentials(&root.join("same-credentials-path"));
        let old_slot = anthropic_cache_slot(&old);
        if rate_limited {
            save_anthropic_rate_limit(&old_slot, 900);
        } else {
            save_anthropic_cache(&old_slot, &json!({"five_hour":{"utilization":11}}), None);
        }
        let mut changed = credentials(&old.path);
        changed.token = "different-account-access-token".into();
        let new_slot = anthropic_cache_slot(&changed);
        // A rotation reuses the account's files; the stored token digest tells them apart.
        assert_eq!(old_slot.cache, new_slot.cache);
        assert_eq!(old_slot.lock, new_slot.lock);
        assert_ne!(old_slot.identity, new_slot.identity);
        assert!(!new_slot.cache.to_string_lossy().contains(&changed.token));
        let response = fetch(&changed).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(response.0, body);
        let request = handle.join().unwrap();
        assert_eq!(
            super::super::test_http::header(&request, "authorization").as_deref(),
            Some("Bearer different-account-access-token")
        );
        let text = std::fs::read_to_string(&new_slot.cache).unwrap();
        assert!(!text.contains(&changed.token));
        assert!(text.contains(&new_slot.identity));
        // The old token's entry was replaced, not kept beside it.
        assert!(fresh_anthropic_cache(&old_slot).is_none());
        assert!(cached_anthropic_retry(&old_slot).is_none());
    }
}

#[test]
fn token_rotations_leave_one_cache_and_lock_pair_per_account() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let mut creds = credentials(&root.join("creds"));
    // One endpoint for every generation: the endpoint is part of the slot name.
    let (url, handle) = server_for(3, 200, "", "{\"ok\":true}");
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    for generation in 0..3 {
        creds.token = format!("token-generation-{generation}");
        fetch(&creds).unwrap_or_else(|error| panic!("{error}"));
    }
    assert_eq!(handle.join().unwrap().len(), 3);
    let slot = anthropic_cache_slot(&creds);
    let dir = slot.cache.parent().unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".anthropic-usage-"))
        .collect();
    names.sort();
    let expected = [&slot.cache, &slot.lock]
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned());
    assert_eq!(names, expected);
}

#[test]
fn the_cache_stores_the_sha256_identity_of_the_token() {
    // Lowercase SHA-256 hex, as `printf token | sha256sum` prints it.
    let mut creds = credentials(std::path::Path::new("/creds"));
    creds.token = "token".into();
    let slot = anthropic_cache_slot(&creds);
    assert_eq!(
        slot.identity,
        "3c469e9d6c5875d37a43f353d4f88e61fcf812c66eee3457465a40b0da4153e0"
    );
    let name = slot
        .cache
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(!name.contains(&slot.identity), "{name}");
}
