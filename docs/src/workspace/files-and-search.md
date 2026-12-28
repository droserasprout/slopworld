# Files and search

The **Code** screen (**F5**) lists the files of every checkout, searches them and shows Git
changes. The [Project filter](project-worktrees.md#browse-several-checkouts) decides which
checkouts you see.

## Browse and open files

Projects and checkouts start folded. Above them, **Files** lists every file of a checkout, and
**Git** lists its [changes and commits](review-changes.md). This device remembers your choice.

Choose **Files** and unfold a checkout. Click a file to read it, or right-click it (long-press
on touch) for **Edit** and the other actions. Markdown opens rendered; **View source** shows
the text.

**Save** or Ctrl/Cmd+S writes your edits. If an agent changed the file in the meantime, copy
your edits before you reload it.

- Files up to 8 MiB can be edited. A larger one opens read-only and shows its first 8 MiB.
- Rendered Markdown shows images from the project, not from the web.
- **Open in** lists desktop applications for the file, if the daemon runs on a desktop.
- You can turn on line numbers in [Settings](../customization/settings.md#appearance).

## Open a file by name

Open the command palette and type at least two letters of the file's name. Add a space and a
folder name to narrow it, as in `palette web`. Start with **/** to list only files.

The palette skips files that Git ignores. It finds hidden files only when Code shows them. A
file that cannot be displayed is selected in Code instead.

## Open files

**Open** in Code (**F9**) lists your open files, including those beside an agent. The next
file you open replaces the last one, unless you keep it: double-click its row or press
**Keep open**. A file you edit is kept. Middle-click a row to close it.

An open file follows changes on disk. An open diff does not; see [Change
review](review-changes.md#change-review).

## Manage files

Right-click a file or folder to rename it, remove it or copy its path. Folders, and a
checkout's heading while **Files** is on, also have **New file**, **New folder** and **Shell
here**. To run your own command on a file, add a [file action](library.md#file-actions).

## Search workspace text

Press **F8**, type a query and press Enter. Editing the query does nothing until you press
Enter again, but changing the checkout filter searches again at once. **Back to checkouts**
leaves the results.

These options are off by default:

| Option | Effect |
| --- | --- |
| **case** | Match upper and lower case. |
| **word** | Match whole words. |
| **regex** | Treat the query as a regular expression. |
| **gitignd** | Search files that Git ignores too. |
| **inc**, **exc** | Search only in, or skip, matching paths. Use globs such as `*.rs`, `src/**` or `*.{ts,tsx}`, or a directory name such as `notes`. If a path matches both, it is skipped. |

**inc** does not bring back ignored or hidden files. For those, turn on **gitignd** or show
hidden files.

Each checkout shows its first 100 matches. **Show N more matches** shows the rest.

## Incomplete results

Very large listings and searches are cut off, and the screen says so. Narrow the query or
the checkouts, or use a [host shell](../terminals/host-shells.md). A match in a very long
line shows "(line too long to preview)" with its file and line number.
