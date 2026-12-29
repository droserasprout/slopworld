//! Terminal panes follow the session catalog: a renamed session takes its panes and the
//! sidebar's memory of it along, and panes close when the daemon drops their session,
//! since without a row they would be unreachable.

import type { AppContext } from "../../app/context";
import { groups } from "../../workspace/layout";

/**
 * The first catalog after a connect closes unlisted panes; later ones close only sessions
 * seen and then gone, since a new pane may precede its listing. A session listed under
 * another name was renamed, here or in another client.
 */
export function followTerminalSessions(app: AppContext): () => void {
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
    const names = new Map(sessions.map(({ name, id }) => [id, name]));
    const previous = listed;
    const reconcile = snapshot;
    /** The name to show for a pane of `name`, or undefined once its session is gone. */
    const follow = (name: string) => {
      const id = previous.get(name);
      // By ID first: after a rename, another session may already have the old name.
      const renamed = id && names.get(id);
      if (renamed) return renamed;
      if (next.has(name)) return name;
      return reconcile || id !== undefined ? undefined : name;
    };
    snapshot = false;
    listed = next;
    app.sidebar.followSessions((name) => follow(name) ?? name);
    const layout = app.workspace.layout.get();
    if (!layout) return;
    for (const { panes } of groups(layout)) {
      for (const pane of panes) {
        if (pane.view !== "terminal") continue;
        const from = pane.props.session ?? "";
        const session = follow(from);
        if (session === undefined) app.workspace.close(pane.id);
        else if (session !== from) app.workspace.setProps(pane.id, { ...pane.props, session });
      }
    }
  });
  return () => {
    connected();
    updates();
  };
}
