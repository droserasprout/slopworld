# Interface

SlopWorld is a coding workspace. Its main parts are the sidebar,
active terminal or content view, and top bar.

## Sidebar

Select an agent and press T or choose **Terminal** from its context
menu. With the terminal window open, clicking a session switches to it.
Drag the grip to resize the sidebar.
Use the sidebar to switch sessions and browse project work. Session context menus
include access to an [agent shell](../terminals/agent-shells.md).
Open **Tasks** (**F5**) for the global mailbox. Filter assignments by status, direction, or agent, and select a row to read its feed.
[Library](library.md) keeps reusable prompts, commands, and templates.

The shared Project filter scopes project-oriented sidebar views. Library has an independent filter. See [Browse checkouts](../workspace/project-worktrees.md#browse-several-checkouts)
for Main and worktree selection. Use **+** to add workspace items and
**View: Toggle Sidebar** in the palette to hide the panel.

On a phone or another narrow screen, the sidebar floats over the workspace. Tap the
button at the left end of the top bar to fold it away, and tap it again to bring it back.
When the on-screen keyboard opens, the workspace shrinks to the space above it, and a
terminal fits its rows to that space so the prompt stays in view.

The palette's **Add…** command opens the same choices as **+**. Type to filter each
level, use Up/Down to select, and press Enter to open a submenu or launch an action.
Escape returns one level with the previous search and selection preserved;
Backspace also returns when the search is empty. The prompt shows the current path,
such as **Add › Agent**.

For step-by-step procedures, see [Files and search](../workspace/files-and-search.md)
and [Git](../workspace/review-changes.md).

## Terminal

The active view shows a session terminal or content such as Settings and readers.
See [Keyboard and mouse shortcuts](../reference/keyboard-shortcuts.md) for input,
selection, copy, paste, and help.

See [Input and panes](../terminals/terminal-interface.md) for terminal interaction,
split panes, and shell choices.

## Top bar

The top bar shows contextual session/title/state or agent-count/daemon status,
then provider usage and these buttons:

- the command palette;
- [Board](board.md), for shared project work (hide it with
  **Settings > Appearance > Workspace > Show board button**);
- the Jukebox menu;
- the gear, which opens Settings.

On a narrow screen, the **…** (Tools) button at the right end shows usage and these
buttons in a floating row.

## Settings

See [Settings](../customization/settings.md) for display behavior and when changes apply.
