//! Terminal panes follow their session out of the catalog.
//!
//! The tree lists terminals only through session rows, so a pane whose session the
//! daemon dropped (a removed agent, an ended errand or shell, a stopped reader) would
//! linger with no row to reach or close it. Host readers (`views/readers/hostReaders.ts`)
//! own stopping a reader when its pane goes; this module owns the opposite direction
//! for every terminal pane.

import type { AppContext } from "../../app/context";
import { groups } from "../../workspace/layout";

/**
 * Close terminal panes once the daemon drops their session. The first catalog after
 * each connect also closes panes whose session is not listed at all: a saved layout
 * restores panes whose session ended while no client was connected. Later updates
 * close only sessions seen listed and then gone, because a new session's pane may
 * open before the pushed catalog lists it. A rename (the same stable id under a new
 * name) is left to the editor's handoff, which retargets the pane.
 */
export function closeEndedTerminals(app: AppContext): () => void {
  const ids = (sessions: ReturnType<typeof app.hub.sessions.get>) =>
    new Map(sessions.map(({ name, id }) => [name, id]));
  let listed = ids(app.hub.sessions.get());
  let snapshot = false;
  const connected = app.hub.onConnected(() => {
    snapshot = true;
  });
  const updates = app.hub.sessions.subscribe((sessions) => {
    // A disconnect empties the catalog; that is not the daemon removing sessions.
    if (!app.hub.connected) return;
    const next = ids(sessions);
    // Switching daemons forgets the old catalog before the new one's first arrives:
    // not a removal either. That first catalog (`snapshot`) closes what it lacks.
    if (!app.hub.sessionsKnown.get() && !snapshot) {
      listed = next;
      return;
    }
    const stillListed = new Set(next.values());
    const previous = listed;
    const reconcile = snapshot;
    const ended = (name: string) => {
      if (next.has(name)) return false;
      if (reconcile) return true;
      const id = previous.get(name);
      return id !== undefined && !(id && stillListed.has(id));
    };
    snapshot = false;
    listed = next;
    const layout = app.workspace.layout.get();
    if (!layout) return;
    for (const { panes } of groups(layout)) {
      for (const pane of panes) {
        if (pane.view === "terminal" && ended(pane.props.session ?? "")) app.workspace.close(pane.id);
      }
    }
  });
  return () => {
    connected();
    updates();
  };
}
