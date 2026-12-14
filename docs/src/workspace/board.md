# Board

Press **F10** to open Board. In **Project Edit → Boards**, check **Enable board**, enter its name and prefix, and click **Save**. Clearing the checkbox hides the board and preserves its cards for later. The picker lists enabled boards and archives. Type in **Search cards** to match keys, titles and descriptions as you type, or choose an assignee beside the board picker. The two filters work together and reset when you switch boards.

## Organize work

The board calls its columns lists; `slopctl` calls them columns. Click **Add another list**, enter a list name, and click **Add list**. Click **Add a card** at the foot of a list, type a title, and press Enter. Open **···** and choose **Rename list…** or **Remove empty list**. Drag a header to reorder lists. Click a card to open its details in a separate window. Drag the header by the card key to move the window or its lower-right corner to resize it. Drag the card to an insertion line to reorder it or move it into another list. Hold near an edge to scroll. Escape or a release outside the destination cancels a drag.

On a narrow screen, swipe across lists or vertically through cards. Tap a card to open its popup and **×** to return. Use the visible grab handle to pick up a card or header on touchscreens. A mouse wheel scrolls the pointed list, and Shift+wheel moves across lists. When the lists exceed the board width, drag the bottom scrollbar to reach them.

The **Feed** appears beside the card details, or below them on narrow screens. It shows comments, card moves, and linked task requests and status updates together, newest first. Hover over a relative time to see the exact date, time, and timezone. Use **Comments** for the conversation or **Status changes** for list transitions and task progress. Repeated task updates appear only when they add a new note. Press Enter or **Post** to send a card comment. Admins can open **··· → Edit comment**, revise the text, and press **Save**. The comment keeps its author and place in the feed. The same menu contains the removal action. Drag to select text, double-click a word, or triple-click a line. Click an active agent’s name or portrait to open its terminal.

Select a task under **Links** to open the feed fullscreen with task actions. Back returns to the card. Open the **Tasks** sidebar tab (**F5**) to browse all visible assignments, including tasks without a card. Select a task to read its feed. If several cards link to the task, use the card picker. A standalone task shows its own history. On the card, click **Spawn worker** to create a linked assignment. Admins can click **Delete card…** and confirm deletion.

Edit the title or description and use **Save** beside the changed field. **Assigned to** applies your choice of user, agent, worker, or **Unassigned**. To attach another resource, click **+** under **Links**, choose a kind, then type a value or select a suggestion. Press Enter or **✓** to attach it. Worktree suggestions show registered checkouts by name, including idle ones. Selecting a name attaches that worktree, and the link keeps its name when the worktree is renamed. Choose **card** to search visible cards by key or title. A link to an archived card stays readable and is marked archived. Click a saved card link to open its destination. Use **×** beside a link to detach it. The **List** dropdown moves the card within its board. Moving a card to Done leaves the linked assignments under their workers’ control. Close the popup with **×** or Escape to return to the same board position.

Right-click a card on the board to act on it without opening it: move it to another list, change its assignee or priority, spawn a worker, archive it, or delete it. Read-only boards and archives offer only **Open card**.

## Archive cards

Archive finished or shelved cards to clear the board without losing them. Click **Archive** in the card window or the card's right-click menu, or pick **Archive N cards** on a Ctrl-click selection. To clear a whole list, such as Done, open its **···** menu and choose **Archive all cards…**. An archived card keeps its key, description, checklist, links, pictures and feed.

Click **Archived** in the toolbar to list the board's archived cards, most recent first, with the list each one left. **Search cards** and the assignee filter narrow the list. Click a card to read it. An archived card accepts no changes until you click **Restore**, which returns it to the end of the list it left. Click **Archived** again to return to the lists. Admins can still delete an archived card. Removing a list moves its archived cards to the first remaining list.

## Work with an agent

A human can add a Review list and create a card. The agent can then run the following commands. Cards are named by key, and columns by name.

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

Agents read archived cards with the same commands. `slopctl board card` opens an archived card by its key. `slopctl board show --archived` lists archived cards, most recent first. Combine it with `--search TEXT` (keys, titles, descriptions, labels and comments), `--since 2026-11-30` or `--since 7d`, `--limit N`, `--assignee` and `--label`. `--search` filters the lists too.

```sh
slopctl board archive SW-42 SW-43
slopctl board archive --column Done
slopctl board show --archived --search "login" --since 4w
slopctl board restore SW-42 --column Review
```

Leaving the prefix blank on a new board generates one from the board name. Spaces and unsupported characters become separators, and a reserved name gets a numeric suffix. Click **Key prefix** in the toolbar to edit the prefix in place. Enter applies it to every card on the board, keeping each card’s number. Escape cancels. The previous key still opens the card until the next prefix change. The internal card ID always works. The agent’s **Permissions** template defaults to **Write** on **Agent’s project**. Open **Visible boards** and select individual boards to grant access to those boards too. The **Agent’s project** option follows the agent. Named selections follow their boards across renames and archival. An agent without a project sees only explicitly selected boards.

**Off** disables board access and preserves the selections. **Read** allows browsing. **Write** adds card and column edits, comments, and task linking. **Admin** also allows deleting cards, columns and discussion entries, changing key prefixes, and deleting archives. Task visibility, delegation, and worker spawning use their existing permissions.

The open board refreshes automatically. Read the comment and drag the card into Review. An API client can read the committed order and card details with a single GET. See the [API contract](../reference/api.md#project-boards).

## Move and archive

Move cards between lists on the same board. Each card retains its public key and internal ID. Removing a project archives its board for browsing. **Delete archive…** asks for separate confirmation and permanently deletes the archived board and any cards it still holds.

The daemon stores active and archived boards in one SQLite database at
`<DATA>/boards.sqlite3`. Recent changes may be in `boards.sqlite3-wal` beside it. For a consistent online backup, use the SQLite backup API.
