# Interface

## Agents

The sidebar lists agents and shells by name and terminal title; clicking the current one
returns to the previous. Type in **Filter agents** to find one by name, title or project.
Agents waiting for you come first, under **Needs you**; stopped ones are folded at the end
of their project. Drag the grip to resize; **View: Toggle Sidebar** hides the list.

A worker is indented under its parent and wears a hard hat in the parent's color; a
worker of a flow, or one whose parent is gone, wears a grey one. Workers show while their
parent or one of them is focused; otherwise the parent's row counts them. Click that line,
or press Left and Right, to fold them.

**New** (**Alt+N**) above the list starts an agent, a worker, a shell or a project. The
menu's first row picks the project, and starts at the focused agent's; **+** on a
project's heading opens the menu there. **Agent** lists your templates. Right-click a row
for its menu. While a menu is open, the key beside an item runs it.

## Command palette

The box in the top bar (**Ctrl+backquote**) finds, creates and runs. Empty, it lists the
focused agent's actions, who needs you, what to create and where to go. Type to search
everything, or start with a character to narrow it, as its tabs do:

- **@** agents and shells;
- **+** new agents, workers, shells and projects;
- **>** commands, recent ones first;
- **/** [files](files-and-search.md).

Enter opens, Escape goes back a level, as does Backspace on an empty search.

## Screens

The top bar opens screens over the terminals; a second click returns to them.

- **Queue** (**F8**): the [Inbox](inbox.md), and **Tasks** (**F5**), the global mailbox,
  filtered by status, direction or agent.
- [Board](board.md) (**F10**) and [Flows](flows.md) (**F7**).
- **Code** (**F2**): open files, [search](files-and-search.md), and every checkout with its
  [changes](review-changes.md) and files, scoped by the
  [Project filter](project-worktrees.md#browse-several-checkouts).
- [Library](library.md) (**F6**): prompts, commands and templates.

A file opened from a terminal goes beside it. **Open in Code** and **Beside AGENT** in its
header move it. Code's **Open** list holds both kinds.

## Terminal

Terminals share splits, with files beside them. A terminal's header names its agent or
shell and its title, and shows its workers' faces and states; click them to open one. **…**
or a right-click opens the agent's menu; drag the header to move the pane. A file's header
names the file and its checkout. See
[Input and panes](../terminals/terminal-interface.md),
[agent shells](../terminals/agent-shells.md) and
[Keyboard and mouse](../reference/keyboard-shortcuts.md).

<a id="settings"></a>

## Top bar

The screens, the [command palette](#command-palette), provider usage, the daemon's host,
the Jukebox and [Settings](../customization/settings.md). **Settings > Appearance >
Workspace** hides Board, usage or the Jukebox.

The dot beside the host is the connection. A lost one is spelled out, with **Reconnect**.
Click the host for its version, a hint or the shortcuts. A mark on its icon means a newer
client is ready: **Update available · Reload** is the menu's first row.

## Phone

A narrow screen shows one thing at a time. The bottom bar opens the Queue, the agent list,
Board and Flows; its middle button opens the command palette, which leads to the rest.
Running agents are one tap away in the strip under a terminal. The bars leave while the
on-screen keyboard is up. The agent list shows the daemon's host and connection; the top
bar only a lost one.
