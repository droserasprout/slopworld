# Tmux boundary

`tmux/server.rs` owns server startup/readiness; `tmux/mod.rs` owns pane/session
transport and target construction. `tmux/titles.rs` owns application title hooks
and their recovery format. [Daemon replacement](daemon-redeploy.md)
keeps server lifetime separate from the daemon.

Terminal input must stay data at the tmux boundary: `--` does not disable tmux's
command-separator parsing. Literal keys travel through a buffer loaded from stdin,
without bracketed-paste markers; named-key batches reject trailing semicolons before
dispatch. Byte input uses hexadecimal arguments. Application paste alone requests
bracketed-paste wrapping according to the pane's current mode.

The private server permits application window titles (`allow-rename`). Server hooks
retain the latest title source in a window option, so recovery chooses between
`ESC k` window names and OSC pane titles in update order even while the daemon is
absent. Automatic window renames do not replace that source. Hook installation
preserves existing markers; unmarked panes use the automatic-renaming fallback
until their next title update. Managed windows have one pane.

Every name target is exact (`session_target`, `window_target`, `pane_target`). A bare
name falls back to a unique prefix or pattern once the exact session is gone, so a
vanished `claude` would resolve to `claude-2`. Option and hook commands are pane-typed:
a bare name is first a window in tmux's current session, whose names panes can set
(`ESC k`). So session commands use `=name`, window, option and hook commands `=name:`,
and pane commands `=name:.0`. `=` does not disable `$N` ids; `check_name` rejects
leading target sigils, patterns and a trailing `;`. Saved host tabs named before that
check (`~proj-zsh`) are renamed at startup, before the first reconcile, to their
`name_slug` form, and their surviving session moves along (`HostRecords::migrate_legacy_names`).
Created-session cleanup uses the
`$N` id itself. Clients pass `-u`: without a UTF-8 locale (the sidecar), tmux would
replace non-ASCII output with `_` and break length-framed metadata.

Stop, retirement and deletion guards list sessions strictly, but a stopped server or
a missing tmux binary runs nothing (`list_running`); only a tmux that runs but cannot
report blocks them. Surviving panes
without a live row still reserve their names for workers and errands.
