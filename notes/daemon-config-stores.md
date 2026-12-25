# Configuration ownership

The daemon owns machine settings, workspace records and the local endpoint descriptor.
Changes go through its APIs; files edited offline are accepted at startup. [Runtime
paths](ops-paths.md) owns locations, and the [compatibility policy](core-compatibility.md)
applies to every format here.

| Module | Owns |
| --- | --- |
| `config/` | Validation and client views |
| `config/transactions/` | Commit and rollback |
| `storage/` | Records and recovery |
| `application/configuration.rs` | Live validation, accepted state and endpoint updates |
| `application/workspace.rs` | Workspace transactions and the worktree gate |

`ConfigAuthority` holds the accepted configuration, grants and credential epochs under one
lock. Startup loads workspace records once, and the running daemon uses accepted indexes.

## Settings edits

- A patch keeps the settings it omits. A replacement keeps workspace records. Neither
  accepts inline workspace membership or Library items.
- Unknown keys survive an edit, without bringing back a known field that was cleared.
- The redacted-token sentinel keeps the secret, and a blank token fails. Only a missing
  settings file generates a first-start token.
- Root API patches and `slopctl config set` may change the bind address and the token. The
  bind takes effect on restart. Token rotation applies at once and updates the local
  endpoint descriptor.
- Credentials of remote daemons belong to the client and are saved by
  `slopctl endpoint add`.

## Transactions

A journal under the data root covers changes to several records. It binds its paths to the
normalized roots and the settings filename, and recovery rejects a changed mapping before it
writes. Recovery handles an interrupted process, not a power loss. [Task
batches](agent-tasks.md#persistence) commit on their own.

Before recovery, startup reserves the configured and recovery endpoints, with every usable
DNS answer, so two daemons cannot recover the same store.

Hold the session and worktree guards and the persistence gate through commit, rollback,
publication and endpoint updates, even after the requester has gone. Announce the change
afterward. Root and Library operations cannot accept each other's revisions.

An exclusive admission reloads the configuration before it authorizes, under the session
write guard. A shared admission checks freshness before it takes the read guard. Owned
asynchronous work keeps the configuration scope that authorized it.

## Library reload

[Library](daemon-library.md) items support live reload. The reload checks membership and
file revisions, recovers the journal, and checks again before it publishes. A failed
recovery keeps the accepted catalog and is retried. A changed sibling must not hide a
deletion.

## Client preferences

`application/client_preferences.rs` owns a separate document under the configuration root.
Its shared layer and the device overlays use one persisted revision. The atomic replacement
comes first, then the accepted state, then the event. Saves skip the session boundary. The
client owns the JSON inside and the overlay rules.

## Tests

Use the production stores and transaction owners in fixtures. Record-specific rules are in
[projects](daemon-projects.md), [worktrees](daemon-worktrees.md),
[lifecycle](daemon-session-lifecycle.md) and [host tabs](daemon-host-terminals.md).
