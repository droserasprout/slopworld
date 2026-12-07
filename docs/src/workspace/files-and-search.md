# Files and search

Use **Files** to browse a checkout and **Search** to find text across checkouts.
Both use the shared **Project** filter. Enable the Main checkout or worktrees you
want to inspect; see [Browse several checkouts](project-worktrees.md#browse-several-checkouts).
Changing this filter does not move an agent to another checkout.

## Browse and open files

1. Open **Files**, expand a project and checkout, then expand its folders.
2. Right-click a file and choose **View** to read it or **Edit** to open a text editor.
3. For Markdown, use **View** for the rendered reader or **View in pager** for source.

Images open in the native reader. Text pagers and editors run on the daemon host;
they do not use an agent's private state. Configure the editor under
**Settings > Commands > Defaults**, and the pager and syntax highlighter under
[Settings > Appearance > Code](../customization/settings.md#appearance).

Where desktop integration is available, **Open in** lists associated applications.
Choose **Other** to select another application. See
[Keyboard and mouse](../reference/keyboard-shortcuts.md) for reader navigation.

Rendered Markdown can display local resources within the project scope, but
does not load remote images or images embedded as data URLs.

## Open files

Open files appear in the **Open** section of the Agents tree. Press **F9** to fold
or unfold that section; folding it keeps your files open.

Opening a file uses a replaceable preview. Double-click its row in the **Open**
section to keep it open before opening another file; middle-click the row to close it.
Files and Git share readers, while Search has its own. Source readers refresh
when file changes are detected, including pinned readers. For updated diffs,
see [Change review](review-changes.md#change-review).

## Manage files

A folder's context menu offers **New file**, **New folder**, and **Shell here**.
File and folder menus offer **Rename**, **Remove**, and path-copying actions.
These actions affect the selected checkout. Open **Git** afterward to review
changes to tracked files.

For reusable commands on a selected path, create a
[Library file action](library.md#file-actions).

## Search workspace text

1. Enable the checkouts you want in the Project filter and open **Search**.
2. Enter a query. Click **case** for case-sensitive matching, **word** for whole
   words, **regex** for a regular expression, or **gitignd** to include files
   ignored by Git. All options start off; their text and underline highlight
   when selected.
3. Toggle **inc** or **exc** to show include or exclude path filters. Enter a glob
   such as `*.rs`, `src/**`, or `*.{ts,tsx}`, or a directory name such as `notes`
   to search its contents at any depth. Exclusions win when both filters match.
   Toggling either filter applies it immediately when the query is non-empty.
   Turning a filter off keeps its text but leaves it out of the search.
   Include filters still respect the **gitignd** option and hidden-file setting.
4. Press Enter in any search field or click **›** to submit.
5. Expand the project, checkout, and file groups, then select a match to read it.
   Use its context menu to edit the file.

Editing the query does not search until you submit it. Changing the checkout
filter reruns the last submitted query and options. The groups distinguish files
with the same relative path in different checkouts.

## Incomplete results

Directory listings and search results are bounded. If the view reports truncation,
the visible entries are only part of the result. Narrow the search query or select
fewer checkouts. Use a [host shell](../terminals/host-shells.md) when you need a complete
listing or a more specialized search.

To try the browser editor, enable **Use CodeMirror for View, Diff and Edit** under
**Settings > Appearance > Code** and save the setting. Open a source file or a
search result to view highlighted text. **Diff** displays the selected Git patch.
**Edit** opens a pinned buffer. Use **Save** or Ctrl/Cmd+S to write it back.
If the file changed on disk, copy the edits you want to keep before reloading.
The trial accepts UTF-8 files and unified patches up to 512 KiB.
