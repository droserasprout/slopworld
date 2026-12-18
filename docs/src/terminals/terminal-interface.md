# Input and panes

Select an agent and press T, or choose **Terminal** from its context menu. With the
window open, clicking a session switches to it; F12 toggles the window. Closing it
leaves the session running; **Stop** ends the process. Keys, mouse and scrollback are
listed in [Keyboard and mouse](../reference/keyboard-shortcuts.md).

## Input

- Right-click a selection, **Save as**, then **Prompt**, **Shell script** or
  **File action** to save it in the Library, or **Card** to open a board card with it
  as the description (the session's project board and backlog preselected).
- Pasting an image into a Codex or Claude agent uploads the clipboard PNG to the
  session, even with a remote daemon: at most 20 MiB and 8192 pixels per side.
  Clipboard text wins over image data. If the daemon reports a missing image mount,
  restart the agent.
- A program's clipboard write (OSC 52) applies at once within five seconds of your
  input to that terminal; otherwise a notice offers **Copy**. iOS browsers always
  show the notice.
- Function keys navigate the workspace; Shift+F*n* sends F*n* to the program.

## Panes

- **Open beside** or **Open below** in the terminal menu opens a session or viewer
  in a new pane, moving it if already open. Alt+Shift+\ and Alt+Shift+- split the
  focused pane.
- Drag a row from the Agents tree onto a pane to stack it, or near an edge to split.
- Click a pane or press Alt+Shift+Arrows to focus it. Stacked panes are tabs:
  **Next tab** and **Previous tab** are in the command palette.
- **Close pane** leaves its session running; closing the last pane closes the window.

The layout is saved per browser.
