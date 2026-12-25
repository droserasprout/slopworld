# Daemon replacement boundary

Tmux panes outlive the daemon. `slopd.service` owns the daemon process, and `tmux/server.rs`
starts tmux as a separate service. Their lifetimes must stay independent. Live identity and
activity travel across a replacement in tmux metadata, with files as a fallback where they
apply.

What each kind of session recovers is in [session state](daemon-session-state.md), [host
tabs](daemon-host-terminals.md) and [workers](daemon-workers.md). Install and restart policy
is in [build boundaries](build-commands.md).

## Starting a pane

A new run creates a silent placeholder pane, attaches capture and then replaces the
placeholder with the real command. Starting the command first would lose its early output.

A daemon that dies in between leaves the placeholder. Every reconciliation removes panes
that have no reader and whose start command still carries the placeholder mark
(`tmux::PLACEHOLDER_ARGV`), before autostart and adoption. The next daemon then restarts the
agent, or fails the worker's task, instead of adopting a pane that runs nothing.

Shutdown signals are registered before the startup sessions start, so a stop during startup
cannot end a start halfway.

## Adopting a pane

Adoption seeds the emulator from the surviving pane: history, modes and title. It then asks
the application to repaint. The repaint is a separate stage, and it is not the redraw that
follows an accepted size.

An application may set a mode only once; ncurses, for example, hides the cursor once. These
are therefore seeded from tmux and not left to the repaint: mouse tracking and report
encoding, cursor visibility and shape, the scroll region, and origin, autowrap and insert
mode.

Two gaps are known: blinking set by `?12` with the default cursor shape, and the cursor
saved by DECSC.
