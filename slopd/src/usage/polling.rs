//! Provider execution and credential watching; schedule owns policy, publication owns views.
use super::Snapshot;
use super::accounts::{Account, accounts, claim, settings_for};
use super::providers::{
    ProviderError, ProviderPipeline, credentials_missing, poll_anthropic, poll_openai,
};
use super::publication::{merge, report_poll};
use super::rows::provider_enabled;
use super::schedule::{Poller, filter_snapshot};
use std::time::{Duration, Instant, SystemTime};

struct Provider {
    /// `anthropic`, or `anthropic~work` for a further account.
    source: String,
    account: Account,
    poller: Poller,
    pipeline: ProviderPipeline,
    /// The account's login file stamp, for [`watch_anthropic_stamp`].
    creds_stamp: Option<Option<SystemTime>>,
}

/// The providers and how to read them; each account of one gets its own poller.
const PROVIDERS: [(&str, &str, ProviderPipeline); 2] = [
    ("anthropic", "Anthropic", poll_anthropic),
    ("openai", "OpenAI", poll_openai),
];

fn preserve_parse_failure(previous: &Snapshot, parsed: Snapshot) -> Snapshot {
    if parsed.ok {
        parsed
    } else {
        Snapshot::failed(
            previous,
            parsed
                .error
                .unwrap_or_else(|| "provider returned no usable usage data".into()),
        )
    }
}

/// Watch the credential file to detect host login renewal before a retry delay ends.
/// An expired token can cause a delay of up to half an hour.
/// Each Claude account's login file is watched; Codex logins are not.
fn watch_anthropic_stamp(
    d: &crate::config::Daemon,
    poller: &mut Poller,
    // Outer None: not checked yet. Inner None: checked, file absent.
    anthropic_creds_stamp: &mut Option<Option<SystemTime>>,
    now: Instant,
) {
    let creds_path = d.claude_credentials_path();
    let stamp = std::fs::metadata(&creds_path)
        .and_then(|md| md.modified())
        .ok();
    if Some(stamp) != *anthropic_creds_stamp {
        // Credential rewrites end a retry delay only after a failure: Claude Code rewrites the
        // file on token refresh, which must not drive the poll rate or cut a rate limit short.
        let rate_limited = poller.rate_limited_until.is_some_and(|until| until > now);
        if anthropic_creds_stamp.is_some() && poller.fails > 0 && !rate_limited {
            poller.fails = 0;
            poller.due = now;
        }
        *anthropic_creds_stamp = Some(stamp);
    }
}

fn settle_join(
    previous: &Snapshot,
    result: Result<(Snapshot, Option<u64>), tokio::task::JoinError>,
) -> (Snapshot, Option<u64>) {
    match result {
        Ok(result) => result,
        Err(error) => (
            Snapshot::failed(previous, format!("usage poll task failed: {error}")),
            None,
        ),
    }
}

/// Poll one provider and update its state. The descriptor supplies provider-specific functions.
/// Scheduling accepts the result; publication formats diagnostics after acceptance.
async fn poll_one(provider: &mut Provider, d: &crate::config::Daemon, now: Instant, base: u64) {
    if provider.poller.due > now {
        return;
    }

    let mut prev = provider.poller.snap.clone();
    // A restored credential makes retained values visible even if the request then fails.
    prev.credentials_missing = false;
    let config = settings_for(d, &provider.source, &provider.account);
    let pipeline = provider.pipeline;
    let account = provider.account.clone();
    let (next, asked) = settle_join(
        &provider.poller.snap,
        tokio::task::spawn_blocking(move || match pipeline(&config) {
            Err(ProviderError::Credentials(e)) => {
                let mut next = Snapshot::failed(&prev, format!("{e:#}"));
                next.credentials_missing = credentials_missing(&e);
                (next, None)
            }
            Err(ProviderError::Request(e)) => {
                let asked = e.retry_after;
                (Snapshot::failed(&prev, e), asked)
            }
            Ok(mut parsed) => {
                claim(&mut parsed, &account);
                (preserve_parse_failure(&prev, parsed), None)
            }
        })
        .await,
    );

    let next = filter_snapshot(&mut provider.poller, next, d, &provider.source, now);
    let transition = provider.poller.settle(next, asked, base, Instant::now());
    report_poll(provider.poller.who, &mut provider.poller.snap, transition);
}

/// Swap an account's old label for its new one on retained windows, such as when a second
/// account logs in and the first gains " · default".
fn relabel(snapshot: &mut Snapshot, old: &Account, new: &Account) {
    if old.label == new.label {
        return;
    }
    for window in &mut snapshot.windows {
        if let Some(bare) = window.label.strip_suffix(old.label.as_str()) {
            window.label = format!("{bare}{}", new.label);
        }
    }
}

/// Maximum sleep before checking configuration again, even if provider polls are due later.
/// This lets the loop detect newly enabled sources.
const LOOK: Duration = Duration::from_secs(30);

/// Provider polling state; application owns the background loop and publication.
/// Log errors without logging each successful poll.
pub(crate) struct UsagePollers {
    providers: Vec<Provider>,
}

impl UsagePollers {
    pub(crate) fn new() -> Self {
        Self {
            providers: Vec::new(),
        }
    }

    /// One poller per account now logged in. An account that stays keeps its schedule and
    /// backoff even when its position, and so its source and row keys, changes; its numbers
    /// stay only while its rows keep their keys, so they never show under another account.
    fn reconcile(&mut self, d: &crate::config::Daemon, now: Instant) {
        let mut previous = std::mem::take(&mut self.providers);
        for (source, who, pipeline) in PROVIDERS {
            for account in accounts(d, source) {
                let kept = previous
                    .iter()
                    .position(|provider| {
                        super::accounts::base(&provider.source) == source
                            && provider.account.id == account.id
                    })
                    .map(|at| previous.swap_remove(at));
                self.providers.push(match kept {
                    Some(mut provider) => {
                        if provider.source == account.source {
                            relabel(&mut provider.poller.snap, &provider.account, &account);
                        } else {
                            let mut fresh = Poller::new(who, now);
                            fresh.fails = provider.poller.fails;
                            fresh.due = provider.poller.due;
                            fresh.interval = provider.poller.interval;
                            fresh.rate_limited_until = provider.poller.rate_limited_until;
                            provider.poller = fresh;
                            provider.source = account.source.clone();
                        }
                        provider.account = account;
                        provider
                    }
                    None => Provider {
                        source: account.source.clone(),
                        account,
                        poller: Poller::new(who, now),
                        pipeline,
                        creds_stamp: None,
                    },
                });
            }
        }
    }

    pub(crate) async fn poll_once(&mut self, d: &crate::config::Daemon) -> (Snapshot, Duration) {
        let now = Instant::now();
        self.reconcile(d, now);
        for provider in &mut self.providers {
            if super::accounts::base(&provider.source) == "anthropic" {
                watch_anthropic_stamp(
                    &settings_for(d, &provider.source, &provider.account),
                    &mut provider.poller,
                    &mut provider.creds_stamp,
                    now,
                );
            }
            if let Some(interval) = provider.poller.prepare(d, &provider.source, now) {
                poll_one(provider, d, now, interval).await;
            }
        }

        // A provider with no logged-in profile has no credentials: its rows stay hidden.
        let missing = Snapshot {
            credentials_missing: true,
            ..Default::default()
        };
        let absent = PROVIDERS.iter().filter(|(source, _, _)| {
            !self
                .providers
                .iter()
                .any(|provider| super::accounts::base(&provider.source) == *source)
        });
        // Resolve every lap: config toggles also affect placeholders with no retained windows.
        let mut out = merge(
            self.providers
                .iter()
                .map(|provider| (provider.source.as_str(), &provider.poller.snap))
                .chain(absent.map(|(source, _, _)| (*source, &missing))),
            d,
        );
        out.source_poll_secs = self
            .providers
            .iter()
            .filter(|provider| provider_enabled(d, &provider.source))
            .filter_map(|provider| Some((provider.source.clone(), provider.poller.interval?)))
            .collect();

        let due = self
            .providers
            .iter()
            .filter(|provider| provider_enabled(d, &provider.source))
            .map(|provider| provider.poller.due)
            .min();

        let wait = due
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or(LOOK)
            .min(LOOK)
            // A poll that came back instantly must not spin the loop on a due time
            // already in the past.
            .max(Duration::from_secs(1));
        (out, wait)
    }
}

#[cfg(test)]
#[path = "polling_tests.rs"]
mod tests;
