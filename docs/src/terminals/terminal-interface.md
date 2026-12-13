# Input and panes

Select an agent in the **Agents** sidebar, then press T
or choose **Terminal** from the session's context menu to open its terminal.
With the terminal window open, clicking a sidebar session switches to it.
F12 opens or closes the terminal window. Closing the window leaves the session
running; use the session's **Stop** action to end its process.

## Input

Type into the terminal to interact with the running CLI. Select text and press
Ctrl+C to copy it; without a selection, Ctrl+C interrupts the process. Ctrl+V
pastes.

To save selected text in the Library, right-click and choose **Save as**, then
**Prompt**, **Shell script**, or **File action**. The creation
dialog opens with the selection in its body. Enter a name and any required settings,
then save.

Pasting an image into a Codex or Claude agent uploads the local clipboard's PNG
data to that session, including when the daemon is remote. Images must be at most
20 MiB and 8192 pixels in each dimension. If the daemon reports a missing image
mount, restart the agent to enable image attachments. Ordinary clipboard text
takes precedence over image-data fallback. Middle-click pastes PRIMARY text only.

A program in a terminal can copy text to your clipboard (OSC 52). The copy happens at
once when it follows your own input to that terminal within five seconds, as with a yank
in an editor. Otherwise a notice names the session and offers **Copy**; nothing is
copied unless you click it. Safari and other iOS browsers refuse a copy that you did not
click for, so there the same notice appears even right after you type.

SlopWorld uses function keys for workspace navigation. Hold Shift to forward a
function key to the CLI without Shift. Escape goes to the CLI.
See [Keyboard and mouse](../reference/keyboard-shortcuts.md) for all controls,
mouse selection, links, and scrollback behavior.

## Panes

Right-click a terminal and choose **Open beside** to open another session in a new
pane to the right of the focused one; selecting a session already on screen focuses
it instead. Alt+Shift+\ splits the focused pane right and Alt+Shift+- splits it down.
Drag a row from the Agents tree onto a pane to stack it there, or near a pane's edge
to split beside it.

Click a pane or press Alt+Shift+Arrows to focus it. Panes that share a place stack
as tabs; **Next tab** and **Previous tab** in the command palette cycle them. The
layout is saved in this browser.

Choose **Close pane** from its context menu or the command palette to close the
focused pane. The session keeps running. Closing the last pane closes the terminal window.

## Related tasks

- [Host shells](host-shells.md): run commands on the daemon host.
- [Agent shells](agent-shells.md): run commands with an agent's sandbox settings.
- [Attaching to tmux](terminal.md): list, attach to, or read sessions from
  a terminal on the daemon's machine.
