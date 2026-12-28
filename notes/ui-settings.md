# Settings apply boundaries

`web/src/views/settings/` owns the Settings pages. Web preferences, daemon settings and the
device overlay have separate lifetimes. [Settings](../docs/src/customization/settings.md)
documents the choices.

## Daemon settings

All pages share the accepted config resource, and each page or preset has its own draft. The
daemon supplies effective previews. See [configuration](daemon-config-stores.md).

- Save only the changed fields. The acknowledgement accepts the submitted values and keeps
  newer edits.
- A reload merges the fields that were not edited and reports conflicts. Discard takes the
  remote values. Saving one page cannot reload another.
- A failed reload keeps the raw text, and a stale reply cannot replace a newer outcome.
- A different endpoint clears draft values and config paths; reconnecting to the same one
  keeps them. The desktop bridge binds HTTP requests to the endpoint descriptor of the live
  socket and supplies an opaque identity for this.

Preset drafts survive a change of selection and never change the shared catalog; only an
explicit reload replaces them. Keep raw text and whitespace, since the lists that the daemon
normalizes are projections. Entries with a missing parent or in a cycle must stay visible in
the hierarchy.

## Appearance

There are two theme slots, `uiThemeDark` and `uiThemeLight`, and `colorMode` picks one.
**The active slot alone decides light or dark:** `data-theme`, the terminal canvas and
CodeMirror all follow it, and nothing infers it from a palette's colors.

A palette may declare its `appearance`. Each slot lists its own palettes, untagged ones and
its current choice, and an import fills the slot it declares. A missing theme falls back to
the slot's default. The terminal matches the UI theme unless it names its own.

## Code panes

Code panes (`web/src/views/readers/`) are the only readers of files, diffs and search
results. They read through the scoped file and Git routes and highlight in the client, with
one Lezer `tagHighlighter` that Markdown fences share. A diff parses the old and new side of
each hunk apart, with the grammar of its file (`patchHighlight.ts`). Settings stores only
the line-number preference for them.

- A pane keeps its file's line separator.
- A pane with unsaved edits registers a close guard, and replacing it opens a new tab
  instead.
- When the reload of an editable file fails, the pane keeps its buffer, undo history and
  save baseline.

## Other pages

- **Storage** publishes a shallow inventory before the sizes. An unknown size is not zero.
- **Reset** removes web preference overrides by key. The sidebar's width lives in the device
  overlay and belongs to its edge handle.
- **About** comes from `just generate-client-attributions`
  ([attribution](core-attribution.md)).
