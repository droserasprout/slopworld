# Tmux boundary

`tmux/server.rs` owns server startup/readiness; `tmux/mod.rs` owns pane/session
transport and target construction; `tmux/metadata.rs` owns the per-session options.
`tmux/titles.rs` owns application title hooks
and their recovery format. [Daemon replacement](daemon-redeploy.md)
keeps server lifetime separate from the daemon.

`Tmux` is the daemon's terminal backend: callers use its typed operations and never
see tmux syntax. Output arrives through `Tmux::subscribe` (`tmux/stream.rs`) as
`PaneEvent::Output` bytes and `PaneEvent::Exit`, with a snapshot fenced against them;
control-mode framing, the attach handshake and the capture command stay inside.
Per-session metadata (host, worker, activity, image mount, music markers) has typed
getters and setters; option names are private to `tmux/`.
Outside it only the socket name (the sandbox debug bind, the sessions API) and
`SCROLLBACK_LINES` (the mirror's history) remain. There is no backend trait: add one
with a second backend, such as an owned PTY for errands.

Terminal input must stay data at the tmux boundary: `--` does not disable tmux's
command-separator parsing. Literal keys go as one quoted `send-keys -l` on the
control client below; longer text, or text the client never sent, travels through a
paste buffer instead, both without bracketed-paste markers. Typed text must not use a
buffer on the control path: tmux sends `%paste-buffer-changed`/`-deleted` to every
control client, waking every session's pane reader per keystroke. `send-keys -l` turns
C0 bytes into keys, which a pane in modifyOtherKeys mode 2 (possible on an adopted server
with `extended-keys` on, and kept after turning it off) drops, so text holding control
bytes pastes from a buffer; browser typing is printable and sends controls as key names. Named-key
batches reject trailing semicolons before dispatch. Byte input uses hexadecimal arguments. Application paste alone requests
bracketed-paste wrapping according to the pane's current mode.

Input commands (`send-keys`, literal text up to 4 KiB, pastes up to 4 KiB via
`set-buffer`) and title marks run on one persistent `tmux -C` client per `Tmux` handle (`tmux/commands.rs`),
attached to a target session with `ignore-size,no-output` (it counts as an attached
client there) and restarted on demand. A client that exits without answering
holds input on the process path for 2 s, doubling to 60 s, until a start succeeds.
Every argument is octal-quoted, so the control parser sees data only. A request
whose command never reached `%begin` falls back to a tmux process; one that began
and lost its client fails instead, so keystrokes are never sent twice.

The private server permits application window titles (`allow-rename`). Server hooks
retain the latest title source in a window option, so recovery chooses between
`ESC k` window names and OSC pane titles in update order even while the daemon is
absent. Automatic window renames do not replace that source. Hook installation
preserves existing markers; unmarked panes use the automatic-renaming fallback
until their next title update. Managed windows have one pane. The mirror ends an
`ESC k` name where tmux does (`emu/titles.rs`): at ST, at any other ESC, whose sequence
then runs normally, or at CAN/SUB, which still set the name.

tmux 3.7 cannot hold every title: it ignores an empty OSC 0/2 title or `ESC k` name
and replaces `#` with `_` (3.8 keeps both). When the mirror's title is one of those,
the reader marks it (`Tmux::mark_title`): the exact text plus a snapshot of tmux's
title source, `pane_title` and window name. Capture reports the marked text while
that snapshot still matches, so any later title tmux sees wins; a later title tmux
can hold removes the mark. A title cleared while no reader is attached is lost on 3.7.
Server setup reads `#{version}`; on 3.8 or newer no title is marked. Marks run on the
control client, since the reader awaits one per spinner frame of a `#` title.

Programs ask the terminal for its colors to pick a light or dark theme. tmux answers
those queries itself, and control clients have no colors, so it would report black.
The focused client reports its palette (`web/src/app/terminalColors.ts`), and
`Tmux::set_terminal_colors` makes it the global `window-style`; tmux answers from that and
notifies programs that subscribed to theme changes (mode 2031). One answer serves every
client. The style is never part of captured cells, so each client still draws its own theme.

Every name target is exact (`session_target`, `window_target`, `pane_target`). A bare
name falls back to a unique prefix once the exact session is gone (a vanished `claude`
resolves to `claude-2`), and option and hook commands read it first as a window in
the current session, whose name a pane can set (`ESC k`). So session commands use
`=name`, window, option and hook commands `=name:`, and pane commands `=name:.0`.
`=` does not disable `$N` ids; `check_name` rejects leading target sigils, patterns
and a trailing `;`. Created-session cleanup uses the `$N` id. Clients pass `-u`:
without a UTF-8 locale (the sidecar), tmux replaces non-ASCII output with `_` and
breaks length-framed metadata.

Stop, retirement and deletion guards list sessions strictly, but a stopped server or
missing tmux binary means nothing runs (`list_running`); only a tmux that runs but
cannot report blocks them. Surviving panes without a live row still reserve their
names for workers and errands.
