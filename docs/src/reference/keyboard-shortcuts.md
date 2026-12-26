# Keyboard and mouse shortcuts

Rebind defaults, except built-in navigation and terminal keys, in **Settings >
Keyboard**; **?** shows the current set. Unbound commands (**Toggle Sidebar**,
**Next tab**, **Previous tab**, **Close pane**, terminal font size) run from the
palette or take a binding there.

## Interface

| Default | Action |
| --- | --- |
| Ctrl+backquote | Command palette |
| ? | Open or leave the keyboard shortcuts view |
| F7 | Open or raise Flows; close it when focused |
| F8 | Open or raise the Queue ([Inbox](../workspace/inbox.md)); close it when focused |
| F9 | Show Code's **Open** list; fold/unfold it in Code |
| F10 | Open or raise Board; close it when focused |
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
| F2 or F3 / F5 / F6 | Show or leave Code / Tasks / Library |
| F4 | Search files in Code |
| Alt+N | Open the New menu |
| Alt+Z / Alt+X | Previous/next agent or shell session, workers included |
| Alt+A / Alt+S | Previous/next open file (view, editor, search reader or diff) |
| Alt+1..9, Alt+0 | Show the Nth agent list session (0 is tenth) in the focused terminal pane; workers under another row have no number |

A shown screen takes focus (its list, or the search query). The Alt switches go to the
group's last active item, then cycle; if it is gone, they start at the first (next)
or last (previous) item.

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

With mouse reporting on, left-click selection on the live screen goes to the
application; hold Shift to select locally. In scrollback, selection and the wheel
stay local. At the live screen the wheel goes to a mouse-reporting application, else
scrolls history (primary screen) or sends Up/Down (alternate screen).
