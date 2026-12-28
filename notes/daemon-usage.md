# Usage polling

`usage/` reads and parses providers, decides which rows apply and schedules polls against
time supplied by the caller. `application/usage.rs` owns the background loop and the
retained snapshot, and publishes only changes. [Usage
polling](../docs/src/agents/usage.md#usage-polling) covers setup. The web client owns ages
and row editing.

The loop polls only while a root WebSocket is connected (`application/viewers.rs`; the music
poll uses the same gate), and only for rows that are explicitly enabled. `GET /api/usage` is
open to agent tokens and never wakes the poller, so agents cannot multiply upstream
requests.

## Failures

Providers fail and back off independently and keep their last good values and timestamps.

- Changing the interval must not erase a backoff.
- Missing credentials hide the retained values. Malformed credentials and failed requests
  leave them visible as stale.
- An unknown upstream shape is an error.

## Rows

The settings catalog keeps discovered rows, even while polling is off or credentials are
missing. Keep what the provider offers separate from what is displayed, and keep reset
deadlines absolute when a new poll moves the countdown.

Additional accounts of one provider carry a `~profile` suffix on their source and window
keys.

- Row settings are per kind of window. Look them up with `accounts::base`, never by the
  suffixed key.
- Fetch times, intervals and failures are keyed by the account's `source`. `provider` cannot
  tell two accounts apart.
