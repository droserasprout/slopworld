# Input and panes

Click an agent or shell in the list, or select it and press **T**, to open its terminal.
**F12** hides and shows the terminals. Hiding or closing one does not stop what runs in it;
**Stop** in the agent's menu does.

## Input

Type as in any terminal. Two things differ:

- SlopWorld uses the function keys itself. Hold Shift to send one to the program: Shift+F1
  sends F1. The full list is in [Keyboard and mouse](../reference/keyboard-shortcuts.md).
- You can paste an image into Claude Code or Codex, even if the daemon is on another
  machine. It may be up to 20 MiB and 8192 pixels on each side. If the clipboard also holds
  text, the text is pasted. If you see an error about a missing image mount, restart the
  agent.

Select text and right-click it for **Save as**. It can become a prompt, shell script or file
action in the [Library](../workspace/library.md), or a card on the
[board](../workspace/board.md).

When a program copies something to your clipboard, this works at once if you typed in that
terminal within the last five seconds. Otherwise a notice offers **Copy**. Browsers on iOS
always show the notice.

## Panes

You can see several terminals and files at once.

- Drag an agent from the list to the edge of a pane to split it, or to the middle to add a
  tab.
- **Open beside** and **Open below** in a terminal's menu do the same. If the session is
  already open somewhere, it moves.
- Alt+Shift+\ splits the current pane to the right, and Alt+Shift+- splits it down.
- Alt+Shift and an arrow key move between panes. **Next tab** and **Previous tab** are in
  the command palette.
- **Close pane** closes the pane and leaves its session running.

Each browser remembers its own layout.
