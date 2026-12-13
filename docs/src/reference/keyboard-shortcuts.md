# Keyboard and mouse shortcuts

Tables show defaults. Change rebindable assignments in **Settings > Keyboard**; built-in controls cannot be rebound.

Press **?** to show current shortcuts.

Some commands have no default key, such as **Toggle Sidebar**, **Next tab**,
**Previous tab**, **Close pane** and the terminal font size commands. Run them from
the command palette or bind them in **Settings > Keyboard**.

## Interface

| Default | Action | Rebindable |
| --- | --- | --- |
| Ctrl+backquote | Command palette | yes |
| ? | Open or leave the keyboard shortcuts view | yes |
| F9 | Fold/unfold the **Open** section of the Agents tree | yes |
| F10 | Open Board or bring it forward; close it when focused | yes |
| F11 | Toggle window-manager fullscreen | yes |
| F12 | Open/close terminal | yes |

## Panes

| Default | Action | Rebindable |
| --- | --- | --- |
| Alt+Shift+\ | Split the focused pane right | yes |
| Alt+Shift+- | Split the focused pane down | yes |
| Alt+Shift+Arrows | Focus the pane in that direction | yes |

## Navigation

| Default | Action | Rebindable |
| --- | --- | --- |
| F1 | Focus the Agents tree | yes |
| F2 | Sidebar: Files view | yes |
| F3 | Sidebar: Git view | yes |
| F4 | Sidebar: Search view | yes |
| F5 | Sidebar: Tasks view | yes |
| F6 | Sidebar: Library view | yes |
| Alt+Z / Alt+X | Previous/next agent or shell session | yes |
| Alt+A / Alt+S | Previous/next open file (view, editor, search reader or diff) | yes |
| Alt+1..9, Alt+0 | Select a session by its position in the Agents tree: switch the focused terminal pane to it; 0 is tenth | yes |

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

| Default | Action | Rebindable |
| --- | --- | --- |
| T | Open agent terminal | yes |
| S | Start/stop agent | yes |
| R | Resume stopped agent conversation | yes |
| E | Edit agent | yes |
| D | Duplicate agent | yes |
| L | Label selected session | yes |
| Delete | Delete agent | yes |

## Terminal (hardcoded)

These shortcuts are active inside the terminal pane and cannot be rebound.

| Key | Action |
| --- | --- |
| Escape | Forwarded to the agent. |
| Shift+Enter | Send a newline-without-submit sequence to compatible applications. |
| Ctrl+C | Copy selected text. Without a selection, send SIGINT. |
| Ctrl+V | Paste from clipboard. |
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
