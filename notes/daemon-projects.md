# Projects

A project supplies a working directory and shared mounts; an agent owns its launch settings.
`application/projects.rs` coordinates catalog policy and relocation through [configuration
transactions](daemon-config-stores.md). `config/resolution.rs` resolves launch settings, and
`sandbox/` builds the mounts ([mount safety](sandbox-isolation.md)). Session adapters supply
identity, attachment checks and guards.

## Rename and removal

A rename updates saved agent, host-shell and Library references in one transaction, and
checks Library revisions before it writes a record. Captured definitions and mount shortcuts
hold copied values, not references.

Removal is blocked while any saved reference or [worktree record](daemon-worktrees.md)
remains, including those of stopped sessions. A successful removal archives the
[board](project-boards.md).

Running one-shot workers and temporary errands hold their project by name in live state
only, so rename and removal wait until they end.

## Temporary projects

Temporary mode is fixed at creation. A configured temporary project persists until it is
removed. A Library errand uses an in-memory project that goes with its session, and its name
stays reserved against new and renamed projects. Their directories follow the host's `/tmp`
cleanup, not the session.

## The `projects` push

The push carries the whole catalog: every project with its inspected checkouts, main first.
Clients apply it and read nothing after a change or a connect.

`projects::publish` only requests a push. `CatalogPush` builds it outside the caller's
guards and turns the requests that arrive during a build into one more build. The last push
therefore follows the last change, and one inspection serves every client. The connect
snapshot builds its own. `GET /api/projects?checkouts=true` answers with the same catalog.

## Identity

Projects and worktrees get opaque IDs under the session boundary and the worktree gate.
Allocation takes retained storage and references into account, and edits keep the ID.
`storage_id.rs` owns the format.
