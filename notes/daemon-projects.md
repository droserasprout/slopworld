# Projects

Projects supply working directories and shared mounts; agents own launch settings.
`application/projects.rs` coordinates catalog policy and relocation through
[configuration transactions](daemon-config-stores.md). Session adapters supply identity,
attachment checks, and guards through commit or rollback. `config/resolution.rs`
resolves launch settings; `sandbox/` constructs mounts.

Temporary mode is fixed at creation. Rename updates saved agent, host-shell, and
library references in one transaction, checking library revisions before record writes.
Captured definitions and mount shortcuts hold copied values, not project references.
Removal is blocked while any saved reference or [worktree record](daemon-worktrees.md)
remains, including stopped sessions. Successful removal archives the [project board](project-boards.md).
Running one-shot workers and temporary errands hold their project by name in live
state only, so rename and removal wait until they end. Names of in-memory errand
projects stay reserved against new and renamed projects.

Configured temporary projects persist until removed. Library errands use in-memory
project records discarded with the session. Their directories follow the host's `/tmp`
cleanup policy rather than session deletion.

The `projects` push carries the whole catalog: every project with its inspected
checkouts (`ProjectCheckouts`, main first), so clients apply it and read nothing after a
change or a connect. `projects::publish` only requests it: `CatalogPush` builds it
detached, outside the caller's guards, and coalesces requests that land during a build
into one more build, so the last push follows the last change and each push costs one
inspection (two Git children per checkout) for all clients. The connect snapshot builds
its own. `GET /api/projects?checkouts=true` answers the same catalog for a client's read.

Projects and worktrees allocate opaque IDs under the session boundary and worktree
gate. Allocation accounts for retained storage and references; edits preserve identity.
The format belongs to `storage_id.rs`. Mount safety belongs to
[sandbox isolation](sandbox-isolation.md); editing to
[Configuring agents](../docs/src/agents/configuring-agents.md).
