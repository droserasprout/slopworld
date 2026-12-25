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
(`Tmux::subscribe`). Tmux orders that reply among the `%output` records. Output before it is
in the snapshot, and only later output is replayed. A capture made any other way has no such
cut point, and would lose or repeat what was printed in between. Recovery asks
alternate-screen applications to repaint, as adoption and rename do.

Teardown must cancel the reader and reap its child; dropping a task handle only detaches it.
A caller that fails to attach cleans up under the lifecycle and terminal guards it already
holds. If the caller is cancelled, cleanup passes to the runtime, which waits for the
handshake to fail and the child to be reaped, then takes those guards again and rechecks the
reader token. A successful attachment stays live after its requester goes.

## Exit

A reader that disconnects does not prove that the process ended.

- A failed status query cannot declare an exit. A missing pane needs a checked session
  listing, and a pane that tmux no longer lists by its exact name is gone, even when
  `name-2` exists.
- A confirmed exit records its evidence before the pane is removed, from the last frame if
  necessary. If that write fails, the dead pane stays for inspection.
- Failed inspections and attachments schedule bounded retries on the maintenance clock,
  independent of configuration reconciliation. Recheck the pending identity under the
  session boundary; a reset or a success ends the retries.
- Every pane, host shells included, keeps `remain-on-exit` until its reader has recorded the
  exit. Without it tmux destroys the session at once, the status is lost, and a shell that
  the user closed looks like one that vanished.

## Publishing frames

Screens may be coalesced; bytes and history replies must stay complete. Scheduling consumes
the dirty state, and rendering carries out the selected action. Titles and newly latched
bells are published even when the text did not change. A scroll snapshot cannot consume a
bell.

Before a due draw, the reader takes a bounded batch of queued pane events, including lines
buffered in the current chunk, and rechecks the deadline. After a watched viewport is
cleared, the draw waits for one display frame without output. That wait is capped from the
first clear (`REDRAW_LIMIT`), so continuous output cannot freeze the pane.

Tmux answers terminal queries, so the mirror must not send a second reply to the shell.

## History

The VT grid keeps only `LIVE_HISTORY` rows as full-width cells. Older primary rows move to
`emu/history.rs` as text and style runs, and are wrapped to the current width when read. A
session's memory therefore follows its text and not its width times its scrollback.

History replies carry `scrolled` (`emu::Scrolled`) from the same emulator state as their
rows. The parser takes output in chunks small enough that each chunk's scrolling can be
measured. A clear or a change of screen mode invalidates history.

A resize keeps the grid's history in place, so a taller or wider screen pulls rows down as
tmux does. Narrowing lifts the grid's limit for the reflow and then spills the excess. This
has three limits:

- Rows are pulled down only from the grid. A stored row never returns to the screen.
- A logical line that crosses from the store into the grid rewraps in two parts.
- The primary grid's limit cannot be lifted while the alternate screen is active.

## Cell widths

The private tmux server and the emulator must agree on the width of every emoji. Both give
tmux's text-default emoji bases two cells, and the mirror applies that before modifiers and
selectors arrive. A ZWJ continuation keeps the width of its base, and a following VS16 can
widen it. The client must not fit sprites to hide a disagreement.
`pinned_emoji_widths_match_tmux` checks the pinned emoji-test corpus against an isolated
tmux. An unqualified sequence implies neither a width nor a monochrome presentation.

The mirror bounds how many combining scalars a cell keeps. Discarded ones still advance
cluster parsing, so the text after an oversized cluster keeps its columns. Rows emit tabs as
spaces, because the grid has already resolved the tab stops.

New panes set `LESSUTFCHARDEF` so that `less` keeps modifiers, joiners and selectors.
Overrides and existing panes keep their launch settings.

## Input

- Literal keys and pastes keep control bytes. Tmux 3.8 needs `paste-buffer -S` for this, so
  support is detected from the server's command list, and 3.7 keeps its raw paste.
- The exception is the paste markers (`ESC[200~`, `ESC[201~`) in the text of a bracketed
  paste. The daemon removes them, or copied text could end the paste and run in a shell.
- Keep bracketed paste as the application negotiated it. Never guess from the command's
  name.
- Shift+Enter uses tmux's negotiated key mode when there is one. In legacy mode a foreground
  shell receives Enter, while other applications get the CSI-u form for multiline input.
  Negotiation alone is not enough, because a sandboxed agent cannot probe the host's tmux.

## Size

A shared terminal takes its size from the connection whose input reached it last
(`session/size_owner.rs`). Resizes from other connections are ignored, so viewing never
resizes. Until someone types, or once the owner unsubscribes or disconnects, any viewer may
set the size. A client sends its size again after input when the frame differs.

An accepted resize is published at once, without waiting for output. It publishes the new
dimensions and sets `sizing` under the live lock, then sizes the mirror outside the lock in
a task that the caller cannot cancel. Renders and scrolls skip while `sizing` is set, and
the resize renders afterward in the caller's task. Captures from an older size are rejected.
A resize of a stopped mirror must not activate the session.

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
