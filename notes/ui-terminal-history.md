# Terminal history

`web/src/terminal/historyRows.ts` indexes rows relative to the live bottom. Live growth shifts those
coordinates. The live daemon extent bounds scrolling, and local capacity is the
smaller of the advertised capacity and the client limit. History clear, viewport or
screen-mode change, run/connection change, or a shift beyond retained range resets
cached history.

Every live frame and capture carries `scrolled`, the emulator's count of rows that
entered history when its rows were read. Place live growth and captures by the
difference of counts, never by extents, sequences or row overlap: extents stop at the
retention limit, and a capture can be newer than the live sequence it carries. Old live rows and a delayed live tail do not establish historical
content; gaps require fresh capture.

A shown history view is pinned while output streams: live frames only move its offset
by the rows that scrolled in, and captures only fill a view that is missing. Rebuilding
it per frame redraws the live tail under unchanged history rows and tears the view.
The pinned republish keeps the same `lines` array; the renderer reads an unchanged
`lines` and `below` as "nothing moved", whatever `off` says, so keep that identity.
The daemon answers a capture with the live frame only when the rows are retired (alt
screen, or `scrolled` moved past the whole scrollback); never compare extents, which
lag the emulator while output streams.
Confirmed older history survives ordinary live growth.

Warmup runs during eligible visible-panel draws, is bounded, and never moves the
displayed position. Visible gaps precede lookahead. Offline, size-dirty, editor,
pending-request, mismatched-dimension, alternate-screen, and application-mouse panes
cannot warm. Each owner keeps up to three requests in flight, and the hub caps the
socket at the daemon's four queued captures; a freed slot lets a starved pane ask.

Returning live retains indexed rows. Reusing a closed pane's position requires a
matching run, viewport, connection, and screen mode. A mounted feed schedules
captures only while the hub keeps it subscribed. When hidden, outstanding requests
hold their socket slots until reply or timeout. Showing the feed resumes captures
at its reading position. A pinned scroll snapshot freezes its rows while the cache
can warm and live growth translates its anchor. Returning live releases it.

Selection/copy belongs to `web/src/terminal/selection.ts`. Drawing, pointer hit
testing, links and selection read the same shown rows, including the partial bottom
row during fractional scrolling. Hit testing and link boxes place rows with the
renderer's `shownRowAt`/`shownRowTop`, which snap the lift and row edges to device
pixels as painting does.

Select all covers the whole buffer: every history row within the client cap and the
live screen. Most of it is only in the daemon, so `TerminalFeed.collectAll` captures
the missing rows (oldest first, within the in-flight budget) and the pointer highlights
at once but publishes PRIMARY, and copies, only when every row has arrived. The feed
owns validity while that selection is pending. If rows are lost, the pointer selects
the shown screen and honors a queued Copy. A reset that leaves no frame (new run,
reconnect) selects the screen where selection began, never the pane's cached screen,
and the next live frame drops that selection.
