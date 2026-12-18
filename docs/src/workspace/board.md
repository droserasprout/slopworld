# Board

Press **F10** to open Board. In **Project Edit → Boards**, check **Enable board**, enter its name and prefix, and click **Save**. Clearing the checkbox hides the board and preserves its cards. The picker lists enabled boards and archives. **Search cards** matches keys, titles and descriptions as you type; the assignee picker beside the board picker narrows further. Both filters reset when you switch boards.

Leaving the prefix blank generates one from the board name. Spaces and unsupported characters become separators, and a reserved name gets a numeric suffix. Click **Key prefix** in the toolbar to edit the prefix in place; Enter applies it to every card, keeping each card’s number, and Escape cancels. The previous key still opens the card until the next prefix change, and the internal card ID always works.

## Organize work

The board calls its columns lists; `slopctl` calls them columns. Click **Add another list**, enter a name, and click **Add list**. Click **Add a card** at the foot of a list, type a title, and press Enter. A list's **···** menu offers **Rename list…**, **Role** and **Remove empty list**. A role (Backlog, Ready, In progress, Review, Blocked or Done) tells land and agent briefings what the list is for; at most one list holds each role, and its header shows a small role chip. New boards start with all six; on an older board an Admin sets them. Drag a header to reorder lists, or drag a card to an insertion line to reorder it or move it to another list. Hold near an edge to scroll. Escape or a release outside the destination cancels a drag.

On a narrow screen, swipe across lists or vertically through cards, and tap a card to open it. On touchscreens, pick up a card or header by its grab handle. A mouse wheel scrolls the list under the pointer, and Shift+wheel moves across lists.

Click a card to open it in a separate window. Drag the header by the card key to move the window, or its lower-right corner to resize it. Close it with **×** or Escape to return to the same board position.

Edit the title or description and use **Save** beside the changed field. **Assigned to** takes a user, agent, worker, or **Unassigned**. The **List** dropdown moves the card within its board. Moving a card to Done leaves the linked assignments under their workers’ control. Admins can click **Delete card…** and confirm.

To attach a resource, click **+** under **Links**, choose a kind, then type a value or select a suggestion, and press Enter or **✓**. Worktree suggestions show registered checkouts by name, including idle ones; the link keeps its name when the worktree is renamed. Choose **card** to search visible cards by key or title; a link to an archived card stays readable and is marked archived. Click a saved link to open it, or **×** beside it to detach it. **Spawn worker** creates a linked assignment.

The **Feed** sits beside the card details, or below them on narrow screens. It shows comments, card moves, and linked task requests and status updates, newest first; hover a relative time for the exact date and time. Filter it to **Comments** or **Status changes**. Repeated task updates appear only when they add a new note. Press Enter or **Post** to comment. Admins can edit or remove a comment from its **···** menu; an edited comment keeps its author and place. Click an active agent’s name or portrait to open its terminal.

Select a task under **Links** to open its feed fullscreen with task actions; Back returns to the card. The **Tasks** sidebar tab (**F5**) lists all visible assignments, including tasks without a card. If several cards link to a task, use its card picker.

Right-click a card on the board to move it, change its assignee or priority, spawn a worker, archive it, or delete it without opening it. Read-only boards and archives offer only **Open card**.

## Archive cards

<a id="move-and-archive"></a>

Archive finished or shelved cards to clear the board without losing them. Click **Archive** in the card window or the card's right-click menu, or pick **Archive N cards** on a Ctrl-click selection. To clear a whole list, such as Done, choose **Archive all cards…** from its **···** menu. An archived card keeps its key, description, checklist, links, pictures and feed.

Click **Archived** in the toolbar to list the board's archived cards, most recent first, with the list each one left; the search and assignee filters apply. An archived card accepts no changes until you click **Restore**, which returns it to the end of the list it left. Admins can still delete it. Removing a list moves its archived cards to the first remaining list.

Removing a project archives its board for browsing. **Delete archive…** asks for separate confirmation, then permanently deletes the archived board and any cards it still holds.

## Work with an agent

An agent's **Permissions** template sets its board access. **Read** allows browsing. **Write**, the default, adds card and column edits, comments, and task linking. **Admin** also allows deleting cards, columns and discussion entries, changing key prefixes, setting list roles, and deleting archives. **Off** disables access and keeps the board selections. Task visibility, delegation, and worker spawning use their own permissions.

**Visible boards** defaults to **Agent’s project**, which follows the agent. Select individual boards to grant access to them too; these selections follow their boards across renames and archival. An agent without a project sees only the boards selected explicitly.

Agents name cards by key and columns by name:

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
```

`slopctl board card` also opens an archived card by its key. `slopctl board show --archived` lists archived cards, most recent first; combine it with `--search TEXT` (keys, titles, descriptions, labels and comments), `--since 2026-11-30` or `--since 7d`, `--limit N`, `--assignee` and `--label`. `--search` filters the lists too. `slopctl board archive --older-than 4w` (or a date) archives the board's cards last updated before then, or only those of `--column`; `slopctl board card` shows when a card was created and updated. Comments, checklist changes and every edit the activity feed records count as updates; reordering a card within its list does not. Cards from before these times took them from their history, and those without any show none and are never archived by age.

```sh
slopctl board archive SW-42 SW-43
slopctl board archive --column Done
slopctl board archive --older-than 4w --column Backlog
slopctl board show --archived --search "login" --since 4w
slopctl board restore SW-42 --column Review
```

The open board refreshes automatically when agents change it. An API client can read the committed order and card details with a single GET; see the [API contract](../reference/api.md#project-boards).

The daemon stores active and archived boards in one SQLite database at
`<DATA>/boards.sqlite3`. Recent changes may be in `boards.sqlite3-wal` beside it. For a consistent online backup, use the SQLite backup API.
