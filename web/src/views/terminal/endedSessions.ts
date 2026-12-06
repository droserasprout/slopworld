//! Terminal panes close when the daemon drops their session; without a session row they
//! would be unreachable. `views/readers/hostReaders.ts` owns the opposite direction.

import type { AppContext } from "../../app/context";
import { groups } from "../../workspace/layout";

/**
 * The first catalog after a connect closes unlisted panes; later ones close only sessions
 * seen and then gone, since a new pane may precede its listing.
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
    // Neither is a daemon switch; the new daemon's first catalog (`snapshot`) decides.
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
