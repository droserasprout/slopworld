# Input and panes

Select an agent in the **Agents** sidebar, then press T or choose **Terminal**
from its context menu. While the terminal window is open, clicking a sidebar
session switches to it. F12 opens or closes the window. Closing it leaves the
session running; the session's **Stop** action ends its process.

## Input

Ctrl+C copies the selection; without a selection, it interrupts the process.
Ctrl+V pastes.

To save selected text in the Library, right-click and choose **Save as**, then
**Prompt**, **Shell script**, or **File action**. The creation dialog opens with
the selection in its body. **Save as** › **Card** opens a new board card with the
selection as its description; name it and pick the board and column (the
session's project board and its backlog are preselected).

Pasting an image into a Codex or Claude agent uploads the local clipboard's PNG
data to that session, even when the daemon is remote. Images must be at most
20 MiB and 8192 pixels in each dimension. If the daemon reports a missing image
mount, restart the agent to enable image attachments. Ordinary clipboard text
takes precedence over image-data fallback. Middle-click pastes PRIMARY text only.

A program in a terminal can copy text to your clipboard (OSC 52). The copy happens
at once when it follows your own input to that terminal within five seconds, as with
a yank in an editor. Otherwise a notice names the session and offers **Copy**. Safari
and other iOS browsers refuse a copy you did not click for, so there the notice
appears even right after you type.

SlopWorld uses function keys for workspace navigation. Hold Shift to forward a
function key to the CLI without Shift. Escape goes to the CLI.
See [Keyboard and mouse](../reference/keyboard-shortcuts.md) for all controls,
mouse selection, links, and scrollback behavior.

## Panes

Right-click a terminal and choose **Open beside** or **Open below** to open another
session in a new pane to the right of the focused one or under it; a session already
open in another pane moves there. Both menus also list the open viewers, which move
the same way. Alt+Shift+\ splits the focused pane right and Alt+Shift+- splits it down.
Drag a row from the Agents tree onto a pane to stack it there, or near a pane's edge
to split beside it.

Click a pane or press Alt+Shift+Arrows to focus it. Panes that share a place stack
as tabs; **Next tab** and **Previous tab** in the command palette cycle them. The
layout is saved in this browser.

**Close pane**, in the pane's context menu or the command palette, closes the
focused pane and leaves its session running. Closing the last pane closes the
terminal window.

## Related tasks

- [Host shells](host-shells.md): run commands on the daemon host.
- [Agent shells](agent-shells.md): run commands with an agent's sandbox settings.
- [Attaching to tmux](terminal.md): list, attach to, or read sessions from
  a terminal on the daemon's machine.
