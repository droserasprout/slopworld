# Keyboard and mouse shortcuts

Press **?** to see the current shortcuts. You can change the default ones in **Settings >
Keyboard**, but not the built-in navigation and terminal keys. Some commands have no
shortcut until you give them one there: **Toggle Sidebar**, **Next tab**, **Previous tab**,
**Close pane** and the terminal's font size. Until then, run them from the command palette.

## Interface

| Default | Action |
| --- | --- |
| Ctrl+backquote | Command palette |
| ? | Open or leave the keyboard shortcuts view |
| F11 | Toggle window-manager fullscreen |
| F12 | Open/close terminal |
| Alt+F | In Settings, focus its search |
| Alt+Shift+O | Move the keyboard to the newest notice; Enter runs its button, Escape dismisses it |

## Panes

| Default | Action |
| --- | --- |
| Alt+Shift+\ / Alt+Shift+- | Split right / down |
| Alt+Shift+Arrows | Focus the pane that way |

## Navigation

| Default | Action |
| --- | --- |
| F1 | Focus the agent list |
| F2 | Show or leave the Queue ([Inbox](../workspace/inbox.md)) |
| F3 / F4 / F5 / F6 | Show or leave Board / Flows / Code / Library |
| F7 | Show or leave Tasks, a tab of the Queue |
| F8 | Search files in Code |
| F9 | Show Code's **Open** list; fold/unfold it in Code |
| Alt+N | Open the New menu |
| Alt+Z / Alt+X | Previous/next agent or shell session, workers included |
| Alt+A / Alt+S | Previous/next open file (view, editor, search reader or diff) |
| Alt+1..9, Alt+0 | Show the Nth agent list session (0 is tenth) in the focused terminal pane; workers under another row have no number |

A screen you open takes the keyboard focus, in its list or its search field. The Alt
switches first go to the last active item of their kind, then through the others. If the
last active one is gone, they start at the first item (next) or the last one (previous).

## Built-in navigation

| Key | Action and scope |
| --- | --- |
| Ctrl+screen key | Focus that screen's last target, using its current binding. |
| Up / Down, Home / End | Move in the agent list or the focused Code, Tasks or Library list. |
| Left / Right | Fold or unfold a project, an agent's workers, a folder or heading; in lists, Left on a row goes to its parent. |
| Enter / Shift+Enter | Open a session; on list rows, click / double-click (keep a preview open). |
| Menu key, Shift+F10 | The row's right-click menu. |
| Tab | The focused row's buttons (view, edit, diff, stage, discard). |
| Escape | Leave the keyboard shortcuts view. |

## Agent (selected in the focused tree)

| Default | Action |
| --- | --- |
| T | Open terminal |
| S | Start/stop |
| R | Resume stopped conversation |
| E | Edit |
| D | Duplicate |
| L | Label session |
| Delete | Delete |

## Terminal (hardcoded)

| Key | Action |
| --- | --- |
| Escape | Forwarded to the agent. |
| Shift+Enter | Newline without submit, where supported. |
| Ctrl+C | Copy the selection; without one, SIGINT. |
| Ctrl+V | Paste. |
| Ctrl+Shift+C | Copy the selection; never sends SIGINT. |
| Ctrl+Shift+V | Paste. |
| Shift+PgUp / Shift+PgDn | Scroll the client's scrollback (primary screen only). |
| Shift+F1..F12 | Send F1..F12 without Shift; Ctrl and Alt kept. |
| Shift+Alt+A/S/Z/X/N, Shift+Alt+0..9 | Send the Alt combo without Shift, bypassing navigation. |

## Terminal mouse controls

| Gesture | Action |
| --- | --- |
| Middle-click | Paste the PRIMARY selection. |
| Ctrl+click | Open a printed URL, or a file menu (Focus, View, Edit, Open in, File actions, Copy path); View and Edit honor `:line`. A card key (`SW-42`) opens the card, archived ones too. |
| Right-click | Terminal context menu. |
| Double-click / Triple-click | Select a word / line into PRIMARY. |

When a program uses the mouse itself, selecting with the left button on the live screen goes
to the program. Hold Shift to select text yourself. In the scrollback, selection and the
wheel always stay with SlopWorld.

On the live screen, the wheel goes to a program that uses the mouse. Otherwise it scrolls
the history, or sends Up and Down if the program uses the alternate screen, as editors and
pagers do.
