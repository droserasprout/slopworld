# Attaching to tmux

Run these commands in a terminal on the machine running the daemon, as the same
user. For a local daemon, use your desktop terminal; for a remote daemon, connect
to its machine first, for example over SSH.
The default private socket is `slopworld`; see [Paths and files](../reference/paths.md)
for socket overrides. Sidecar tmux sessions run inside the container;
use the [client terminal](terminal-interface.md) for those deployments.

## Listing sessions

```sh
tmux -L slopworld list-sessions
```

This lists every session on the SlopWorld tmux server, including host and temporary
sessions. Without `-L slopworld`, `tmux` uses the default socket and cannot find them.
The SlopWorld server does not read your `~/.tmux.conf`, so it keeps tmux's default
key bindings and options.

## Attaching

Replace `SESSION_NAME` below with a name from the listing.

```sh
tmux -L slopworld attach -t SESSION_NAME
```

Input here goes to the same pane as input in the client's terminal.
Detach with the default tmux prefix, Ctrl+B, followed by D.

## Reading without attaching

```sh
tmux -L slopworld capture-pane -t SESSION_NAME: -p
tmux -L slopworld capture-pane -t SESSION_NAME: -p -S -100
```

`capture-pane -p` prints the pane to standard output. `-S -100` adds up to 100
lines of history before the visible screen; `-e` keeps ANSI escape sequences.

## Stop safely

Stop sessions with the session's **Stop** action, not tmux, so the daemon runs its
normal cleanup. See [Host shells](host-shells.md) for host shell Stop and Remove,
and [Using slopctl](../reference/slopctl.md#logs) for logs.
