# Sandbox boundaries

**Threat model.** Agents are trusted tools that can make mistakes or follow a bad prompt.
The sandbox keeps them away from secrets, other projects and daemon authority. The rest of
the host stays visible and writable, so that toolchains, devices and local services work.
The sandbox does not try to stop an agent that deliberately engineers an escape through race
windows or through the operator's own actions, such as Git in the Code screen or mount
sources the agent can rewrite. Run such agents in a VM. The [security
model](../docs/src/sandbox/security.md) says this to users.

Within `slopd/src/`, `sandbox/bind/` builds the mounts (`access.rs` resolves the hide,
read-only and writable rules), `sandbox/paths.rs` guards paths, `sandbox/state/` owns
private storage and `profiles.rs` owns shared app profiles. [Presets](daemon-presets.md)
select what an agent may access, and [permissions](agent-grants.md) separately decide what
it may ask of the API.

## Order of mounts

Bubblewrap applies mounts in order, so later ones win:

1. `/`, writable, then a fresh `/proc`, `/dev` and `/tmp`.
2. Rules from presets (`hide`, `ro`, `rw`, `dev`), plus hides for the checkouts, worktree
   roots, registered worktrees and Git directories of other projects.
3. Project mounts: the primary checkout, Git metadata, remaps and the project's own hides.
4. The persistent `/tmp`, then again the rules and project mounts below it, so that display
   and agent sockets stay reachable.
5. `protected_paths`, hidden without exception: the config root and the whole data root. A
   new store under `<data>` needs no entry.
6. Capabilities, which deliberately reveal daemon files to a preset that asks, then private
   and shared binds, the private-network resolver, image imports and a fresh `/proc`.

**Rules** resolve to real paths, so a rule on a symlink applies to its target. A missing
path is dropped. Rules sort by depth, so the narrowest lands last. For one path the later
preset wins: global, then the app's, then the session's. Resolution happens when the launch
is planned, so a concurrent agent with write access can still race a symlink swap.

- A hidden directory becomes a 0700 tmpfs. A hidden file becomes the session's `empty` file,
  because `/dev/null` fails on a nodev bind.
- The agent's own Git directory is never hidden. Projects can share a repository, and a
  primary checkout has no metadata mount that would restore it.
- A preset path may name an ancestor of a protected path, such as `~/.config`, since
  protection comes later. An equal or deeper path is refused. Project mount sources go
  through the same strict check.
- Protected paths inside a hidden directory are left out, so no placeholder reveals their
  names.
- Managed cache destinations cannot nest.

**`/sys/fs/cgroup` stays read-only.** Binding `/` brings in the host's cgroup2 mount, whose
user tree belongs to the agent's UID, and the cgroup namespace does not stop writes such as
`cgroup.kill`. The read-only bind comes right after the root and again after every overlay,
so a preset that binds `/sys` cannot undo it.

**The UID stays the daemon's,** so that lookups through passwd match the mounted files. Host
root is not mapped for a daemon that is not root. OpenSSH therefore needs private copies of
the system's SSH includes for its ownership checks.

## Trap: binds on single files

When the host renames over a file or unlinks it, every sandbox loses the mount on that file.
When the *source* of a bind is replaced, the sandbox keeps the old inode. Never bind a file
that the daemon generates onto a file that a host service rewrites.

- The generated resolver therefore gets a tmpfs over a directory that the resolver owns,
  such as `/run/systemd/resolve`. A target directly in `/etc` cannot be covered and keeps
  the file bind.
- Files in `$HOME`, profile and shared files and the debug config cannot be covered by a
  parent directory. `sandbox/pins.rs` records the inodes of each such bind at launch, and
  `sandbox inspect` lists changed ones as `lapsed`.
- The host's own resolver is not pinned. Its service rewrites it on every network change,
  and the detached mount shows the same file.

## Launch

The launch coordinator resolves and validates presets once and shares the result with
resource preparation and bind planning. An invalid project root or preset stops the launch
and never changes the workspace. Expanded preset paths must be absolute and free of
wildcards, because validation and Bubblewrap use different working directories.

`desktop.rs` reads the desktop variables from the systemd user manager at each launch, so a
daemon started before login is not stuck with an old environment, and a headless start needs
no login. Presets and inherited variables share that snapshot. An explicit `setenv` wins. A
running agent needs a restart to gain desktop access.

**Credentials.** Every launch except a host shell gets credentials for its own session after
the preset's environment, so a preset cannot override them. Minting one revokes the name's
earlier credential. A start must therefore first see that the session is absent from a
running tmux server, and a failed listing refuses the start. Cleanup of a failed start kills
only the tmux session it created, by its `$id`. Network policy still decides whether the
agent can reach the daemon.

**Secrets never enter the launch arguments.** Tmux shows them and `/proc/PID/cmdline` is
world-readable. Passthroughs, preset literals, the agent's shell and its token go into a
0600 `launch-args` file in the private state directory. A `/bin/sh` launcher between pasta
(which closes inherited descriptors) and Bubblewrap opens the file on descriptor 3 and
deletes it. Exit and stop remove a file that was never read. The saved plan lists the
variables with redacted values.

**Missing commands.** A start is refused when Bubblewrap could not find the command
(`plan/command.rs`). The check searches the launch's own `PATH` at host paths. Relative
entries resolve through the planned mounts, and one that cannot be mapped with confidence is
left to the sandbox. An absolute path that the mounts hide still passes the check and may
fail in the pane.

**Limits.** Command strings use POSIX word parsing without expansion. A limit that was
requested must be enforced, or the launch fails. Agents have no general seccomp policy or
disk quota; the [Git boundary](daemon-git.md) is a separate mechanism for the daemon's own
children. Private networking exposes only the daemon's port, when it listens on IPv4
loopback or all addresses, and no other loopback service of the host.

## Private state

Private state follows an opaque identity and not a name. `storage_id.rs` owns the format,
and `session/identity.rs` allocates under the session boundary, taking live and saved
references and retained state into account. Unreadable trash metadata never frees an
identity.

Renaming and restoring keep the identity. Stopping keeps the state. Resetting and deleting
move it to the trash. Temporary errands clean it up. The persistent `/tmp` has the same
lifetime.

- Private roots must not nest, even across presets. Use one root with seed entries. An
  overlay hides earlier host binds, and an alias to a protected original rejects the launch.
- A missing private source still gets an empty copy at the first launch (`network.rs`).
  Otherwise writes would land in a shared parent such as `~/.claude`, and the private copy
  made later would hide them.
- A profile's file needs a mount point on the host. Bubblewrap would create an empty file
  there, which the host's CLI reads as a corrupt `~/.claude.json`, so `profiles.rs` creates
  a valid one first.
- A read-write bind with a missing source is skipped.
- Seeding and measuring the trash must not follow symlinks. A restart does not seed an
  existing copy again; that needs a repair or a reset.
- A shared file can be written in place but not unlinked. A recursive removal can therefore
  damage private siblings before it fails on the shared file.
- Profile memory is kept per persistent project ID, and the allocator reserves IDs that
  still have some. Claude's `shared-memory` feature needs such a project, so host and
  temporary launches leave it out.

**Deleting state.** `application/stored_state.rs` coordinates the inventory and deletion.
Under an owned lifecycle guard it only rechecks the credential and renames the entries into
`<data>/sessions/.deleting/`. The recursive removal runs afterward, survives its requester
and makes read-only directories writable first. Startup clears leftovers on a thread that
shutdown does not wait for. Inventory, identities and restore ignore `.deleting`, so a tree
that cannot be removed shows only in the DELETE error and the log.

## Host control

A custom preset can deliberately expose control of the host; no supplied one does. A
read-only credential still grants its full authority. The `daemon_config` option mounts
existing config and endpoint files, never their parent catalogs. The `tmux` option binds only slopd's socket into a fresh
`/tmp/tmux-<uid>`, so the user's other tmux servers stay hidden. `assemble_plan` withholds
both from workers in one place, whatever a switch, preset or template asks.

## Inspection

Inspection compares the saved executable with the pane's process tree and does not verify
the rest of the launch plan. Without usable evidence it says that the comparison is
unavailable. Saved plans are redacted and survive exit and restart. Caches and checkouts
belong to [worktrees](daemon-worktrees.md).
