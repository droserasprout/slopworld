# Preset ownership and resolution

`presets.rs` owns the preset catalogs and `presets/edit.rs` serializes changes to them.
`config/resolution.rs` expands dependencies before a session's own additions, including the
implicit global preset. Sandbox validation rejects cycles. Project mounts are separate.
[Sandbox presets](../docs/src/sandbox/sandbox-presets.md) documents them for users.

API replies list their fields explicitly, so a new schema field does not reach clients by
itself. Test preset parsing and sandbox mechanisms, not the contents of shipped presets.

## App features

A feature is a toggle stored inside its app's definition. `presets/features.rs` validates
and flattens them. `Table::command` returns the launch definition, with the arguments of
enabled features appended and their settings merged into one value. `Table::app` returns the
stored definition, which files, copies and source labels use.

Claude Code honors only the last `--settings` flag, so a feature must never append its own.
Catalog replies carry the flattened `launch_cmd`, so clients never merge settings.

The `briefing` features add a SessionStart hook that runs `slopctl prime`, and both apps run
it again after compaction. Codex skips untrusted hooks, and a hook passed with `-c` is never
trusted. Its feature therefore bypasses hook trust for the whole launch, which also runs
hooks that other agents added to the same profile.

Shell choices keep their basename in settings. `shells.rs` resolves it to the first
executable path of that name in `/etc/shells`. Command presets take priority.

## App profiles

Claude and Codex configuration roots are `profile` paths. Each agent mounts its SlopWorld
profile over them (`profiles.rs`) and never the host's own. Agents on one profile share
logins, hooks and MCP definitions, so one agent's edit runs in the others' sandboxes but not
on the host.

Conversation state stays private to the agent, and [auto-resume](agent-auto-resume.md) reads
it there. Codex keeps its thread index in private `/tmp/codex-state` through
`CODEX_SQLITE_HOME`, because a shared index would list rollouts that this agent cannot open.

Creating a profile fills an unlisted sibling directory and then publishes it atomically. The
startup sweep removes what an interrupted create or delete left behind.

OpenCode's configuration is private and writable, because its background server writes
`service.json` there. The seed excludes the host's copy of that file, so each agent starts
its own server.

## Paths and environment

- `sandbox/paths.rs` expands `${VAR:paths}` for ordinary binds. Validation and mount
  selection share that expansion and check every entry separately. Other path fields hold
  one path.
- A missing path needs no rule, because nothing hides it. `cache` entries in older preset
  files apply as `rw`.
- The environment follows the same model as paths. The sandbox inherits slopd's environment,
  `hide_env` patterns hide variables, and a later preset's `env` exposes them again
  (`inherits` in `sandbox/bind/mod.rs`). The default lists hide credentials and the
  variables that name hidden sockets. `XDG_RUNTIME_DIR` stays and names the empty private
  directory.
- slopd's service, shell and terminal variables, its URL and its token are never inherited.
  Launch sets its own, or they describe slopd.
- An SSH preset exposes files and sockets but does not change what OpenSSH selects. An
  explicit `IdentityAgent` wins over `SSH_AUTH_SOCK`, and the selected socket must be
  mounted as well. See [SSH agents](../docs/src/sandbox/sandbox-presets.md#ssh-agents).
- Never overlay `~/.android` with a private copy. ADB clients on the shared network can
  restart the host's server, which must keep the host's device keys.

SlopWorld development needs no preset: toolchains, caches and build variables come from the
visible host. Install tools on the host or under a prefix in the writable project. Never
expose the whole home or the application data root to make an installation work.

## Warnings

A warning describes access and does not gate it. Its text does not change the declared
severity.

Presets that grant tmux or the daemon's configuration are always host control. The catalog
still reports the declared level, so an editor that saves an entry back never turns that
floor into a declaration. `web/src/views/settings/presetWarnings.ts` takes the highest
severity through all dependencies. Locked rows keep their warnings, and a missing reference
is a separate, invalid state.

The SlopWorld control switch has no presets: it is a role of the agent's token, which
[agent grants](agent-grants.md) describe. A preset with `daemon_config` mounts the endpoint
read-only, but the file holds the root credential, and read-only access does not limit what
the credential can do. Credentials of named
peers stay out of ordinary presets.
