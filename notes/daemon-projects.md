# Projects

A project supplies a working directory and shared mounts; an agent owns its launch settings.
`application/projects.rs` coordinates catalog policy and relocation through [configuration
transactions](daemon-config-stores.md). `sandbox/` builds the mounts ([mount
safety](sandbox-isolation.md)).

## Rename and removal

A rename updates saved agent, host-shell and Library references in one transaction. Captured
definitions and mount shortcuts hold copied values, not references.

Removal is blocked while any saved reference or [worktree record](daemon-worktrees.md)
remains, including those of stopped sessions. A successful removal archives the
[board](project-boards.md).

Running one-shot workers and temporary errands hold their project by name in live state
only, so rename and removal wait until they end.

## Temporary projects

A configured temporary project persists until it is removed. A Library errand uses an
in-memory project that goes with its session, and its name stays reserved against new and
renamed projects. Their directories follow the host's `/tmp` cleanup, not the session, but an
errand that leaves nothing takes its directory along.

Another account can create `/tmp/slopworld` or a project in it first, and Claude trusts the
whole root. `session/lifecycle/temp_dirs.rs` therefore closes the root to other accounts and
refuses links and other owners. An errand always gets a new directory and skips a name that
is taken on disk. Only a configured project reopens the directory of its name.

## The `projects` push

The push carries the whole catalog with its inspected checkouts. Clients apply it and read
nothing after a change or a connect. `projects::publish` only requests a push: `CatalogPush`
builds it outside the caller's guards and folds requests that arrive during a build into one
more. The last push therefore follows the last change.
