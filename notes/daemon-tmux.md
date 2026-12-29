# Tmux boundary

`Tmux` is the daemon's terminal backend. Callers use its typed operations and never see tmux
syntax: control-mode framing, the attach handshake, the capture command and option names
stay inside `tmux/`. Outside it only the socket name (the sandbox's debug bind and the
sessions API) and `SCROLLBACK_LINES` remain. There is no backend trait; add one together
with a second backend. The server's lifetime is separate from the daemon's
([redeploy](daemon-redeploy.md)).

## Target names

Every name target is exact (`session_target`, `window_target`, `pane_target`). Once an exact
session is gone, a bare name falls back to a unique prefix, so a vanished `claude` would
resolve to `claude-2`. Option and hook commands even read a bare name as a window of the
current session first, and a pane can set that name. So:

- session commands use `=name`;
- window, option and hook commands use `=name:`;
- pane commands use `=name:.0`.

`=` does not disable `$N` IDs, so `check_name` rejects leading target sigils. It also
rejects `#` and `\`, which tmux rewrites in the name it stores. Cleanup of a session we
created uses its `$N` ID.

Every client passes `-f /dev/null`, because the user's tmux.conf could break these targets,
and `-u`, because without a UTF-8 locale tmux replaces non-ASCII output with `_`.

## Input must stay data

`--` does not stop tmux from parsing command separators, so each kind of input has its own
safe route in `tmux/input.rs`. Two rules are easy to break:

- Typed text must not use a buffer on the control client. Tmux announces every buffer change
  to every control client, which would wake each session's reader on each keystroke.
- Text with control bytes uses a buffer all the same. `send-keys -l` turns those bytes into
  keys, and a pane in modifyOtherKeys mode 2 drops them.

A command that never reached `%begin` on the persistent client (`commands.rs`) falls back to
a tmux process. One that began and then lost its client fails instead, so keystrokes are
never sent twice.

## Titles

Hooks record the latest title source in a window option, so recovery can order `ESC k` names
and OSC titles even when they changed while the daemon was absent. Managed windows have one
pane.

Tmux 3.7 cannot hold every title: it ignores an empty one and replaces `#` with `_`. For
those the reader stores the exact text itself (`Tmux::mark_title`). A title that is cleared
while no reader is attached is lost on 3.7.

## Terminal colors

Programs ask the terminal for its colors to choose a light or dark theme. Tmux answers them
itself, and since control clients have no colors it would report black. The focused client
therefore reports its palette (`web/src/app/terminalColors.ts`), and
`Tmux::set_terminal_colors` makes it the global `window-style`. One answer serves every
client. The style never enters captured cells, so each client still draws its own theme.

## Is anything running?

Guards for stop, retirement and deletion list sessions strictly. A stopped server or a
missing tmux binary means that nothing runs (`list_running`); only a tmux that runs but
cannot report blocks them. A surviving pane without a live row still reserves its name.
