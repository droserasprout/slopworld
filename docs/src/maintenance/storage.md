# Storage and caches

**Settings > Storage** shows what SlopWorld keeps on the daemon's machine and lets you
delete what you no longer need.

- **Private state** is what a CLI saves for one agent: its history, configuration and copies
  of some files. It stays when the agent restarts. When you reset or remove the agent, it
  goes to the trash, and you can [restore
  it](backup-and-recovery.md#agent-private-state-recovery) from there.
- **Profiles** hold CLI settings and logins that agents share. See [Agent
  configuration](../sandbox/sandbox-presets.md#agent-configuration).
- **Caches** hold build files that a project's checkouts share. Removing a cache from a
  project keeps its files. See [Shared cache
  mounts](../workspace/project-mounts.md#shared-cache-mounts).

Your projects and worktrees are not part of this, so nothing you delete here touches your
code. [Backup contents](backup-and-recovery.md#backup-contents) lists where everything is.
