# Interface

The window has three parts: the agent list on the left, the terminals next to it, and a top
bar that opens everything else.

## Agents

The list shows your agents and shells by project, each with its name and terminal title.
Click one to open its terminal. Click it again to go back to the previous one. Right-click a
row for everything else you can do with it.

Agents that wait for you move to the top, under **Needs you**. Stopped ones are folded at
the end of their project. **Filter agents** finds one by name, title or project.

Workers sit under the agent that started them and wear a hard hat in its color. They show
while you are working with that agent or one of its workers. Otherwise the agent's row
counts them; click the count to unfold it. A grey hat means that a [flow](flows.md) started
the worker, or that its parent is gone.

**New** above the list (**Alt+N**) starts an agent, worker, shell or project. The first row
of its menu says in which project, and changes it. The **+** on a project's heading opens
the same menu for that project.

Drag the list's edge to resize it, or hide it with **View: Toggle Sidebar** in the command
palette.

## Command palette

**Ctrl+backquote**, or a click on the box in the top bar, opens the palette. It finds
agents, files and commands. Before you type, it offers what you are likely to want next:
actions for the current agent, agents that need you, and things to create.

Start with a character to narrow the search:

| Start with | To find |
| --- | --- |
| **@** | agents and shells |
| **+** | things to create |
| **>** | commands |
| **/** | [files](files-and-search.md) |

Escape goes back a level, and so does Backspace when the box is empty.

## Screens

The top bar opens screens over the terminals. Click the same button again to return.

| Screen | Key | What it is for |
| --- | --- | --- |
| [Queue](inbox.md) | **F8** | Questions and alerts waiting for you. Its **Tasks** tab (**F5**) lists the tasks agents work on. |
| [Board](board.md) | **F10** | Cards for planned and current work. |
| [Flows](flows.md) | **F7** | Automated processes and their runs. |
| Code | **F2** | [Files, search](files-and-search.md) and [Git changes](review-changes.md) in every checkout. |
| [Library](library.md) | **F6** | Saved prompts, commands and agent templates. |

The top bar also has provider usage, the Jukebox and
[Settings](../customization/settings.md). You can hide the Board, usage and Jukebox buttons
under **Settings > Appearance > Workspace**.

## Terminal

Terminals can share the window in splits, with files beside them. The header of each names
the agent and shows the faces of its workers; click a face to open that worker. Drag the
header to move the pane, or open the agent's menu with **…**.

A file you open from a terminal appears beside it. **Open in Code** in the file's header
moves it to the Code screen, and **Beside AGENT** moves it back.

[Input and panes](../terminals/terminal-interface.md) has the details, and [Keyboard and
mouse](../reference/keyboard-shortcuts.md) lists every shortcut.

<a id="settings"></a>
<a id="top-bar"></a>

## Connection

The top bar names the daemon's host, and its color shows the connection. When the connection
is lost, the bar says so and offers **Reconnect**. Click the host to see the version.

After an update, a mark appears on the host's icon. Open its menu and choose **Update
available · Reload**.

## Phone

A narrow screen shows one thing at a time. The bottom bar opens the Queue, the agent list,
the Board and Flows, and its middle button opens the command palette. A strip under each
terminal switches between running agents.

The bars hide while the on-screen keyboard is up. The daemon's host is at the top of the
agent list.
