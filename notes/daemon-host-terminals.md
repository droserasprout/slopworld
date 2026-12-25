# Host terminal tabs

A saved host shell is a restartable sidebar tab. It is separate from sandboxed agents and
from [temporary errands](daemon-library.md). Its record keeps identity, project, last
observed directory and autostart policy. It has no private sandbox state, and its exit
evidence goes to the daemon journal. Users read [Host
shells](../docs/src/terminals/host-shells.md).

`application/host_records.rs` owns registration and path edits, through the shared
[configuration transactions](daemon-config-stores.md). The sidebar owns the titles
(`web/src/sidebar/tree/`).

## The working directory

`session/host_metadata.rs` polls each shell's directory and foreground process. It inspects
tmux outside the session boundary and rechecks the run before applying what it saw.

Each save of a path is a full configuration commit, so a polled path is saved at most once
per `HOST_PATH_SAVE_INTERVAL` per shell. Live state and tmux follow every `cd`. Launch and
adoption save at once. A failed save leaves the record unchanged, and a later observation
retries it even when the live path already matches.

The record can therefore be stale. Wherever both exist, a running shell's live path wins:
worktree attachment checks use it, and catalog resyncs keep it. The record only places a
stopped shell, and supplies the directory for its next launch. A `cd` still inside the
interval is lost if tmux dies before the next poll.

## After a daemon restart

Tmux metadata recovers a surviving shell, including a temporary project name and its
directory. Without a pane, the saved record becomes an autostarted shell or a stopped tab.
Renames keep identity, and loading never allocates a new ID. See
[lifecycle](daemon-session-lifecycle.md).
