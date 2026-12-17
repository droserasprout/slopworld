# Keyboard and mouse shortcuts

Tables show defaults. Rebind them in **Settings > Keyboard**, except the built-in
navigation and terminal keys. Press **?** to show the current shortcuts.

Some commands have no default key, such as **Toggle Sidebar**, **Next tab**,
**Previous tab**, **Close pane** and the terminal font size commands. Run them from
the command palette or bind them in **Settings > Keyboard**.

## Interface

| Default | Action |
| --- | --- |
| Ctrl+backquote | Command palette |
| ? | Open or leave the keyboard shortcuts view |
| F9 | Fold/unfold the **Open** section of the Agents tree |
| F10 | Open Board or bring it forward; close it when focused |
| F11 | Toggle window-manager fullscreen |
| F12 | Open/close terminal |

## Panes

| Default | Action |
| --- | --- |
| Alt+Shift+\ | Split the focused pane right |
| Alt+Shift+- | Split the focused pane down |
| Alt+Shift+Arrows | Focus the pane in that direction |

## Navigation

| Default | Action |
| --- | --- |
| F1 | Focus the Agents tree |
| F2 | Sidebar: Files view |
| F3 | Sidebar: Git view |
| F4 | Sidebar: Search view |
| F5 | Sidebar: Tasks view |
| F6 | Sidebar: Library view |
| Alt+Z / Alt+X | Previous/next agent or shell session |
| Alt+A / Alt+S | Previous/next open file (view, editor, search reader or diff) |
| Alt+1..9, Alt+0 | Select a session by its position in the Agents tree: switch the focused terminal pane to it; 0 is tenth |

F2–F6 show or hide their view. A shown view takes keyboard focus: its list, or the
query field for Search.

Switching between sessions and open files with these Alt shortcuts returns to the
last active item in that group. Press again to cycle. If that item is closed or
filtered out, navigation starts at the first item (next) or last item (previous).

## Built-in navigation

| Key | Action and scope |
| --- | --- |
| Ctrl+sidebar key | Focus that sidebar view's last target, using its current binding. |
| Up / Down, Home / End | Move the cursor in the Agents tree. |
| Left / Right, Enter | Fold or unfold a project; Enter opens a session. |
| Up / Down, Home / End | Move between rows of the focused Files, Git, Search results, Tasks or Library list. |
| Left / Right | In those lists, fold or unfold a folder or heading; Left on a row goes to its parent. |
| Enter / Shift+Enter | Do what a click on the row does / what a double-click does (keep a preview open). |
| Menu key, Shift+F10 | Open the row's right-click menu. |
| Tab | Reach the focused row's buttons (view, edit, diff, stage, discard). |
| Escape | Leave the keyboard shortcuts view. |

## Agent (with agent selected)

| Default | Action |
| --- | --- |
| T | Open agent terminal |
| S | Start/stop agent |
| R | Resume stopped agent conversation |
| E | Edit agent |
| D | Duplicate agent |
| L | Label selected session |
| Delete | Delete agent |

## Terminal (hardcoded)

These keys act inside the terminal pane.

| Key | Action |
| --- | --- |
| Escape | Forwarded to the agent. |
| Shift+Enter | Send a newline-without-submit sequence to compatible applications. |
| Ctrl+C | Copy selected text. Without a selection, send SIGINT. |
| Ctrl+V | Paste from clipboard. |
| Ctrl+Shift+C / Ctrl+Shift+V | Not sent to the application; left to the browser's clipboard handling. |
| Shift+PgUp / Shift+PgDn | Scroll the client's own scrollback (primary screen only). |
| Shift+F1..F12 | Forward F1..F12 to the application without Shift. Ctrl and Alt are preserved. |
| Shift+Alt+A/S/Z/X, Shift+Alt+0..9 | Forward the corresponding Alt combo to the application without Shift, bypassing navigation. |

## Terminal mouse controls

| Gesture | Action |
| --- | --- |
| Middle-click | Paste the desktop's PRIMARY selection. |
| Ctrl+click | Open a URL printed in the terminal, or show a file menu. The menu offers applicable Focus, View, Edit, Open in, File actions, and Copy path actions. View and Edit honor a `:line` suffix. |
| Right-click | Terminal context menu. |
| Double-click | Select a word and publish it to the desktop's PRIMARY selection. |
| Triple-click | Select a line and publish it to the desktop's PRIMARY selection. |

When an application requests mouse reporting, left-click selection gestures on the
live screen go to the application. Hold Shift to select text locally, including word
and line selection. Selection gestures in scrollback history remain local.

While reading scrollback, the wheel stays in history. At the live screen, an
application requesting mouse reporting receives wheel events. Otherwise, the wheel
scrolls history on the primary screen or sends Up/Down keys on the alternate screen.
