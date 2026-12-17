# Usage polling

`usage/` owns provider reads, parsing, row policy, and scheduling with caller-supplied
monotonic time. `application/usage.rs` owns the background loop, retained snapshot,
and change-only publication. It reads accepted settings without retaining the session
manager. The loop polls only while a root WebSocket is connected
(`application/viewers.rs` counts them; the music poll shares the gate); idling keeps due
times, so the first connect polls only providers that came due. `GET /api/usage` is open to
scoped agent tokens (`slopctl usage`, SW-235) and returns the retained snapshot without
waking polling, so agent reads never multiply upstream requests.
Wire fields and units belong to the shared protocol.

Providers fail and back off independently, retaining last-good values and timestamps.
Changing cadence must not erase backoff. Missing credentials hide retained readouts;
malformed credentials and request failures leave stale values visible. Unknown
upstream shapes are errors. Credential watching can shorten Claude's failure delay;
Codex does not use that mechanism.

The settings catalog retains discovered rows even when polling is disabled or
credentials are missing. Only explicitly enabled rows cause polling. One request may
serve several rows; use their fastest effective interval within provider limits.
Resolve rows between polls: enabled sources without data get placeholders, but windows
omitted from a valid partial response are inapplicable. Keep upstream availability
separate from display filtering, and retain absolute reset deadlines when rebasing
countdowns to a new poll timestamp.

Later accounts of one provider (profiles on other logins) carry a `~profile` suffix on
their source and window keys. Row settings are per window kind: look them up by
`accounts::base`, never by the suffixed key. Per-source wire maps (fetch times, poll
intervals, failures) are keyed by the account source, which each row carries as `source`;
`provider` cannot tell accounts apart. The shared Anthropic cache keeps one file pair per
credentials path and endpoint, and stores the token digest inside, so a rotated or switched
token is a miss without leaving a new pair behind.

The web client owns client ages and row editing. Setup belongs to
[Usage polling](../docs/src/agents/usage.md#usage-polling).
