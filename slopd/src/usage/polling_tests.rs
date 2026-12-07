use super::*;
use crate::usage::{CLAUDE_SESSION, CLAUDE_WEEK, OPENAI_SESSION, Unit, Window, parse};

#[test]
fn optional_rows_are_discovered_before_polling_filters_and_survive_disabling() {
    let mut config = crate::config::Daemon::default();
    config.usage_items.insert(
        CLAUDE_SESSION.into(),
        crate::config::UsageItem {
            poll: true,
            interval_secs: None,
        },
    );
    let response = || {
        parse(
            &serde_json::json!({
                "five_hour": {"utilization": 10},
                "seven_day_opus": {"utilization": 20}
            }),
            "max".into(),
        )
    };
    let now = Instant::now();
    let mut poller = Poller::new("Anthropic", now);
    poller.snap = filter_snapshot(&mut poller, response(), &config, "anthropic", now);
    let published = merge([("anthropic", &poller.snap)], &config);
    assert!(
        published
            .catalog
            .iter()
            .any(|entry| entry.key == "claude_week_opus" && !entry.default_poll)
    );
    assert!(
        !published
            .windows
            .iter()
            .any(|window| window.key == "claude_week_opus")
    );
    assert!(
        !published
            .rows
            .iter()
            .any(|row| row.key == "claude_week_opus" && row.poll)
    );

    config.usage_items.insert(
        "claude_week_opus".into(),
        crate::config::UsageItem {
            poll: true,
            interval_secs: None,
        },
    );
    poller.snap = filter_snapshot(&mut poller, response(), &config, "anthropic", now);
    assert!(
        merge([("anthropic", &poller.snap)], &config)
            .rows
            .iter()
            .any(|row| row.key == "claude_week_opus" && row.poll && row.window.is_some())
    );

    poller.snap.credentials_missing = true;
    let missing = merge([("anthropic", &poller.snap)], &config);
    assert!(
        missing
            .rows
            .iter()
            .all(|row| row.provider != "anthropic" && !row.poll)
    );
    assert!(
        missing
            .catalog
            .iter()
            .any(|entry| entry.key == "claude_week_opus")
    );

    config.usage_items.clear();
    assert_eq!(poller.prepare(&config, "anthropic", now), None);
    let disabled = merge([("anthropic", &poller.snap)], &config);
    assert!(disabled.rows.iter().all(|row| !row.poll));
    assert!(
        disabled
            .catalog
            .iter()
            .any(|entry| entry.key == "claude_week_opus")
    );
    assert!(!poller.clear(now));
}

#[tokio::test]
async fn failed_poll_joins_keep_previous_usage_and_aggregate_as_stale() {
    let previous = Snapshot {
        ok: true,
        fetched_ms: 42,
        windows: vec![Window {
            key: CLAUDE_SESSION.into(),
            label: "session".into(),
            pct: 37.0,
            unit: Unit::Pct,
            amount: None,
            limit: None,
            resets_in: None,
            period_secs: None,
        }],
        ..Default::default()
    };

    let panicked = tokio::spawn(async { panic!("provider worker panic") });
    let canceled = tokio::spawn(async { std::future::pending::<(Snapshot, Option<u64>)>().await });
    canceled.abort();

    let panic_snapshot = settle_join(&previous, panicked.await);
    let cancel_snapshot = settle_join(&previous, canceled.await);
    assert!(!panic_snapshot.0.ok);
    assert!(!cancel_snapshot.0.ok);
    assert_eq!(panic_snapshot.0.windows, previous.windows);
    assert_eq!(cancel_snapshot.0.windows, previous.windows);
    assert!(
        panic_snapshot
            .0
            .error
            .as_deref()
            .is_some_and(|error| error.contains("usage poll task failed"))
    );

    let merged = merge(
        [
            ("anthropic", &panic_snapshot.0),
            ("openai", &cancel_snapshot.0),
        ],
        &crate::config::Daemon::default(),
    );
    assert!(!merged.ok);
    assert_eq!(merged.windows.len(), 2);
    assert_eq!(merged.failed_sources, ["anthropic", "openai"]);
    assert!(merged.error.is_some());
}

#[test]
fn parser_failure_keeps_the_last_good_numbers() {
    let good = parse(
        &serde_json::from_str(r#"{"five_hour":{"utilization":50}}"#).unwrap(),
        "max".into(),
    );
    let parsed = parse(&serde_json::json!({"changed": true}), "pro".into());
    let kept = preserve_parse_failure(&good, parsed);

    assert!(!kept.ok);
    assert_eq!(kept.windows, good.windows);
    assert_eq!(kept.plan, "max");
    assert!(
        kept.error
            .as_deref()
            .is_some_and(|error| error.contains("shape slopd does not know"))
    );
}
#[tokio::test]
async fn polling_laps_preserve_failure_deadlines_and_publish_placeholder_toggles() {
    let mut config = crate::config::Config::default();
    config.daemon.usage_items.insert(
        OPENAI_SESSION.into(),
        crate::config::UsageItem {
            poll: false,
            interval_secs: None,
        },
    );
    for key in [CLAUDE_SESSION, CLAUDE_WEEK] {
        config.daemon.usage_items.insert(
            key.into(),
            crate::config::UsageItem {
                poll: true,
                interval_secs: Some(600),
            },
        );
    }
    // Keep the normal cadence above the Anthropic floor.
    config.daemon.usage_poll_secs = 600;
    // No profile is logged in here; pin a login file so Anthropic has an account.
    config.daemon.claude_credentials = "/nonexistent/claude.json".into();
    let mut pollers = UsagePollers::new();
    pollers.reconcile(&config.daemon, Instant::now());
    pollers.providers[0].poller.interval = Some(600);
    pollers.providers[0].poller.settle(
        Snapshot::failed(&Snapshot::default(), "offline"),
        Some(900),
        600,
        Instant::now(),
    );
    let due = pollers.providers[0].poller.due;
    let (first, _) = pollers.poll_once(&config.daemon).await;
    assert_eq!(pollers.providers[0].poller.due, due);
    assert_eq!(pollers.providers[0].poller.fails, 1);
    // Clients age each provider's rows against its own cadence.
    assert_eq!(first.source_poll_secs.get("anthropic"), Some(&600));
    assert!(
        first
            .rows
            .iter()
            .find(|row| row.key == CLAUDE_SESSION)
            .unwrap()
            .poll
    );

    // Toggle an empty row while another row keeps the provider enabled, and shorten
    // configuration cadence during backoff. Neither change requires an outbound poll.
    config
        .daemon
        .usage_items
        .get_mut(CLAUDE_SESSION)
        .unwrap()
        .poll = false;
    config
        .daemon
        .usage_items
        .get_mut(CLAUDE_WEEK)
        .unwrap()
        .interval_secs = Some(300);
    let (published, _) = pollers.poll_once(&config.daemon).await;
    assert_eq!(pollers.providers[0].poller.due, due);
    assert_eq!(pollers.providers[0].poller.fails, 1);
    assert_eq!(published.source_poll_secs.get("anthropic"), Some(&300));
    let session = published
        .rows
        .iter()
        .find(|row| row.key == CLAUDE_SESSION)
        .unwrap();
    assert!(!session.poll);
    assert!(session.window.is_none());
    assert!(session.stale);
    assert!(
        published
            .rows
            .iter()
            .find(|row| row.key == CLAUDE_WEEK)
            .unwrap()
            .poll
    );
}

#[test]
fn credential_renewal_shortens_only_an_established_failure_delay() {
    let fixture = std::env::temp_dir().join(format!("credential-stamp-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&fixture).unwrap();
    let path = fixture.join("credentials");
    std::fs::write(&path, "credentials").unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    let first = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
    let renewed = first + Duration::from_secs(60);
    file.set_modified(first).unwrap();
    let config = crate::config::Daemon {
        claude_credentials: path.to_str().unwrap().into(),
        ..Default::default()
    };
    let now = Instant::now();
    let mut poller = Poller::new("Anthropic", now);
    poller.settle(
        Snapshot::failed(&Snapshot::default(), "expired"),
        None,
        600,
        now,
    );
    let deadline = poller.due;
    let mut stamp = None;
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(
        poller.due, deadline,
        "initial discovery must not bypass backoff"
    );
    assert_eq!(poller.fails, 1);
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(
        poller.due, deadline,
        "unchanged credentials preserve backoff"
    );
    file.set_modified(renewed).unwrap();
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(poller.due, now);
    assert_eq!(poller.fails, 0);
    poller.settle(
        Snapshot {
            ok: true,
            ..Default::default()
        },
        None,
        600,
        now,
    );
    file.set_modified(renewed + Duration::from_secs(60))
        .unwrap();
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(
        poller.due, deadline,
        "successful polling keeps its cadence after renewal"
    );
    std::fs::remove_dir_all(fixture).unwrap();
}

#[test]
fn login_creating_credentials_ends_failure_delay_but_not_rate_limit() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("credentials");
    let config = crate::config::Daemon {
        claude_credentials: path.to_str().unwrap().into(),
        ..Default::default()
    };
    let now = Instant::now();
    let failed = || Snapshot::failed(&Snapshot::default(), "missing credentials");
    let mut poller = Poller::new("Anthropic", now);
    poller.settle(failed(), None, 600, now);
    let deadline = poller.due;
    let mut stamp = None;
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(poller.due, deadline, "the first check leaves backoff alone");
    std::fs::write(&path, "credentials").unwrap();
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!((poller.due, poller.fails), (now, 0));

    poller.settle(failed(), Some(3600), 600, now);
    let limited = poller.due;
    assert!(limited >= now + Duration::from_secs(3600));
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000))
        .unwrap();
    watch_anthropic_stamp(&config, &mut poller, &mut stamp, now);
    assert_eq!(poller.due, limited);
    assert_eq!(poller.fails, 1);
}

#[tokio::test]
async fn missing_credentials_hide_rows_and_restored_credentials_recover_them() {
    let Some(root) = crate::test_support::isolated() else {
        return;
    };
    let path = root.join("claude.json");
    let mut config = crate::config::Daemon {
        claude_credentials: path.to_str().unwrap().into(),
        ..Default::default()
    };
    config.usage_items.insert(
        CLAUDE_SESSION.into(),
        crate::config::UsageItem {
            poll: true,
            interval_secs: None,
        },
    );
    let mut provider = Provider {
        source: "anthropic".into(),
        account: crate::usage::accounts::accounts(&config, "anthropic").remove(0),
        poller: Poller::new("Anthropic", Instant::now()),
        pipeline: poll_anthropic,
        creds_stamp: None,
    };
    async fn poll(provider: &mut Provider, config: &crate::config::Daemon) -> Snapshot {
        provider.poller.due = Instant::now();
        poll_one(provider, config, Instant::now(), 300).await;
        merge([("anthropic", &provider.poller.snap)], config)
    }
    let missing = poll(&mut provider, &config).await;
    assert!(missing.sources.is_empty());
    assert!(!missing.rows.iter().any(|row| row.provider == "anthropic"));
    assert!(
        missing
            .catalog
            .iter()
            .any(|row| row.provider == "anthropic")
    );

    let credentials = r#"{"claudeAiOauth":{"accessToken":"token"}}"#;
    std::fs::write(&path, credentials).unwrap();
    let (url, handle) =
        super::super::test_http::server(200, "", r#"{"five_hour":{"utilization":37}}"#);
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let good = poll(&mut provider, &config).await;
    handle.join().unwrap();
    assert!(good.ok);
    assert_eq!(good.windows.len(), 1);
    assert!(
        good.rows
            .iter()
            .any(|row| row.key == CLAUDE_SESSION && row.poll)
    );

    std::fs::remove_file(&path).unwrap();
    let removed = poll(&mut provider, &config).await;
    assert!(removed.windows.is_empty());
    assert!(!removed.rows.iter().any(|row| row.provider == "anthropic"));
    assert_eq!(provider.poller.snap.windows, good.windows);

    std::fs::write(&path, "not json").unwrap();
    let malformed = poll(&mut provider, &config).await;
    assert_eq!(malformed.windows, good.windows);
    assert_eq!(malformed.failed_sources, ["anthropic"]);
    assert!(!provider.poller.snap.credentials_missing);

    std::fs::write(&path, credentials).unwrap();
    let (url, handle) = super::super::test_http::server(500, "", "{}");
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let stale = poll(&mut provider, &config).await;
    handle.join().unwrap();
    assert_eq!(stale.windows, good.windows);
    assert_eq!(stale.failed_sources, ["anthropic"]);
    assert!(
        stale
            .rows
            .iter()
            .any(|row| row.key == CLAUDE_SESSION && row.stale)
    );

    let (url, handle) = super::super::test_http::server(200, "", r#"{"changed":true}"#);
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let unrecognized = poll(&mut provider, &config).await;
    handle.join().unwrap();
    assert_eq!(unrecognized.windows, good.windows);
    assert_eq!(unrecognized.failed_sources, ["anthropic"]);

    let (url, handle) = super::super::test_http::server(429, "Retry-After: 900\r\n", "{}");
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let before = Instant::now();
    let limited = poll(&mut provider, &config).await;
    handle.join().unwrap();
    assert_eq!(limited.windows, good.windows);
    assert!(provider.poller.due >= before + Duration::from_secs(900));

    let (url, handle) =
        super::super::test_http::server(200, "", r#"{"five_hour":{"utilization":37}}"#);
    crate::test_support::set_env("SLOPD_USAGE_URL", url);
    let recovered = poll(&mut provider, &config).await;
    handle.join().unwrap();
    assert!(recovered.ok);
    assert!(recovered.failed_sources.is_empty());
}

#[tokio::test]
async fn default_configuration_does_not_poll_any_provider() {
    let config = crate::config::Daemon {
        claude_credentials: "/nonexistent/claude.json".into(),
        openai_credentials: "/nonexistent/auth.json".into(),
        ..Default::default()
    };
    let mut pollers = UsagePollers::new();
    pollers.reconcile(&config, Instant::now());
    assert!(!pollers.providers.is_empty());
    for provider in &mut pollers.providers {
        provider.pipeline = |_| panic!("disabled polling must not read credentials");
    }
    let (published, wait) = pollers.poll_once(&config).await;
    assert_eq!(wait, LOOK);
    assert!(published.sources.is_empty());
    assert!(published.windows.is_empty());
    assert!(published.rows.iter().all(|row| !row.poll));
}

#[test]
fn a_poller_follows_its_account_when_another_account_logs_out() {
    let Some(_) = crate::test_support::isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("home")).unwrap();
        command.env("HOME", root.join("home"));
    }) else {
        return;
    };
    let table = crate::presets::Table::builtins();
    let claude = |profile: &str, account: &str| {
        crate::profiles::create(&table, "claude", profile, false).unwrap();
        let path = crate::profiles::dir("claude", profile)
            .unwrap()
            .join(".claude/.credentials.json");
        std::fs::write(
            path,
            serde_json::json!({"claudeAiOauth": {"accessToken": "t", "accountUuid": account}})
                .to_string(),
        )
        .unwrap();
    };
    claude("default", "acct-a");
    claude("work", "acct-b");
    let d = crate::config::Daemon::default();
    let mut pollers = UsagePollers::new();
    let now = Instant::now();
    pollers.reconcile(&d, now);
    let numbers = |label: &str| {
        crate::usage::parse(
            &serde_json::json!({"five_hour": {"utilization": 10}}),
            label.into(),
        )
    };
    pollers.providers[0].poller.snap = numbers("a");
    pollers.providers[1].poller.snap = numbers("b");
    pollers.providers[1].poller.fails = 2;
    let due = now + Duration::from_secs(900);
    pollers.providers[1].poller.due = due;

    // The default profile logs out: the work account becomes the first one.
    std::fs::remove_file(
        crate::profiles::dir("claude", "default")
            .unwrap()
            .join(".claude/.credentials.json"),
    )
    .unwrap();
    pollers.reconcile(&d, now);
    let first: Vec<_> = pollers
        .providers
        .iter()
        .filter(|provider| provider.source == "anthropic")
        .collect();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].account.id, "acct-b");
    // Account A's numbers never show under B; B keeps its backoff.
    assert!(first[0].poller.snap.windows.is_empty());
    assert_eq!(first[0].poller.fails, 2);
    assert_eq!(first[0].poller.due, due);
}
