# Sidebar navigation

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`SidebarTabRegistry` owns the fixed six-tab catalog, navigation/cleanup order, stable
persisted IDs, capabilities, and lookup. Each `SidebarTabDefinition` holds its callbacks;
`Sidebar` binds game-owned behavior. Persist IDs,
never enum positions/rows. Unknown tabs fall back to Agents.

The Tasks tab reads the task mailbox independently of card links and requests polling while visible. Task rows open the shared fullscreen feed.

Every tab reserves its action row so switching keeps body height stable. Drawing,
input, and tooltips share full-height targets; targets exclude the resize grip.
Navigation/folds/filter menus activate on press, refresh actions on release.

`AgentStatusSelection` shares sidebar/palette filtering. Explicit none remains
distinct from All. Shells selects host and non-worker temporary terminal rows independently
of Active/Idle/Down; workers retain agent-status filtering. `SidebarViewHistory` stores semantic locations, distinguishing
templates from ordinary library items even with matching names. Resolve against the
current catalog; stale targets may select a tab without a row.

Tab changes close menus and local input while preserving readers. Reselection
refreshes without repeating close/enter transitions. See [readers](mod-file-readers.md),
[Search](mod-ui-search.md), [browse scopes](mod-ui-browse-scopes.md), and
[Library](mod-ui-library.md).

`CreationActions` owns the shared creation tree, lazy template/project choices, and
launch callbacks. The sidebar's **+** menu and the palette's **Add…** command
adapt that tree to their own rows. Worker and host-shell choices respect the shared
project filter. Palette submenus retain parent searches and
selection while descending and returning through breadcrumbs.

Palette Git commands enumerate enabled checkout scopes and retain scope keys through
execution; stale or unavailable selections cannot fall back to a project's main checkout.
Task status menus resolve the current incoming, nonterminal record both when opening
choices and when submitting. Cancellation uses the shared `TaskInfo.CanCancel` policy.

Start with [tab definitions](../mod/Source/SlopWorld/UI/Sidebar/SidebarTabDefinition.cs),
[history](../mod/Source/SlopWorld/UI/Sidebar/SidebarViewHistory.cs), and
[tab tests](../mod/Tests/SidebarTabTests.cs).
