# Terminal capture

`session/capture/` owns readers, frames, history, input and exit handling. `emu/` mirrors
the terminal, and `tmux/` owns the transport ([tmux boundary](daemon-tmux.md)). All of this
work belongs to one run: a stop, reset or replacement keeps stale results from being
published.

Seeding and repainting an adopted pane is in [redeploy](daemon-redeploy.md), activity is in
[session state](daemon-session-state.md), and the client's side of history is in [terminal
history](ui-terminal-history.md).

## Attaching a reader

A reader subscribes first and then captures through its own control client
(`Tmux::subscribe`). Tmux orders that reply among the `%output` records. A capture made any
other way has no such cut point, and would lose or repeat what was printed in between.

Teardown must cancel the reader and reap its child; dropping a task handle only detaches it.
A caller that fails to attach cleans up under the lifecycle and terminal guards it already
holds. If the caller is cancelled, cleanup passes to the runtime, which takes those guards
again only after the child is reaped. A successful attachment stays live after its requester
goes.

## Exit

A reader that disconnects does not prove that the process ended.

- A failed status query cannot declare an exit. A missing pane needs a checked session
  listing.
- A confirmed exit records its evidence before the pane is removed. If that write fails, the
  dead pane stays for inspection.
- Failed inspections and attachments are retried on the maintenance clock, independent of
  configuration reconciliation.
- Every pane, host shells included, keeps `remain-on-exit` until its reader has recorded the
  exit. Without it tmux destroys the session at once, the status is lost, and a shell that
  the user closed looks like one that vanished.

## Publishing frames

Screens may be coalesced; bytes and history replies must stay complete. Titles and newly
latched bells are published even when the text did not change, and a scroll snapshot cannot
consume a bell. After a watched viewport is cleared, the draw waits for a short quiet time,
capped so that continuous output cannot freeze the pane.

Tmux answers terminal queries, so the mirror must not send a second reply to the shell.

## History

The VT grid keeps only a short live history as full-width cells. Older primary rows move to
`emu/history.rs` as text and style runs, so a session's memory follows its text and not its
width times its scrollback.

History replies carry `scrolled` (`emu::Scrolled`) from the same emulator state as their
rows. A clear or a change of screen mode invalidates history.

A resize has three limits:

- Rows are pulled down only from the grid. A stored row never returns to the screen.
- A logical line that crosses from the store into the grid rewraps in two parts.
- The primary grid's limit cannot be lifted while the alternate screen is active.

## Cell widths

The private tmux server and the emulator must agree on the width of every emoji. Both give
tmux's text-default emoji bases two cells. The client must not fit sprites to hide a
disagreement. `pinned_emoji_widths_match_tmux` checks the pinned emoji-test corpus against
an isolated tmux. An unqualified sequence implies neither a width nor a monochrome
presentation.

## Input

- Literal keys and pastes keep control bytes. The exception is the paste markers in the text
  of a bracketed paste. The daemon removes them, or copied text could end the paste and run
  in a shell.
- Keep bracketed paste as the application negotiated it. Never guess from the command's
  name.
- Shift+Enter uses tmux's negotiated key mode when there is one. In legacy mode a foreground
  shell receives Enter, while other applications get the CSI-u form for multiline input.
  Negotiation alone is not enough, because a sandboxed agent cannot probe the host's tmux.

## Size

A shared terminal takes its size from the connection whose input reached it last
(`session/size_owner.rs`), so viewing never resizes. A client sends its size again after
input when the frame differs.

An accepted resize is published at once, without waiting for output, and the mirror is sized
outside the live lock. Renders and scrolls skip while `sizing` is set, so no frame pairs the
new dimensions with old rows. A resize of a stopped mirror must not activate the session.

## Trap: the terminal boundary deadlocks on a nested read

The per-name terminal boundary is a fair `tokio::sync::RwLock`. A second read in the same
task queues behind a pending writer (stop, exit or rename), and that writer waits for the
first read. Root input, resize, subscription and scroll therefore take a `TerminalReadGuard`
(`session/boundary.rs`) and run inside `guard.scope(...)`. A nested reader on the same name
checks `terminal_read_held` and reuses the held read.

## Required tmux version

Packages require tmux 3.7. Version 3.6 introduced `codepoint-widths`, but our skin-tone
override uses the range syntax of 3.7, and pane recovery reads `bracket_paste_flag`, also
from 3.7. Debian 13 ships 3.5a, so it does not qualify even though release binaries are
compiled there. CI and the sidecar use the same Debian forky tmux.
