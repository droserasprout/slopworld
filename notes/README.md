# Developer notes

Notes explain ownership, boundaries between components, and constraints that are hard to
discover in code. Start with the maps in [AGENTS.md](../AGENTS.md), then follow focused
links to source and tests. The [book](../docs/src/SUMMARY.md) owns user instructions; [human
documentation](docs-human-docs.md) explains that boundary.

## What belongs in a note

- Keep one subject per note and start the filename with the subject area.
- Put each fact in one note and link to it from the others.
- Link to source or the book instead of copying file inventories, defaults, controls or
  procedures. An explanation of one module belongs in that module's `//!` header.
- Describe current behavior. Git and the board own history, so leave out card numbers,
  replaced designs and dated measurements.
- Delete stale or duplicate notes rather than archiving them.

## How to write one

Open with what the subject is and who owns it, then give the rules, then the traps. Write
full sentences with one idea each, in short paragraphs under headings. State the constraint
and the reason for it: a reader who knows only what the code does can read the code. Do not
cut to a size target, because that produces clauses nobody can parse.

## Plans

Keep unfinished plans in `priv/notes/` with a `plan-` filename. Each needs the problem,
completion requirements, and one `Status:` line near the title: `proposed`, `approved`,
`wip`, `implemented`, `reviewed`, or `human approved`. Retain a plan through review and
merge, then move lasting guidance to focused notes and delete the plan in a worktree.
