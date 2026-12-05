# Shared UI scrolling

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`UI/Scrolling/` owns `SmoothScroll`, fractional wheel input, scrollbars, and shared
wheel routing. Each wheel event uses Unity’s fractional mouse delta when it agrees
with the event direction and magnitude, otherwise it uses the event delta.

Callers must consume wheel input once, preserve nested scroll ownership, and use
identical viewport clipping for drawing and hit testing. Drag owners respect
`hotControl`. Wheel-only passes may reuse measured extents; resize requires fresh
measurement. `ContentHeight` publishes shared listing measurements on the next
frame so input and repaint use consistent geometry.
Open `UiMenu` bounds reserve wheel and native touchpad input for the topmost menu
under the pointer, including padding and menus whose options fit without scrolling.

Terminal wheel passes update input/history targets without assembling displayed
views or preparing rendering. Sidebar open-file scrolling reuses measured extents;
agent rows and the top bar omit presentation work. Nested scroll owners still claim
input before their parents spend it and close their groups normally.

Files/Git trees, Search results, Library lists, and open editor/viewer rows reserve
only the scrollbar rail's horizontal inset for painting. The scrollbar retains its
wider invisible mouse target; hover buttons and row click regions inset by
`ScrollbarHitInset` to stay clear of it. Labels and noninteractive tails use the
full painted width.

Scroll groups use `Widgets.BeginGroup`/`EndGroup` so RimWorld's Linux/Steam Deck
pointer repair runs after each coordinate translation. Raw Unity groups bypass
that repair and can displace hover after keyboard input until the mouse moves.

`ScrollWheelRouter` captures and replays shared scroll regions. Hosts must invalidate
its retained snapshot on closure. Settings page geometry belongs to
[Settings](ui-settings.md), and keyboard-focused field reveal to [focus](ui-focus.md).
Backend sampling mechanics stay with source comments and tests. Wheel routing consumes
the game's delivered events; it does not inspect or rewrite the engine's input queue.
