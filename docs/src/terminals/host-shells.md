# Host shells

Host shells run commands on the daemon host, outside agent sandboxes; in sidecar
deployments, that is the Linux container. Use an [agent shell](agent-shells.md)
for an agent's sandbox settings.

## Open a shell

In the sidebar, open **+ > Host shell**, then select `~` or a project.
The terminal opens in that directory.

## Stop, restart, or remove a shell

Host shells appear as session rows in the Agents tree. **Stop** in the row's
context menu ends a project shell but keeps its row and working directory for the
next start. **Remove** ends the shell and deletes the row.

The `~` shell is temporary: its row disappears when it stops or exits. A project
shell you exit yourself (`exit`, Ctrl-D) is removed like **Remove**. Stopped
project shells, and shells killed by a signal such as the hangup at logout or
shutdown, keep their rows. After a reboot or daemon restart, saved project shells
start again when autostart is enabled (the default); otherwise they return stopped.

## Label a shell

Host shell rows show the terminal application's title. **Edit label** in the row's
context menu saves a fixed title; clearing it restores the application's title.
