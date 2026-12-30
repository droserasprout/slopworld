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

## Settings edits

- A patch keeps the settings it omits. A replacement keeps workspace records.
- `config.toml` may hold offline edits that the daemon has not accepted. A patch therefore
  applies twice: to the accepted settings, which are published, and to the file, whose other
  edits wait for the next start. A replacement accepts the whole text, except that the
  hidden token stands for the one in the file, which also waits if it is new.
- Unknown keys survive an edit, without bringing back a known field that was cleared.
- A new bind address takes effect on restart. Token rotation applies at once and updates the
  local endpoint descriptor.
- Credentials of remote daemons belong to the client.

## Transactions

A journal under the data root covers changes to several records. It is bound to the current
roots, and recovery rejects a changed mapping before it writes. Recovery handles an
interrupted process, not a power loss. [Task batches](agent-tasks.md#persistence) commit on
their own.

Before recovery, startup reserves the configured and recovery endpoints, so two daemons
cannot recover the same store.

Hold the session and worktree guards and the persistence gate through commit, rollback,
publication and endpoint updates, even after the requester has gone. Announce the change
afterward. Root and Library operations cannot accept each other's revisions.

An exclusive admission reloads the configuration before it authorizes, under the session
write guard. A shared admission checks freshness before it takes the read guard.

[Library](daemon-library.md) items support live reload. A failed reload keeps the accepted
catalog and is retried.

## Client preferences

`application/client_preferences.rs` owns a separate document, and its saves skip the session
boundary. The client owns the JSON inside and the rules for device overlays.

## Tests

Use the production stores and transaction owners in fixtures.
