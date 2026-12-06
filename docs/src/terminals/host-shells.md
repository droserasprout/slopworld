# Host shells

Host shells run commands on the daemon host, outside agent sandboxes. In sidecar deployments, the daemon host is the Linux container.
Use an [agent shell](agent-shells.md) when you need an agent's sandbox settings.

## Open a shell

In the sidebar, open **+ > Host shell**, then select `~` or a project.
The terminal opens in the selected directory. See [Input and panes](terminal-interface.md)
for typing, splitting the view, and closing panes.

## Stop, restart, or remove a shell

Host shells appear as session rows in the Agents tree. Use the row's context menu to
stop a project shell while keeping its saved row and working directory. Starting it
again uses that directory. **Remove** ends the shell and deletes the saved row.

The unscoped `~` shell is temporary: its row disappears when stopped or exited.
A project shell you close yourself (`exit`, Ctrl-D) is removed like **Remove**: it
does not come back. Stopped project shells, and shells killed by a signal such as
the hangup at logout or shutdown, keep their rows. After a reboot or a daemon
restart, saved project shells start automatically when autostart is enabled (the
default). Otherwise, they return as stopped rows.

## Label a shell

Host shell rows show the terminal application's title. Choose **Edit label** from the
row's context menu to save a fixed title; clear the label to restore the application's
title.
