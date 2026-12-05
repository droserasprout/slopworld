# Settings and dialogs

> `UI/Settings` and `UI/Dialogs` were deleted on 2026-12-05; `web/src/views/settings/` and `web/src/ui/kit/` own them. `ModOptions` remains with the game layer.

`ModOptions` owns Settings navigation and lazily retained page instances.
Apply behavior belongs to [Settings](ui-settings.md).

In-game Options uses an embedded content host; the main menu uses a real dialog.
Embedded drawing must clean up GUI groups after exceptions. Dialogs above a terminal
host need Super-layer promotion: `OpenOverPane` applies it, and `ChromeDialogs`
also promotes added dialog-layer windows. [Workspace panels](mod-workspace-panels.md)
own retained content lifetime.

Alerts scroll their message inside a capped viewport with a fixed action footer.
Optional alert checkboxes stay above the footer while the message scrolls; callers
own the choice's apply and persistence timing.
Shared text-dialog notes measure and draw through the same native wrapping path.
Shared form geometry/focus belongs to [chrome](mod-ui-chrome.md) and [focus](ui-focus.md).

`UiWindow` owns resize bounds; resizable forms declare `MinimumSize`.
Native grip integration belongs to `Patches/Chrome/WindowResizeCorner.cs`.

Vanilla category definitions remain registered; layout preserves vanilla row
indexing and lookup identity.

Both embedded and standalone Options closure release pages and save SlopWorld
profile preferences; RimWorld preferences retain their own lifecycle.

Over-pane UI draws after the fullscreen fill in window contents. Screenshot visibility
checks cover map components/extras/overlays separately from the pane. Absorbing windows
can consume input before lower owners; `Use()` alone does not arbitrate overlapping
targets. Gesture owners retain release even outside bounds.
