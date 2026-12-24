# Settings apply boundaries

`web/src/views/settings/` owns the Settings pages. Web preferences, daemon settings and
the device overlay have separate lifetimes. User choices belong to
[Settings](../docs/src/customization/settings.md).

In a pane too narrow for the list beside the page, a container query in `settings.css` turns
the list into a strip under the page, and search results cover the page until one is picked.

Daemon settings share the accepted config resource, with a separate draft for each
page or preset. Save only changed fields; acknowledgements accept submitted values
while preserving newer edits. Reload merges unedited fields and reports conflicts;
Discard takes remote values. One save cannot reload another page. Failed reload
retains raw text, and stale replies cannot replace newer outcomes. Effective previews
come from the daemon. See [configuration](daemon-config-stores.md).

The desktop bridge binds HTTP requests to the same descriptor as the live socket and
supplies an opaque endpoint identity. A different endpoint clears draft values and
config paths. Reconnecting to the same descriptor keeps them.

Daemon radio output on the Audio page uses the endpoint-scoped draft; its device
catalog is a refreshable snapshot. The output status appears only when the snapshot
reports an open radio device; an absent active device does not mean routing is
unavailable.

Preset drafts survive selection changes and never mutate the shared catalog. Explicit
reload replaces them. Preserve raw text and whitespace; daemon-normalized lists are
projections. Missing parents/cycles must leave entries visible in the hierarchy.

Appearance has two UI theme slots, `uiThemeDark` and `uiThemeLight`; `colorMode` (dark,
light, system) picks one. The active slot alone decides light or dark: `data-theme`, the
`appearance` value that the terminal canvas and CodeMirror follow, and CodeMirror's
fallbacks. Nothing infers it from a palette's colors. A UI palette may declare
`appearance` (dark or light, SW-677): each slot's dropdown lists its own and untagged
palettes plus its current choice, and an import fills its declared slot. A missing theme
falls back to the slot's default (SlopWorld Moss, Adwaita Light). The terminal matches
the active UI theme unless it names its own. `theme.css` holds the two defaults' tokens
for first paint.

Storage scans publish shallow inventory before sizes and reject replies after
refresh or disposal. Failure preserves navigation; unknown sizes are not zero.
Selection follows stable kind/key. Inventory is read-only.

Reset removes web preference overrides by key.
Daemon form resets edit the draft using the defaults in config metadata. The sidebar
owns its width through the edge handle and persists it in the device overlay.
The About inventory comes from `just generate-client-attributions`.

Appearance > Code stores only the line-number preference. Code panes
(`web/src/views/readers/`) are the only file, diff and search readers; they read through
the scoped file and Git routes and highlight in the client with one Lezer
`tagHighlighter` shared with Markdown fences. A diff parses the old and new side of each
hunk apart, with its file's grammar (`patchHighlight.ts`). Each pane keeps its file's line separator.
A pane with unsaved edits registers a close guard; replacing it opens a new tab instead.
A failed reload of the same editable file retains its buffer, undo history and save baseline.
Edit config.toml is a dialog: its `DraftEditor` registers with the dialog frame
(`ui/kit/draftGuard.ts`), so Escape or the close cross asks before dropping edits.
