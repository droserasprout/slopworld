# Daemon replacement boundary

Tmux panes and clients survive daemon-only replacement. `slopd.service` owns the
simple daemon process; `tmux/server.rs` owns startup of the separate forking tmux
service. Their lifetimes must remain independent.

[Session state](daemon-session-state.md) owns reader recovery and emulator seeding;
[host tabs](daemon-host-terminals.md) own saved-tab recovery; [workers](daemon-workers.md)
own worker adoption. Tmux metadata carries live identity/activity across replacement,
with disk fallback when applicable. Capture seeding and an application's subsequent
redraw are distinct recovery stages.

Target-name collision rules belong to [tmux](daemon-tmux.md), and restart/install
policy to [build commands](build-commands.md).

New runs create a silent placeholder, attach capture, then replace it with the real
command. Starting the command before attachment loses early output. A daemon that dies
mid-start leaves the placeholder; every reconciliation removes readerless panes whose
start command still carries the placeholder mark (`tmux::PLACEHOLDER_ARGV`) before
autostart and adoption, so the next daemon restarts the agent or fails the worker's task
instead of adopting a pane that runs nothing. Shutdown signals are registered before
startup sessions start, so a stop during startup cannot end a start halfway. Adoption instead
seeds from the surviving pane's capture, including history, modes, and title, then
requests a repaint. These are separate from the accepted-size redraw restoration.
Mouse tracking and report encoding, cursor visibility and shape, the scroll region,
origin, autowrap and insert mode are seeded from tmux even when the application does
not repeat its mode settings during repaint (ncurses hides the cursor only once).
Known gaps: blink set by `?12` with the default cursor shape, and the DECSC saved cursor.
