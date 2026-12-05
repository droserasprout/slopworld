# UI Library

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`UI/Views/Library/` owns rows and actions. Deferred actions retain typed identity and
availability from catalog snapshots; selection survives filtering. The list viewport
excludes search/details for scrolling and hit testing.

Library's project filter is independent of sidebar filters and applies only to
Projects/Worktrees. All includes future projects; explicit empty selection stays
distinct. Preset categories show user definitions/overrides; system entries stay in
Settings.

`WorktreeInventory` owns requests, retained snapshots, and errors. Refresh/filter
changes invalidate delayed replies; failure retains successful rows. The daemon
supplies Main and readiness state. Shared root-only transport does not imply shared
filter or selection lifetime with the sidebar.
Worktree mutation callbacks invalidate Library's inventory when the request settles,
including failures that may have changed daemon state, so an earlier refresh cannot
keep a removed checkout or an old name.

Editors use `DialogSubmitState` for save admission/retry, disabling fields while saving.
Placeholders never become editable values. See [daemon library](daemon-library.md),
[templates](mod-agent-templates.md), and [navigation](mod-sidebar-navigation.md).
User interactions belong to [Library](../docs/src/workspace/library.md).
