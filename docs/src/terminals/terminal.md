# Attaching to tmux

Every agent and shell is a tmux session, so you can also reach it from a regular terminal.
Run these on the daemon's machine, as the user the daemon runs as:

```sh
tmux -L slopworld list-sessions
tmux -L slopworld attach -t SESSION_NAME
```

You then share the terminal with the client: what you type appears in both. Press Ctrl+B,
then D, to detach. This tmux server ignores your `~/.tmux.conf`.

To print a terminal's content without attaching, with its last 100 lines of history:

```sh
tmux -L slopworld capture-pane -t SESSION_NAME: -p -S -100
```

Add `-e` to keep colors.

Do not kill sessions from tmux. Use **Stop** in SlopWorld, so that the daemon can clean up.

In sidecar mode the sessions are inside the container, so use the [client's
terminal](terminal-interface.md) instead. If you changed the socket name, `slopworld` is
[something else](../reference/paths.md#tmux). For the daemon's logs, see
[slopctl](../reference/slopctl.md#logs).
