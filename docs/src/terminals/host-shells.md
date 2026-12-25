# Host shells

A host shell is a normal shell on the daemon's machine, outside any sandbox. In sidecar mode
it runs in the container. Like agents, it keeps running when you close the client.

Open one with **New > Host shell**. The first row of the menu picks the project whose
directory it starts in, or `~`.

You can choose among the shells listed in `/etc/shells`. Set the default under
**Settings > Commands > Defaults > User shell**.

## Stop, restart, or remove a shell

**Stop** ends a project's shell but keeps its row, so you can start it again. **Remove**,
`exit` or Ctrl-D ends the shell and deletes the row. A shell in `~` always disappears when
it ends.

A shell that was killed, for example when you logged out, keeps its row. After a reboot,
project shells start again by themselves unless you turn autostart off.

## Label a shell

The row shows the terminal's title. **Edit label** sets a name of your own, and an empty
label brings the title back.
