# Host terminal tabs

Saved host shells are restartable sidebar tabs, separate from sandboxed agents and
[temporary errands](daemon-library.md). Their records retain identity, project, last
observed directory, and autostart policy. They have no private sandbox
state; exit evidence goes to the daemon journal.

`application/host_records.rs` owns registration and path edits through shared
configuration transactions. `session/host_metadata.rs` polls live directories and
foreground processes. Inspect tmux outside the session boundary, then recheck run
identity before applying observations. Failed saves leave accepted records unchanged;
later observations retry even if the live path already matches. Polled paths save at
most once per `HOST_PATH_SAVE_INTERVAL` per shell (each save is a full configuration
commit); live state and tmux follow every `cd`, and the record trails by up to that
interval. Launch and adoption save at once. Because the record can be stale, a
running shell's live path wins wherever both exist: worktree attachment checks use it,
and catalog resyncs on unrelated commits keep it (the record only places a stopped
shell). A `cd` still inside the window is lost if tmux dies before the next poll.

Tmux metadata recovers surviving shells after daemon replacement. Session views
group host shells under configured projects. A surviving pane can retain a
temporary project name and its working directory in tmux metadata after restart.
Without a pane, saved configuration restores either an autostarted shell or a
stopped tab. Renames retain identity, and loading never allocates replacement IDs.
The last observed directory supplies the next launch path.

See [configuration](daemon-config-stores.md), [lifecycle](daemon-session-lifecycle.md),
and sidebar titles (`web/src/sidebar/tree/`). User actions belong to
[Host shells](../docs/src/terminals/host-shells.md).
