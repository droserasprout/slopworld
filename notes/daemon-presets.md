# Preset ownership and resolution

`presets.rs` owns catalogs; `presets/edit.rs` serializes mutations.
`config/resolution.rs` expands dependencies before session additions, including the
implicit global preset. Project mounts are separate. Sandbox validation rejects cycles.
API responses explicitly project fields; schema additions do not extend them automatically.

App features are toggles stored inside their app definition; `presets/features.rs`
owns validation and flattening. `Table::command` returns the launch definition, with
enabled features' arguments appended and their settings merged into one value for the
app's settings flag; `Table::app` returns the stored definition used for files,
copies, and source labels. Claude Code keeps only the last `--settings` flag, so
features must not each append their own. Catalog replies carry the flattened
`launch_cmd` so clients never merge settings.
Test preset parsing and sandbox mechanisms, not the contents of individual shipped TOML presets.
Shell choices keep their basenames in settings. `shells.rs` resolves each to the first
executable path listed under that name in `/etc/shells`. Command presets take priority.

The `briefing` features add a SessionStart hook running `slopctl prime`; both apps
fire it again after compaction. Codex skips untrusted hooks, and a `-c` hook is never
trusted, so its feature bypasses hook trust for the whole launch, which also runs
hooks other agents added to the same profile.

Claude and Codex configuration roots are `profile` paths: each agent mounts its
SlopWorld profile over them (`profiles.rs`), never the host's own. Agents on one
profile share logins, hooks and MCP definitions, so one agent's edit runs in the
others' sandboxes but not on the host. Only conversation state stays private: resume discovery reads
`home/.claude/projects` and `home/.codex/sessions` in private state, and Codex's
thread index moves to private `/tmp/codex-state` through `CODEX_SQLITE_HOME`.
A shared index would list rollouts that this agent cannot open.

Profile creation initializes an unlisted sibling directory and publishes the completed
profile atomically. The startup sweep removes directories left by interrupted creates
and deletes.

OpenCode configuration is private and writable because its background server writes
`service.json` there. Seed configuration subdirectories but exclude the host server
descriptor so each agent starts its own server.

SlopWorld development needs no preset: toolchains, caches and build variables come from
the visible host, and `just` sets `RUSTC_WRAPPER=sccache`. The SlopWorld control switch's
read-only endpoint mount exposes the root credential; read-only access does not limit
credential use. See [sandbox isolation](sandbox-isolation.md).

Install on the host or into a dedicated prefix beneath the writable project; never
expose the whole home or application data root to make installation work. Named peer
credentials remain outside ordinary preset mounts; daemon-issued scoped credentials
preserve that boundary.

The environment follows the same model as paths: the sandbox inherits slopd's
environment, `hide_env` patterns hide variables and a later preset's `env` re-exposes
them (`sandbox/bind/mod.rs` `inherits`). The default hide lists hold credential
patterns and the variables naming hidden sockets; `XDG_RUNTIME_DIR` stays, naming the
empty private directory. slopd's service, shell and terminal variables and its own
URL/token are never inherited: launch sets its own or they describe slopd.

`cache` survives only so older user preset files keep parsing: its paths apply
as `rw`. A missing path needs no rule, since nothing hides it.

`sandbox/paths.rs` owns `${VAR:paths}` expansion for ordinary binds. Validation
and mount selection use the same expansion and guard every list entry separately.
Other path fields retain single-path semantics.

Android identity (`~/.android`) stays the host's: shared-network ADB clients can restart
the same server, which must retain the host's device keys. Never add a private overlay for it.

SSH presets expose files/sockets but do not override OpenSSH selection. Explicit
`IdentityAgent` wins over `SSH_AUTH_SOCK`; selected sockets must be mounted as well
as re-exposed. See [SSH agents](../docs/src/sandbox/sandbox-presets.md#ssh-agents).

Warning metadata describes access rather than gating permission. Explanatory text
does not change the declared severity. Generated tmux and daemon-config capabilities
force host-control severity. The preset catalog reports the declared level, so an
editor saving an entry back never turns that floor into a declaration. The client's
`web/src/views/settings/presetWarnings.ts` resolves the maximum severity through
dependencies, including the implicit global preset. Locked rows
retain warnings; editing metadata cannot downgrade root
capabilities. Missing references remain a separate invalid state.

Storage belongs to [configuration stores](daemon-config-stores.md); user configuration
to [Sandbox presets](../docs/src/sandbox/sandbox-presets.md).
