# Settings apply boundaries

[Profile preferences](mod-settings.md), daemon settings, and RimWorld preferences
have separate lifetimes. Profile controls usually apply live and flush after a quiet
period or on close. UI scale applies on slider release so its target stays stable;
`UnlockUIScale` bypasses vanilla's low-resolution reset. `UiScaleDrag` retains the
pending value independently of native control state and applies it on reported
release or when the button is up after capture is lost. A reported release uses
its final pointer sample.

Browser settings omit the desktop VSync toggle. The RimWorld page
keeps its disclaimer, build information, and links but omits vanilla option sections.
These visibility decisions belong to the mod pages through `ClientPlatform.IsBrowser`.

Audio volumes apply live to RimWorld preferences. The Audio page saves pending
changes after the mouse is released and on teardown; the embedded Settings view
does not run the vanilla options dialog's close lifecycle.
Daemon radio output on the same page uses the endpoint-scoped Save/Discard draft;
its device catalog is a refreshable snapshot and never controls native game audio.
The output status appears only when the snapshot reports an open radio device;
an absent active device does not mean routing is unavailable.
`OptionLabels.Auto` owns the shared `Auto (detected option)` label format; callers
supply detection results and omit the suffix while the result is unknown.

Daemon pages keep independent drafts scoped by page and endpoint. Save only changed
fields; acknowledgements accept submitted values while preserving newer edits.
Reload merges unedited fields and reports conflicts; Discard takes remote values.
One save cannot reload another page. Endpoint changes clear config paths, failed
reload retains raw text, and stale replies cannot replace newer outcomes. Save replies
settle the captured draft even after navigation to another endpoint. Shared refreshes
require the saved endpoint to remain current; UI callbacks also require the current page.

`DaemonConfigEndpoint` resolves once per synchronous draw, including preparation;
transport/callback guards still check the live endpoint. Effective previews come
from the daemon. See [client](mod-client.md) and [configuration](daemon-config-stores.md).
Each editor retains its resolved preview layout by reply identity, width, and text
metrics. Preview replies are immutable after publication. Logical lines are separate
rows, and only visible rows draw on repaint; scrolling must not remeasure or emit
the entire settings document.

Code appearance keeps a local Save/Discard draft. When commands change with the theme,
commit profile preferences after daemon acceptance. [Reader replacement](mod-file-readers.md)
preserves pins/bindings and retains old readers on failure.

Preset drafts survive selection changes and never mutate the shared catalog. Explicit
reload replaces them. Preserve raw text and whitespace; daemon-normalized lists are
projections. Missing parents/cycles must leave entries visible in the hierarchy.

Binary probes share a generation across host and daemon environments. Storage scans
publish shallow inventory before sizes and reject replies after refresh/disposal.
Failure preserves navigation; unknown sizes are not zero. Selection follows stable
kind/key. The application measures item sizes with bounded concurrent filesystem walks;
both shallow and measured inventory are read-only. See `BinaryDiscoveryTests` and
`StorageLoadStateTests`.

`SettingsLayout` owns page geometry. `SettingsPreviewGeometry` owns the pure placement
for pinned and stacked settings previews; the form owns scrolling and measured content
height. Measurement cannot invoke controls or setters.
`OptionsView.Band` owns the shared width cap and side margins for workspace and
main-menu Settings, including the category rail.
[Chrome](mod-ui-chrome.md), [focus](ui-focus.md), and [dialogs](mod-ui-windows.md) own
shared mechanics. User choices belong to [Settings](../docs/src/customization/settings.md).

## TypeScript client

Daemon settings share the accepted config resource, with a separate draft for each
page or preset. The desktop bridge binds HTTP requests to the same descriptor as
the live socket and supplies an opaque endpoint identity. A different endpoint
clears draft values. Reconnecting to the same descriptor keeps them.

The existing profile importer preserves theme, highlighter, station, and usage
icon IDs. Custom theme files still need to be imported on the corresponding
Appearance page. The mod's sidebar layout does not correspond to the web tree's
panes. Import maps the sidebar tab, visibility, width, project folds, open-file
fold, and hidden/ignored and agent-state filters. The project filter
(`sidebarFilter`) names projects; the import handler resolves those names to the
IDs the client filter keeps, from the configuration it reads inside the import
operation, and drops names without a project. It omits the game-only
open-file split ratio (`sidebarFilesOpenFraction`), the mod's checkout choices
(`sidebarWorktrees`, browser-local in the client), and
`commandPaletteHistory`, which contains a different command inventory.

`autoConnect` is specific to a game that can run independently of the daemon.
`statusbarGM`, `cursor`, `cursorGrayscale`, `temperatureUnit`,
`ecoMode`, `ecoDim`, `displayMode`, `foregroundFps`, `vsync`, and
`visualEffects` refer to game interfaces or rendering. They are omitted.
RimWorld KeyPrefs are stored separately and do not use web shortcut IDs.

Reset removes web preference overrides by key. Legacy sparse device documents
still inherit imported settings until the device saves its first complete snapshot.
Daemon form resets edit the draft using the defaults in config metadata. The sidebar
owns its width through the edge handle and persists it in the device overlay.
The About inventory comes from `just generate-client-attributions`.
