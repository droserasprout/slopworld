# Host terminal tabs

A saved host shell is a restartable sidebar tab. It is separate from sandboxed agents and
from [temporary errands](daemon-library.md). It has no private sandbox state, and its exit
evidence goes to the daemon journal. Users read [Host
shells](../docs/src/terminals/host-shells.md).

`application/host_records.rs` owns saved records, and `session/host_metadata.rs` observes
the live directory and process. The sidebar owns the titles (`web/src/sidebar/tree/`).

## The working directory

Each save of a path is a full configuration commit, so polled paths are saved rarely
(`HOST_PATH_SAVE_INTERVAL`), while live state and tmux follow every `cd`. The record can
therefore be stale. Wherever both exist, a running shell's live path wins: worktree
attachment checks use it, and catalog resyncs keep it. The record only places a stopped
shell, and supplies the directory for its next launch.

## After a daemon restart

Tmux metadata recovers a surviving shell. Without a pane, the saved record becomes an
autostarted shell or a stopped tab. Renames keep identity, and loading never allocates a new
ID. See [lifecycle](daemon-session-lifecycle.md).
