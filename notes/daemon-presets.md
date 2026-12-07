# Preset ownership and resolution

`presets.rs` owns catalogs/snapshots; `presets/edit.rs` serializes mutations.
`config/resolution.rs` expands dependencies before session additions, including the
implicit global preset. Project mounts are separate. Sandbox validation rejects cycles.
API responses explicitly project fields; schema additions do not extend them automatically.

App features are toggles stored inside their app definition; `presets/features.rs`
owns validation and flattening. `Table::command` returns the launch definition, with
enabled features' arguments appended and their settings merged into one value for the
app's settings flag; `Table::app` returns the stored definition used for files,
copies, and source labels. Claude Code keeps only the last `--settings` flag, so
features must not each append their own. Catalog replies carry the flattened
`launch_cmd` so clients never merge settings. Captured command snapshots hold the
flattened definition and keep their pinned command line.
Test preset parsing and sandbox mechanisms, not the contents of individual shipped TOML presets.

Claude and Codex configuration roots are shared read-write with the host so logins
and edits reach every agent; this deliberately accepts host-control risk from hooks
and MCP definitions. Only conversation state stays private: resume discovery reads
`home/.claude/projects` and `home/.codex/sessions` in private state, and Codex's
thread index moves to private `/tmp/codex-state` through `CODEX_SQLITE_HOME`.
A shared index would list rollouts that this agent cannot open.

OpenCode configuration is private and writable because its background server writes
`service.json` there. Seed configuration subdirectories but exclude the host server
descriptor so each agent starts its own server.

`slopworld-dev` forwards build variables and sets `RUSTC_WRAPPER=sccache`; toolchains
and caches come from the visible host. `slopworld-debug` adds writable installation
paths and host capabilities. Its read-only endpoint mount exposes the root credential;
read-only access does not limit credential use. See [sandbox isolation](sandbox-isolation.md).

Install on the host or into a dedicated prefix beneath the writable project; never
expose the whole home or application data root to make installation work. Named peer
credentials remain outside ordinary preset mounts; daemon-issued scoped credentials
preserve that boundary.

`cache` survives only so older files and agent snapshots keep parsing: its paths apply
as `rw`. A missing path needs no rule, since nothing hides it.

`sandbox/paths.rs` owns `${VAR:paths}` expansion for ordinary binds. Validation
and mount selection use the same expansion and guard every list entry separately.
Other path fields retain single-path semantics.

Android identity (`~/.android`) stays the host's: shared-network ADB clients can restart
the same server, which must retain the host's device keys. Never add a private overlay for it.

SSH presets expose files/sockets but do not override OpenSSH selection. Explicit
`IdentityAgent` wins over `SSH_AUTH_SOCK`; selected sockets must be mounted as well
as forwarded. See [SSH agents](../docs/src/sandbox/sandbox-presets.md#ssh-agents).

Warning metadata describes access rather than gating permission. Explanatory text
does not change the declared severity. Generated tmux and daemon-config capabilities
force host-control severity. The preset catalog reports the declared level, so an
editor saving an entry back never turns that floor into a declaration. The client's
`web/src/views/settings/presetWarnings.ts` resolves the maximum severity through
dependencies and template snapshots, including the implicit global preset. Locked rows
retain warnings; editing metadata cannot downgrade root
capabilities. Missing references remain a separate invalid state.

Storage belongs to [configuration stores](daemon-config-stores.md); user configuration
to [Sandbox presets](../docs/src/sandbox/sandbox-presets.md).
