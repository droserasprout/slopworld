# Files and search

**Code** (**F2**) lists files under **All files** of each checkout, and searches them. It
covers the checkouts selected in the
[Project filter](project-worktrees.md#browse-several-checkouts).

## Browse and open files

Right-click (long-press on touch) a file for **View** or **Edit**; Markdown also
has **View source**. **Edit** opens a pinned buffer; **Save** or Ctrl/Cmd+S
writes it. If the file changed on disk, copy your edits before reloading.

- Code panes take UTF-8 files and patches up to 8 MiB and keep line endings. A
  larger file opens read-only, showing its first 8 MiB.
- Rendered Markdown shows local resources inside the project, not remote or
  data-URL images.
- **Open in** lists associated applications where desktop integration exists.
- Line numbers: [Settings > Appearance > Code](../customization/settings.md#appearance).
  Reader keys: [Keyboard and mouse](../reference/keyboard-shortcuts.md).

Remote connections compress contents, diffs, listings and search results.

## Open a file by name

In the command palette, type two or more letters of a file name, optionally followed by a
space and a folder name (`palette web`). Start with **/**, or run **Files: Open File…**, to
list files only. Results come from the filtered checkouts, skip Git-ignored files, and
include hidden files when Code shows them. A file no reader can show is
selected in Code instead.

## Open files

Open files are listed under **Open** in Code, those beside an agent too; **F9** shows it. A newly
opened file replaces the previous preview: double-click its row or press **Keep open** to keep it,
middle-click to close it. Files and changes share readers; search has its own. Source
readers refresh on file changes; diffs do not (see
[Change review](review-changes.md#change-review)).

## Manage files

Folder menus offer **New file**, **New folder** and **Shell here**; file and folder
menus offer **Rename**, **Remove** and path copying. For your own commands on a
path, add a [file action](library.md#file-actions).

## Search workspace text

Press **F4**, enter a query and press Enter or **›**. **Back to checkouts** leaves the results. Editing the query does not search until
you submit; changing the checkout filter reruns the last search. Options, all off
by default:

- **case**: case-sensitive. **word**: whole words. **regex**: regular expression.
- **gitignd**: include Git-ignored files.
- **inc** / **exc**: include or exclude paths by glob (`*.rs`, `src/**`,
  `*.{ts,tsx}`) or directory name (`notes`, at any depth). Exclusions win.
  Toggling a filter reruns a non-empty query; one turned off keeps its text.
  Includes respect **gitignd** and the hidden-file setting.

Each checkout lists its first 100 matches; **Show N more matches** at its end lists the rest.

## Incomplete results

Listings and searches are bounded. When truncated, narrow the query or
checkouts, or use a [host shell](../terminals/host-shells.md). A match on a very
long line is shown as "(line too long to preview)" with its file and line number.
