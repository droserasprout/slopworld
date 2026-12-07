# Daemon Git boundary

`slopd/src/git/` owns host-side inspection and restricted Git execution. Inspection
must not execute repository helpers or mutate repository/global configuration.
Required filters or unavailable enforcement can make inspection fail. Agent launch
policy is separate; see [sandbox](sandbox-isolation.md).

Inspection paths are literal filesystem identities, not Git pathspec expressions.
Unsupported UTF-8 paths fail explicitly rather than becoming replacement-character
paths on the wire. Status parsing owns the row cap; shared process helpers bound
stderr, and both readers remain owned by the request until child cleanup.

Nested repositories remain boundary rows; parent status does not recurse into their
contents. Capped status exposes a lower-bound changed-path total and omits line
counts, with completeness false. Optional count failure leaves status available.

`git/patch.rs` serves the diff pane's bounded unified patch on a route outside the
session boundary. Git failures carry its stderr to the pane. Untracked files must
resolve inside the repository, and symlinks are diffed as links, never followed.

[Worktrees](daemon-worktrees.md) own checkout allocation/removal and metadata
coordination. The Git UI (`web/src/sidebar/git/`, `web/src/views/git/`) owns presentation and interpreting partial replies. Root-only POST /api/git resolves the configured checkout and verifies the expected repository root. Rust owns stage, unstage, discard and commit arguments, rename sources and current status validation.
