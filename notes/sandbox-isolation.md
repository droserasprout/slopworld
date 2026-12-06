# Sandbox boundaries

Threat model: agents are trusted tools that can make mistakes or follow a bad prompt. The
sandbox keeps them inside their project and away from secrets, other projects and daemon
authority. It does not try to stop an agent that deliberately engineers an escape through
race windows or the operator's own UI actions (Git tab mutations, mount sources it can
rewrite); run such agents in a VM.

Within `slopd/src/`, `sandbox/bind/` builds mounts, `sandbox/paths.rs` guards paths,
and `sandbox/state/` owns private storage. `application/stored_state.rs` coordinates
read-only inventory and trash deletion. Deletion holds an owned session lifecycle
guard (through requester cancellation) only to recheck the requester's credential and
rename entries into `<data>/sessions/.deleting/`. Recursive removal runs afterwards,
survives the requester, and makes read-only directories (Go module caches) writable
before retrying. Startup clears crash leftovers there on an unjoined thread, so
shutdown never waits for it. Inventory, identities and restore ignore `.deleting`; a
tree that cannot be removed shows only in the DELETE error and the log.
Reset/restore and runtime expiration cleanup use the same boundary. Session owns live
reconciliation.
[Presets](daemon-presets.md) select access; [grants](agent-grants.md) separately select
API authority. Every non-host launch receives self-scoped daemon credentials after
preset environment values, so presets cannot override that injected authority.
Minting a launch credential revokes the name's earlier one, so a start must first see the
session absent from a running tmux server: a failed listing (tmux missing or broken)
refuses the start. Failed-start cleanup kills only the tmux session it created, by its
`$id`, never a session that merely shares the name.
Network policy still controls reachability; disconnected ordinary agents may launch.
User guidance belongs to the [security model](../docs/src/sandbox/security.md).

Bubblewrap retains the daemon's numeric UID/GID so passwd-based home lookups match
mounted user files. Host root stays unmapped for non-root daemons. System SSH includes
still need private copies for OpenSSH ownership checks.

Missing ordinary bind sources, including paths below dangling symlinks, are omitted.
Protected paths and other unresolved aliases fail closed. Invalid project roots or selected
presets stop launch rather than changing the workspace. Expanded preset paths must
be absolute because validation and Bubblewrap use different working directories.
Private overlays hide earlier host binds; aliases to protected originals reject launch.
Restore the PID namespace's `/proc` after overlays. Preserve mount precedence:
preset read-only, read-write, devices, then read-only paths under a writable one (the
narrower definition wins); then project mounts, persistent `/tmp`,
capabilities, private/shared files, and the private-network resolver. Image imports
mount last and read-only; see [clipboard](daemon-clipboard.md). bwrap follows links
when it mounts, so an agent-writable source can be redirected: a read-only path under
a writable one is reapplied only while nothing below the writable ancestor is a link
(a planted `plugins -> ../.ssh` leaves it under the writable bind), and managed cache
destinations cannot nest. The link check runs at plan time, so a concurrent agent
with write access can still race it.
Persistent `/tmp` reapplies preset descendant binds before capabilities and private
overlays so host display and agent sockets remain reachable.
At each launch, `desktop.rs` refreshes desktop variables from the systemd user
manager. Preset validation, every preset path (binds, caches, private roots, seed,
skip and shared entries), and forwarded variables share that snapshot, so a private
overlay names the directory its covering bind exposes. Explicit `setenv` values win.
The launch coordinator resolves and validates presets once, then shares the selection
with resource preparation and bind planning.
This avoids retaining a pre-login daemon environment without requiring graphical login
for headless startup.
Existing processes and mount namespaces require an agent restart to gain desktop access.
The reserved .NET CLI home receives aliases of selected NuGet mounts after its
private overlay; sources overlapping private preset roots are rejected.

Private state follows opaque identity, not names. `storage_id.rs` owns the format;
`session/identity.rs` allocates under the session boundary, accounting for live/saved
references and retained state. Unreadable trash metadata cannot free an identity.
Rename/restore preserve identity. Stop retains state; reset/delete move it to trash;
temporary errands clean it up. Persistent `/tmp` shares that lifetime.

Private roots must not nest, even across presets. Use one root with seed entries.
A missing private source still gets an empty copy at first launch (`network.rs`).
Skipping it let writes land in a shared cached parent (`~/.claude`), and the copy
made once the host path appeared hid them: Claude lost its resume history.
Read-write binds skip missing sources; `sandbox/claude.rs` creates `~/.claude.json`
at launch (not preview), or Claude Code asks for its setup again every launch.
Validation and exclusions share resolved paths. Seeding and trash measurement must
not follow symlinks. Shared-file mounts allow in-place writes but block unlinking;
recursive removal can damage private siblings before failing on a shared credential.
Restart does not reseed an existing copy; repair or reset is required.

Command strings use POSIX word parsing without expansion. Network/DNS and optional
process-tree limits apply at launch; requested limits must be enforced or launch fails.
Agent launches have no general seccomp policy or disk quota. Host inspection uses
the separate [Git boundary](daemon-git.md). Private networking exposes only the daemon
port for an IPv4 loopback/unspecified listener, not arbitrary host loopback services.

The debug preset deliberately exposes host control. Read-only credentials still grant
full credential authority. Its opt-in `daemon_config` mounts existing config/endpoint
files, never parent catalogs, and is withheld from workers. Its `tmux` capability binds
only slopd's socket file into a fresh 0700 `/tmp/tmux-<uid>`; the user's other tmux
servers in that host directory stay hidden.

Secrets never enter launch argv: tmux shows it as `pane_start_command` and
`/proc/PID/cmdline` is world-readable. Argv sets only fixed variables (HOME, the
SlopWorld identity, TERM). Passthroughs (`GH_TOKEN`, `PGPASSWORD`...), preset
literals, the agent shell and the agent token go, in precedence order, into a 0600
`launch-args` file in the private state dir, written just before tmux launches. A
`/bin/sh` launcher between pasta (which closes inherited descriptors) and bwrap opens
it on fd 3 and deletes it; bwrap reads `--args 3`. Exit and stop cleanup remove an
unconsumed file. The saved plan lists the variables with redacted values. bwrap's PID
namespace and fresh `/proc` hide host cmdlines from the guest.

Inspection compares the saved executable with an observable pane process tree; it
does not verify every launch-plan field. Without usable evidence, comparison is
unavailable. Serialized plans remain redacted and survive exit/restart. Cache/checkouts
belong to [worktrees](daemon-worktrees.md).
