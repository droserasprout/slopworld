# Board

The board (**F10**) holds cards for planned and current work. You and your agents use the
same one: an agent can take a card, comment on it and move it along.

To turn it on, edit the project, open **Boards**, enable it and enter a name and a key
prefix. With the prefix `SW`, cards are called `SW-1`, `SW-2` and so on. If you leave the
prefix blank, it comes from the name. Turning the board off hides it and keeps the cards.

## Organize work

Drag cards between lists, and lists by their headers. On a touchscreen, use the grab handle.
Shift and the mouse wheel scroll sideways. **Search cards** and the assignee picker above
the board filter it.

Click a card to open it:

- **Assigned to** takes you, an agent or a worker.
- **Links** connects the card to a worktree, another card or something else. **Spawn
  worker** starts a worker on the card and links its task.
- The **Feed** shows comments, moves and the progress of linked tasks, newest first.
- The description and comments are Markdown. Ctrl/Cmd+Enter saves, and Escape cancels an
  edit of the description.

Right-click a card to move, assign, prioritize, archive or delete it without opening it.

### Lists and roles

A list's **···** menu renames it, removes it once it is empty, and sets its **Role**:
Backlog, Ready, In progress, Review, Blocked or Done. The role tells SlopWorld and the
agents what the list is for, whatever you call it. [Landing](review-changes.md#land), for
example, moves cards to the list with the Done role. Each role belongs to one list. New
boards come with all six.

Moving a card to Done does not finish its tasks. **Tasks** in the Queue (**F5**) lists all
tasks, with or without a card.

### Key prefix

**Key prefix** in the toolbar changes the prefix of every card and keeps the numbers. The
previous key still opens the card until you change the prefix again.

## Archive cards

<a id="move-and-archive"></a>

Archive finished cards to clear the board: from the card, its right-click menu, a selection
made with Ctrl-click, or **Archive all cards…** in a list's menu.

**Archived** in the toolbar lists them, newest first. An archived card keeps everything but
cannot be edited until you **Restore** it, which puts it at the end of its list. If you
remove a list, its archived cards move to the first remaining one.

Removing a project archives its board. **Delete archive…** deletes that board for good.

## Work with an agent

An agent's **Permissions** decide what it can do with boards:

| Access | Allows |
| --- | --- |
| **Off** | Nothing. |
| **Read** | Reading cards. |
| **Write** (default) | Editing cards and lists, commenting, linking tasks. |
| **Admin** | Also deleting cards, lists and comments, editing others' comments, deleting archives, and changing key prefixes and roles. |

**Visible boards** is **Project** for the board of the agent's own project, or **All** for
every board. An agent without a project sees none with **Project**.

Agents use the board through `slopctl`, and you can too. It calls lists columns.

```sh
slopctl board show --assignee me
slopctl board card SW-42
slopctl board assign SW-42
slopctl board comment SW-42 Ready for review
slopctl board move-card SW-42 Review
slopctl board link SW-42 worktree WORKTREE
slopctl board add-card Backlog Follow-up found in review --description-file notes.md --label bug --link card:SW-42
```

Give the card to another agent, or to a new worker:

```sh
slopctl task delegate --card SW-42 AGENT review the change
slopctl worker spawn --card SW-42 --project PROJECT --template TEMPLATE review the change
```

Archive and find old cards:

```sh
slopctl board archive SW-42 SW-43
slopctl board archive --column Done
slopctl board archive --older-than 4w --column Backlog
slopctl board show --archived --search "login" --since 4w
slopctl board restore SW-42 --column Review
```

`--older-than` and `--since` take a duration such as `7d` or a date such as `2026-11-30`.
Age counts from the last comment, checklist change or edit; moving a card within its list
does not count. Cards without a recorded time are never archived by age. `board show` also
takes `--limit N` and `--label`, and `--search` looks in keys, titles, descriptions, labels
and comments.

API clients can read a whole board in one request; see [Project
boards](../reference/api.md#project-boards). Boards are stored in `<DATA>/boards.sqlite3`.
[Backup and recovery](../maintenance/backup-and-recovery.md) says how to copy it safely.
