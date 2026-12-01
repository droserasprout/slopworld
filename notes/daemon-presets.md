# Preset ownership and resolution

`presets.rs` owns catalogs/snapshots; `presets/edit.rs` serializes mutations.
`config/resolution.rs` expands dependencies before session additions, including the
implicit global preset. Project mounts are separate. Sandbox validation rejects cycles.
API responses explicitly project fields; schema additions do not extend them automatically.

App variants live inside their root definition and resolve as `app/variant`.
`Table::command` flattens them; `Table::app` returns the stored root used for files,
copies, and source labels. App-specific behavior such as image paste or titles uses
`presets::app_name`, never the qualified name. Before variants, bare `codex` and
`claude` launched tuned commands. `config/variant_migration.rs` upgrades those
stored selections in agent records and `[defaults]` once. A `preset_schema` marker
written on save keeps a later vanilla choice. Captured command snapshots keep their
pinned command line.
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

`slopworld-dev` supplies read-only game, user font, and installed browser inputs,
Node/Python/.NET/Rust tooling, and shared compiler caches. Rustup
needs writable download/staging paths as well as toolchains/update hashes; otherwise
the read-only parent blocks installation. `slopworld-debug` adds writable installation
paths, endpoint-named profile directories, the independent browser cache, and host
capabilities. Its read-only endpoint mount exposes the root credential;
read-only access does not limit credential use. See [sandbox isolation](sandbox-isolation.md).

Host SDKs remain read-only: provision matching WASM workloads on the host or use
a writable project-local SDK. Emscripten's pinned toolchain and build cache belong
to the checkout. Browser source installation replaces complete owned trees with
same-filesystem renames; individual bind mounts cannot support that handoff. Install
on the host or into a dedicated prefix beneath the writable project, never expose
the whole home or application data root to make installation work. Saved game
configuration and named peer credentials remain outside ordinary preset mounts;
explicit game paths and daemon-issued scoped credentials preserve that boundary.

`cache` declares shared directories that may not exist yet. `sandbox/preset_cache.rs`
resolves/guards them; lifecycle creates them only after validating a launch plan,
using that plan's retained paths so catalog changes cannot change its mounts.
Ordinary `rw` paths remain existing-only because they may name files or sockets.
Cache contents outlive sessions.

`sandbox/paths.rs` owns `${VAR:paths}` expansion for ordinary binds. Validation
and mount selection use the same expansion and guard every list entry separately.
Other path fields retain single-path semantics. The .NET preset keeps installations
read-only and redirects CLI writes to a persistent private `/tmp` root.
`sandbox/bind/dotnet.rs` aliases only selected NuGet mounts into that reserved CLI
home after private overlays, retaining their modes. NuGet also uses `DOTNET_CLI_HOME`
for configuration, plugins and caches. Alias sources overlapping private state
reject launch; they must never reveal the host originals behind a private overlay.

Android presets share `~/.android` and `~/.gradle` through `cache`, including directory
creation on first launch. Do not add a private overlay for Android identity: shared-network
ADB clients can restart the same server, which must retain the host's device keys.
The writable Gradle root includes host initialization scripts, so `android-dev` declares
host-control access. `android-debug` additionally mounts and forwards `ADB_VENDOR_KEYS`.

SSH presets expose files/sockets but do not override OpenSSH selection. Explicit
`IdentityAgent` wins over `SSH_AUTH_SOCK`; selected sockets must be mounted as well
as forwarded. See [SSH agents](../docs/src/sandbox/sandbox-presets.md#ssh-agents).

Warning metadata describes access rather than gating permission. Explanatory text
does not change the declared severity. Generated tmux and daemon-config capabilities
force host-control severity. `PresetWarnings` resolves
maximum severity through dependencies and template snapshots, including the implicit
global preset. Locked rows retain warnings; editing metadata cannot downgrade root
capabilities. Missing references remain a separate invalid state.

Storage belongs to [configuration stores](daemon-config-stores.md); user configuration
to [Sandbox presets](../docs/src/sandbox/sandbox-presets.md).
