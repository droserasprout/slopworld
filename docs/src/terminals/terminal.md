# Attaching to tmux

Run these as the daemon's user on its machine (over SSH for a remote daemon). The
socket is `slopworld` unless [overridden](../reference/paths.md#tmux). Sidecar
sessions run inside the container: use the [client terminal](terminal-interface.md).
The server ignores `~/.tmux.conf`, so tmux defaults apply.

```sh
tmux -L slopworld list-sessions
tmux -L slopworld attach -t SESSION_NAME
tmux -L slopworld capture-pane -t SESSION_NAME: -p -S -100
```

Attached input goes to the same pane as the client's; detach with Ctrl+B, D.
`capture-pane -p` prints the pane; `-S -100` adds 100 lines of history and `-e`
keeps escape sequences.

Stop sessions with their **Stop** action, not tmux, so the daemon cleans up. See
[Using slopctl](../reference/slopctl.md#logs) for logs.
