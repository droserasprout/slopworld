# Interface

The workspace has a sidebar, an active terminal or content view, and a top bar.

## Sidebar

Use the sidebar to switch sessions and browse project work; drag its grip to
resize it. Clicking the session already shown switches back to the one shown
before it. Session context menus open the [terminal](../terminals/terminal-interface.md)
and an [agent shell](../terminals/agent-shells.md).
**Tasks** (**F5**) is the global mailbox: filter assignments by status, direction,
or agent, and select a row to read its feed.
[Library](library.md) keeps reusable prompts, commands, and templates.
[Files and search](files-and-search.md) and [Git](review-changes.md) browse and
review checkouts.

The shared Project filter scopes the project-oriented views; Library has its own
filter. See [Browse checkouts](project-worktrees.md#browse-several-checkouts)
for Main and worktree selection. **View: Toggle Sidebar** in the palette hides
the panel.

**+** adds workspace items; the palette's **Add…** command offers the same choices.
In the palette, type to filter each level, use Up/Down to select, and press Enter
to open a submenu or launch an action. Escape returns one level, keeping the
previous search and selection; Backspace also returns when the search is empty.

On a phone or another narrow screen, the sidebar floats over the workspace; the
button at the left end of the top bar folds it away and back. When the on-screen
keyboard opens, the workspace shrinks to the space above it, and a terminal fits
its rows to that space so the prompt stays in view.

## Terminal

The active view shows a session terminal or content such as Settings and readers.
See [Input and panes](../terminals/terminal-interface.md) for terminal input and
split panes, and [Keyboard and mouse](../reference/keyboard-shortcuts.md) for all
shortcuts.

<a id="settings"></a>

## Top bar

The top bar shows the focused session or view, or the session count and daemon
status when nothing is open. Provider usage follows, then these buttons:

- the command palette;
- [Board](board.md), for shared project work (hide it with
  **Settings > Appearance > Workspace > Show board button**);
- the Jukebox menu;
- the gear, which opens [Settings](../customization/settings.md).

On a narrow screen, the **…** (Tools) button at the right end shows usage and these
buttons in a floating row.
