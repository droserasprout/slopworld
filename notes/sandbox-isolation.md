# Sandbox boundaries

Threat model: agents are trusted tools that can make mistakes or follow a bad prompt. The
sandbox keeps them away from secrets, other projects and daemon authority; the rest of
the host stays visible and writable so toolchains, devices and local services work. It does not try to stop an agent that deliberately engineers an escape through
race windows or the operator's own UI actions (Code screen Git mutations, mount sources it can
rewrite); run such agents in a VM.

Within `slopd/src/`, `sandbox/bind/` builds mounts (`access.rs` resolves hide,
read-only and writable rules), `sandbox/paths.rs` guards paths,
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

Launch binds `/` writable, then a fresh `/proc`, `/dev` and `/tmp`. Preset `hide`,
`ro`, `rw` and `dev` paths become rules resolved to real paths (a rule on a
symlink applies to its target), and other projects' checkouts and worktree roots
become hides, together with other projects' registered worktree checkouts and Git
directories from the worktree store (an added existing checkout lives anywhere).
The agent's own Git directory (its worktree's repository, or the nearest real
`.git` directory above a primary checkout) is never hidden: projects can share one
repository, and a primary checkout has no metadata mount to restore it. Missing
paths are dropped. Rules
sort by depth so the narrowest lands last; for one path the later preset wins
(global and its `hide-*` lists, then the app's, then the session's). A hidden
directory gets a 0700 tmpfs, a hidden file the session's `empty` file: `/dev/null`
fails with EACCES because the root bind is nodev. Resolution runs at plan time, so a
concurrent agent with write access can still race a symlink swap.
Then project mounts (primary checkout, Git metadata, remaps, project hides), then
persistent `/tmp` (reapplying rules and project mounts below it), then the
`protected_paths` list hidden unconditionally (the config root and the whole data
root, so a new store under `<data>` needs no entry), pruned of paths inside a hidden
directory so no placeholder names them. Preset paths may name an ancestor of a
protected path in place (`~/.config`), since protection comes after; equal or
descendant paths, and project mount sources, still use the strict `refused` guard.
After protection come capabilities (which deliberately reveal daemon files for the
debug preset), private and shared binds, the private-network resolver, image
imports and a fresh `/proc`. Managed cache destinations cannot nest.

Dentry rule: a mount on a single host file is detached in every sandbox when the host
renames over (or unlinks) that file, and a bind whose source is renamed over keeps the
old inode. So never bind a daemon-generated file onto a file a host service rewrites:
the generated resolver gets a tmpfs over a resolver-owned directory
(`/run/systemd/resolve`, `/run/NetworkManager`, `/run/resolvconf`) first; a target
directly in `/etc` cannot be covered and keeps the file bind. `$HOME` file rules,
profile and shared files and the debug config binds cannot use a parent directory, so
`sandbox/pins.rs` records each file bind's source and host mount-point inode at
launch and `sandbox inspect` lists changed ones as `lapsed` (SW-468 D7 b). The host's own resolver
(a host-mode self-bind in a resolver-owned directory) is not pinned: its service rewrites it
on every network change and the detached mount shows the same file.

Invalid project roots or selected presets stop launch rather than changing the
workspace. Expanded preset paths must be absolute and literal (no wildcards), because
validation and Bubblewrap use different working directories.
Private overlays hide earlier host binds; aliases to protected originals reject launch.
Persistent `/tmp` reapplies rules below it before capabilities and private overlays so
host display and agent sockets remain reachable.
At each launch, `desktop.rs` refreshes desktop variables from the systemd user
manager. Preset validation, every preset path (binds, caches, private roots, seed,
skip and shared entries), and inherited variables share that snapshot, so a private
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

`profiles.rs` owns shared app memory. Its project mounts use persistent project IDs,
and the workspace identity allocator reserves IDs with retained profile memory.
Claude's `shared-memory` feature requires a project mount, so host and temporary
launches omit it and use the CLI's default memory location.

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
files, never parent catalogs. Its `tmux` capability binds only slopd's socket file into
a fresh 0700 `/tmp/tmux-<uid>`; the user's other tmux servers in that host directory
stay hidden. Both are host control: `assemble_plan` withholds them from workers in one
gate, whatever preset (switch, inheritance, template) asks.

`--bind / /` brings the host's cgroup2 mount, whose delegated user tree is owned by
the agent's UID; the cgroup namespace does not stop writes to other cgroups' control
files (`cgroup.kill`). `/sys/fs/cgroup` is re-bound read-only right after the skeleton
root and again after every overlay, so a preset binding `/sys` cannot undo it.

Secrets never enter launch argv: tmux shows it as `pane_start_command` and
`/proc/PID/cmdline` is world-readable. Argv sets only fixed variables (HOME, the
SlopWorld identity, TERM). Passthroughs (`GH_TOKEN`, `PGPASSWORD`...), preset
literals, the agent shell and the agent token go, in precedence order, into a 0600
`launch-args` file in the private state dir, written just before tmux launches. A
`/bin/sh` launcher between pasta (which closes inherited descriptors) and bwrap opens
it on fd 3 and deletes it; bwrap reads `--args 3`. Exit and stop cleanup remove an
unconsumed file. The saved plan lists the variables with redacted values. bwrap's PID
namespace and fresh `/proc` hide host cmdlines from the guest.

Start refuses a command bwrap could not find (`plan/command.rs`): it searches the
launch's own `PATH` (the descriptor's last `PATH`, else execvp's default) at host
paths. Relative and empty entries resolve from the guest working directory using
the planned mounts. If a relative candidate cannot be mapped confidently, execvp
handles it inside the sandbox. Absolute paths still use host checks, so an
absolute host path hidden by the mounts may fail in the pane.

Inspection compares the saved executable with an observable pane process tree; it
does not verify every launch-plan field. Without usable evidence, comparison is
unavailable. Serialized plans remain redacted and survive exit/restart. Cache/checkouts
belong to [worktrees](daemon-worktrees.md).
