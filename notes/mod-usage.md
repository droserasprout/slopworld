# Mod usage boundary

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`Client/Usage/UsageInfo.cs` anchors row ages and reset countdowns to each provider's
last-good poll. Repeated snapshots of the same poll retain the monotonic anchor;
the aggregate failure timestamp does not replace it.

`UI/Settings/UsagePage.cs` merges configured catalog rows and discovered windows.
Unedited discovered rows remain display-only; editing creates a saved override.
The profile's global statusbar visibility defaults on; daemon polling defaults off.
The statusbar requires global visibility and an enabled daemon row. Missing provider
credentials remove its rows without removing the settings catalog. Visibility does
not change polling, and there are no per-row visibility preferences.

`UI/Usage/UsageReadout.Icons.cs` owns fixed default resource icons for built-in rows.
Profile icon choices override these defaults; discovered rows use the remaining
fallback pool without claiming built-in or explicitly chosen icons.

[Daemon usage](daemon-usage.md) owns polling and resolved applicability, while
[Settings](ui-settings.md) owns draft/save lifetimes.
