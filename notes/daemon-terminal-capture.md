# Terminal capture

`session/capture/` owns readers, frames, history, input, and exit handling. `emu/`
mirrors geometry; `tmux/` owns transport. Work belongs to a specific run; stop/reset
or replacement prevents stale publication. Cleanup retains cancellation and child
reaping through teardown: dropping a task handle only detaches it. Attachment callers
clean failed starts under their existing lifecycle and terminal guards. Cancellation
hands readiness to runtime-owned cleanup, which waits for handshake failure and child
reaping before reacquiring those boundaries and rechecking the reader token. Successful
attachments remain live after requester cancellation.

Tmux answers terminal queries; the mirror must not send duplicate replies to shell
input. Screens may coalesce, but bytes and history replies stay complete. History
replies carry `scrolled` from the same emulator state as their rows (`emu::Scrolled`);
feeds are parsed in chunks bounded by row advances and by bytes per width (autowrap),
and the grid holds headroom above its live history so each chunk is measured. The VT
grid keeps only `LIVE_HISTORY` rows as full-width cells; older primary rows move to
`emu/history.rs` as text plus style runs, wrapped to the current width when read, so a
session's cost follows its text rather than width × scrollback. Resize keeps the grid's
history in place so a taller or wider screen pulls rows down as tmux does; narrowing
lifts the grid limit for the reflow, then spills the excess. Limits: rows pulled down
come only from the grid (a store row never returns to the screen); a logical line that
straddles the grid/store boundary rewraps in two parts; while the alternate screen is
active the primary grid's limit cannot be lifted. Clear and screen-mode changes
invalidate history; scroll snapshots cannot consume bells. Titles and newly latched
bells publish even without changed text. Scheduling consumes dirty state; rendering
executes the selected action. OSC 52 publication validates the reader identity and hands off to subscribed clients
without desktop I/O; [clipboard](daemon-clipboard.md) owns the client boundary.
Watched viewport clears settle for one display frame of quiet after the latest output.
Settling is capped at 32 ms from the first clear, including repeated clears, so
continuous output cannot freeze publication. Ordinary output keeps its normal draw cadence.
Before a due draw, the reader consumes a bounded batch of queued pane events,
including lines buffered in the current transport chunk, and rechecks the deadline.

The mirror bounds each cell's combining tail. Discarded scalars still advance cluster
parsing so standalone text after an oversized cluster keeps its columns.
Row serialization emits retained tab cells as spaces: the emulator grid already
resolves tab stops, and clients receive drawable cells rather than tab controls.

Reader disconnect is not process exit. Failed status queries cannot declare exit;
missing panes require a checked session listing. Confirmed exit records evidence
before pane removal, falling back to the last frame if needed. Failed evidence writes
retain the dead pane for inspection. Inspection/attachment failures schedule bounded
monotonic maintenance retries, independently of configuration reconciliation. Recheck
pending identity under the session boundary; reset or success retires retries.
A reader subscribes first, then captures through its own control client: tmux orders
that reply among `%output` records, so output before it is in the snapshot and only
later output is replayed (`Tmux::subscribe`). An out-of-band capture has no such cut
point and would lose or repeat the output in between. Recovery asks alternate-screen
apps to repaint, as adoption and rename do. A pane that tmux no longer lists by its
exact name is gone, even when a sibling such as `name-2` exists.
Every started pane, host shells included, keeps `remain-on-exit` until its reader
records the exit: without it tmux destroys the session at once, the status is lost,
and a shell the user closed reads as one that vanished. Every tmux client passes
`-f /dev/null`, so the operator's tmux.conf never reaches the private server (a
`pane-base-index 1` there breaks every `=name:.0` target).

Native previews have no process to adopt. Startup seeding/repaint belongs to [redeploy](daemon-redeploy.md);
role transitions to [lifecycle](daemon-session-lifecycle.md), activity to
[state](daemon-session-state.md), and client history to [terminal history](ui-terminal-history.md).

The private tmux server and emulator must agree on emoji cell widths. Both use
the same two-cell width for tmux's text-default emoji-base overrides (including
writing hand and golfer); the mirror applies those widths before modifiers and
selectors arrive. Client sprite fitting must not compensate for transport width
disagreements. ZWJ continuations retain the base cell width; a following VS16 can
promote it. The pinned emoji-test corpus is checked against cursor replies from an
isolated tmux server by `pinned_emoji_widths_match_tmux`. Unqualified status does
not imply a uniform cell width or monochrome presentation for joined sequences.
New panes set `LESSUTFCHARDEF` to retain modifiers/joiners/selectors;
overrides and existing panes
keep their launch settings. CI and sidecar use the same pinned Debian forky tmux;
older packages can lack required width ranges. Preserve application-negotiated
bracketed paste rather than guessing from command names.

Literal keys and clipboard paste preserve control bytes. tmux 3.8 requires
`paste-buffer -S` for this; detect support from the connected server's command
list so tmux 3.7 retains its raw-paste behavior. The exception is the paste markers
(`ESC[200~`, `ESC[201~`) in a bracketed paste's own text: the daemon removes them, or
copied text could end the paste and run in a shell.

Named Shift+Enter uses tmux's negotiated key mode when present. In legacy mode,
foreground shells receive Enter while other applications retain CSI-u for multiline
input. Sandboxed agents cannot probe the host tmux socket, so negotiation alone is
not sufficient for compatibility. Literal text and clipboard bytes bypass this policy.

Native packages require tmux 3.7 or newer: 3.6 introduced `codepoint-widths`,
but our skin-tone override uses range syntax introduced in 3.7. Pane recovery
also reads `bracket_paste_flag`, introduced in 3.7. Debian 13's stock 3.5a does
not meet this contract, even though release binaries compile on Debian 13.

Accepted live resizes publish immediately without waiting for output. Compare frame
dimensions and reject captures from an older size. A resize publishes dimensions and
sets `sizing` under the live lock, then sizes the mirror outside it in a task the
caller cannot cancel; renders and scrolls skip while `sizing` is set, and the resize
renders afterwards in the caller's task (which may hold the terminal scope). A
stopped mirror resize must not activate the session.

Trap: the per-name terminal boundary is a fair `tokio::sync::RwLock`, so a second
read in the same task queues behind a pending writer (stop, exit, rename) that waits
on the first read: deadlock. Root input, resize, subscription and scroll take
`TerminalReadGuard` (`session/boundary.rs`) and run inside `guard.scope(...)`; nested
readers on the same name check `terminal_read_held` and reuse the held read.

A shared terminal takes its size from the connection whose input reached it last
(`session/size_owner.rs`); resizes from other connections are ignored, so viewing
never resizes. Until someone types, or once the owner unsubscribes or disconnects,
any viewer may size it. Clients resend their size after input when the frame differs.
