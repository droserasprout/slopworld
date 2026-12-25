# Tmux boundary

`Tmux` is the daemon's terminal backend. Callers use its typed operations and never see tmux
syntax: control-mode framing, the attach handshake, the capture command and option names
stay inside `tmux/`. Outside it only the socket name (the sandbox's debug bind and the
sessions API) and `SCROLLBACK_LINES` remain. There is no backend trait; add one together
with a second backend.

| Module | Owns |
| --- | --- |
| `server.rs` | Starting the server and its readiness |
| `mod.rs` | Panes, sessions and target names |
| `stream.rs` | Output subscriptions (`PaneEvent`) with a fenced snapshot |
| `commands.rs`, `input.rs` | The persistent command client and terminal input |
| `metadata.rs` | Typed per-session options |
| `titles.rs` | Title hooks and their recovery format |

The server's lifetime is separate from the daemon's ([redeploy](daemon-redeploy.md)).

## Target names

Every name target is exact (`session_target`, `window_target`, `pane_target`). Once an exact
session is gone, a bare name falls back to a unique prefix, so a vanished `claude` would
resolve to `claude-2`. Option and hook commands even read a bare name as a window of the
current session first, and a pane can set that name. So:

- session commands use `=name`;
- window, option and hook commands use `=name:`;
- pane commands use `=name:.0`.

`=` does not disable `$N` IDs. `check_name` rejects leading target sigils, patterns and a
trailing `;`. Cleanup of a session we created uses its `$N` ID.

Every client passes `-f /dev/null`, because a `pane-base-index 1` in the user's tmux.conf
would break every `=name:.0`. It also passes `-u`. Without a UTF-8 locale, as in the
sidecar, tmux replaces non-ASCII output with `_`, which breaks length-framed metadata.

## Input must stay data

`--` does not stop tmux from parsing command separators, so each kind of input has its own
safe route:

- Literal keys go as one quoted `send-keys -l`. Batches of named keys reject a trailing
  semicolon. Byte input uses hexadecimal arguments.
- Longer text, and text that the command client never sent, goes through a paste buffer
  without bracketed-paste markers. Only an application paste asks for the markers.
- Typed text must not use a buffer on the control client. Tmux announces every buffer change
  to every control client, which would wake each session's reader on each keystroke.
- Text with control bytes uses a buffer all the same. `send-keys -l` turns those bytes into
  keys, and a pane in modifyOtherKeys mode 2 drops them. Browser typing is not affected: it
  is printable and sends controls as key names.

## The command client

Input commands and title marks run on one persistent `tmux -C` client per `Tmux`
(`commands.rs`). It is attached with `ignore-size,no-output` and restarted on demand. Every
argument is octal-quoted, so the control parser sees only data. A client that exits without
answering sends input to one-off tmux processes for a while, with a growing backoff.

A request whose command never reached `%begin` falls back to a tmux process. One that began
and then lost its client fails instead, so keystrokes are never sent twice.

## Titles

The server allows application titles (`allow-rename`). Hooks record the latest title source
in a window option, so recovery can order `ESC k` names and OSC titles even when they
changed while the daemon was absent. Automatic window renames do not count as a source.
Installing the hooks keeps existing markers, and an unmarked pane uses the
automatic-renaming fallback until its next title. Managed windows have one pane.

The mirror ends an `ESC k` name where tmux does (`emu/titles.rs`): at ST; at any other ESC,
whose sequence then runs normally; or at CAN or SUB, which still set the name.

Tmux 3.7 cannot hold every title. It ignores an empty one and replaces `#` with `_`; 3.8
keeps both. For those titles the reader stores the exact text with a snapshot of tmux's own
title state (`Tmux::mark_title`). Capture reports that text while the snapshot still
matches, so any later title wins. No title is marked on 3.8 or newer. A title that is
cleared while no reader is attached is lost on 3.7. Marks use the command client, since the
reader awaits one per spinner frame.

## Terminal colors

Programs ask the terminal for its colors to choose a light or dark theme. Tmux answers them
itself, and since control clients have no colors it would report black. The focused client
therefore reports its palette (`web/src/app/terminalColors.ts`), and
`Tmux::set_terminal_colors` makes it the global `window-style`. Tmux answers from that and
notifies programs that subscribed to theme changes. One answer serves every client. The
style never enters captured cells, so each client still draws its own theme.

## Is anything running?

Guards for stop, retirement and deletion list sessions strictly. A stopped server or a
missing tmux binary means that nothing runs (`list_running`); only a tmux that runs but
cannot report blocks them. A surviving pane without a live row still reserves its name.
