# Board

**F10** opens Board. Enable one in **Project Edit → Boards** with a name and key
prefix; clearing **Enable board** hides it and keeps its cards. **Search cards**
(keys, titles, descriptions) and the assignee picker filter the board until you
switch boards.

A blank prefix is derived from the name, with a numeric suffix for a reserved name.
**Key prefix** in the toolbar renames it on every card, keeping card numbers. The
previous key opens the card until the next prefix change; the card ID always does.

## Organize work

The board's lists are `slopctl`'s columns. A list's **···** menu renames it, sets its
**Role** (Backlog, Ready, In progress, Review, Blocked or Done) or removes it when
empty. Roles tell land and agent briefings what a list is for, one list per role. New
boards start with all six; on older boards an Admin sets them.

- Drag headers and cards to reorder or move them; Escape cancels. On touchscreens use
  the grab handle; Shift+wheel scrolls across lists.
- In a card's window, **Assigned to** takes a user, agent or worker. Moving a card to
  Done does not touch its linked tasks.
- **Links** **+** attaches a worktree (registered checkouts, idle ones too; the link
  follows renames), a card (archived ones stay readable) or another kind. **Spawn
  worker** creates a linked task; select a linked task to open its feed.
- The **Feed** lists comments, moves and linked task updates, newest first; a repeated
  task update appears only with a new note. Admins edit or remove comments.
- Descriptions and comments render as Markdown. In their editors Enter adds a line,
  Ctrl/Cmd+Enter saves or posts, Escape cancels a description edit.
- Right-click a card to move, assign, prioritize, archive or delete it, or spawn a
  worker. Read-only boards and archives offer only **Open card**.

The **Tasks** sidebar tab (**F5**) lists every visible task, with or without a card.

## Archive cards

<a id="move-and-archive"></a>

Archive from the card window, its right-click menu, a Ctrl-click selection, or a list's
**Archive all cards…**. **Archived** in the toolbar lists archived cards, newest
first, under both filters. They keep all content and are read-only until **Restore**
returns them to the end of their list; Admins can still delete them. Removing a list
moves its archived cards to the first remaining list.

Removing a project archives its board. **Delete archive…** deletes it permanently.

## Work with an agent

An agent's **Permissions** set board access:

- **Read**: browse.
- **Write** (default): edit cards and columns, comment, link tasks.
- **Admin**: also delete cards, columns and comments, change key prefixes, set roles,
  delete archives.
- **Off**: no access; board selections are kept.

**Visible boards** defaults to **Agent's project**; selected boards are added and
follow renames and archival. An agent without a project sees only selected boards.

```sh
slopctl board show --assignee me
slopctl board card SW-42
slopctl board assign SW-42
slopctl board link SW-42 worktree WORKTREE
slopctl task delegate --card SW-42 AGENT review the change
slopctl worker spawn --card SW-42 --project PROJECT --template TEMPLATE review the change
slopctl board comment SW-42 Ready for review
slopctl board add-card Backlog Follow-up found in review --description-file notes.md --label bug --link card:SW-42
slopctl board move-card SW-42 Review
slopctl board archive SW-42 SW-43
slopctl board archive --column Done
slopctl board archive --older-than 4w --column Backlog
slopctl board show --archived --search "login" --since 4w
slopctl board restore SW-42 --column Review
```

`board show --archived` lists archived cards, newest first. It takes `--search TEXT`
(keys, titles, descriptions, labels, comments; also filters active lists),
`--since 2026-11-30` or `7d`, `--limit N`, `--assignee` and `--label`.
`board archive --older-than` takes a duration or date and compares the card's last
update: a comment, checklist change or feed-recorded edit, not reordering. `board card`
shows these times and opens archived cards. Cards with no recorded time are never
archived by age.

API clients read a board in one GET; see
[Project boards](../reference/api.md#project-boards). Boards live in
`<DATA>/boards.sqlite3`, with recent changes in `boards.sqlite3-wal`; back it up online
with the SQLite backup API.
