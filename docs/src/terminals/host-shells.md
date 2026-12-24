# Host shells

Host shells run on the daemon host, outside sandboxes (in sidecar mode, in the
container). Open one with **New > Host shell**. The menu's first row picks the
project directory or `~`.

## Stop, restart, or remove a shell

- **Stop** ends a project shell and keeps its row for the next start.
- **Remove**, or exiting the shell yourself (`exit`, Ctrl-D), ends it and deletes the row.
- The `~` shell's row disappears whenever it ends.
- Shells killed by a signal, such as the hangup at logout, keep their rows. After a
  reboot or daemon restart, saved project shells start again if autostart is on (the
  default), otherwise they return stopped.

## Label a shell

Rows show the terminal title. **Edit label** sets a fixed one; clear it to restore the title.
