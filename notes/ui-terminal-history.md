# Terminal history

The client caches history rows and places live output against them.
`web/src/terminal/historyRows.ts` indexes rows from the live bottom, so live growth shifts
their coordinates. The daemon's extent bounds scrolling, and the client keeps the smaller of
the advertised capacity and its own limit. [Capture](daemon-terminal-capture.md#history) is
the daemon's side.

A clear, a change of viewport or screen mode, a new run or connection, or a shift beyond the
retained range resets the cache. Ordinary live growth keeps confirmed older rows.

## Placing rows

Every live frame and capture carries `scrolled`, the emulator's count of rows that had
entered history when its rows were read. **Place live growth and captures by the difference
of these counts,** never by extents, sequences or matching rows. Extents stop at the
retention limit and lag behind while output streams, and a capture can be newer than the
live sequence it carries.

Old live rows and a delayed tail do not establish history. A gap needs a fresh capture. The
daemon answers a capture with the live frame only when the rows are retired: on the
alternate screen, or when `scrolled` has moved past the whole scrollback.

## A pinned view

A shown history view is pinned while output streams. Live frames only move its offset by the
rows that scrolled in, and captures only fill a view that is missing. Rebuilding it for
every frame would redraw the live tail under unchanged history and tear the view.

**Keep the identity of the `lines` array.** The renderer reads an unchanged `lines` and
`below` as "nothing moved", whatever `off` says, so republishing a pinned view must reuse
the array. Returning to live releases the pin and keeps the indexed rows.

## Fetching

Warmup fills the cache while a visible panel draws. It is bounded and never moves the
displayed position. Visible gaps come before lookahead. A pane cannot warm while it is
offline, waiting for a size, in an editor, waiting for a reply, of other dimensions than its
frame, on the alternate screen, or giving its mouse to the application.

Each pane keeps up to three requests in flight, and the hub caps the socket at the four
captures the daemon queues. A freed slot lets a starved pane ask. A feed schedules captures
only while the hub keeps it subscribed. When it is hidden, its outstanding requests hold
their slots until a reply or timeout, and showing it again resumes at its reading position.
Reusing the position of a closed pane requires the same run, viewport, connection and screen
mode.

**A late capture is not a lost one.** On a slow link every reply is late, and the daemon's
queue still holds the request. A late capture keeps its slot and its reply is used. The
daemon drops some captures without a reply, for example during a resize. Replies come in
request order, so a reply to a newer request shows that the older ones were lost.

## Selection

`web/src/terminal/selection.ts` owns selection and copy. Drawing, hit testing, links and
selection read the same shown rows, including the partial bottom row while scrolling by
fractions. Hit testing and link boxes use the renderer's `shownRowAt` and `shownRowTop`,
which snap rows to device pixels as painting does.

Select all covers the live screen and every history row within the client's limit, most of
which only the daemon has. `TerminalFeed.collectAll` captures the missing rows, oldest
first. The pane highlights at once, but it copies and publishes PRIMARY only when every row
has arrived. The feed decides whether the pending selection is still valid:

- If rows are lost, the pointer selects the shown screen and honors a queued Copy.
- If a reset leaves no frame, as a new run or reconnect does, it selects the screen where
  the selection began, never the pane's cached screen. The next live frame drops that
  selection.
