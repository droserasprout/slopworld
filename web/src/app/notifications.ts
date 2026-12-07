//! Present daemon notifications: workspace toasts and system notifications.
//!
//! The daemon sets each delivery's channels (`inApp`, `os`) from the global settings,
//! and sets `os` only on the client focused most recently. This client then skips progress
//! on the session the user is looking at (failures still alert), raises a system notification only while the window
//! is unfocused (or when the in-app channel is off), and keeps one per session.

import type { Notification as Delivery } from "../protocol/gen/slopworld_pb";
import { showNotice } from "../ui/kit/notice";
import { openTerminal } from "../views/agents/sessionUi";
import { findPane } from "../workspace/layout";
import type { AppContext } from "./context";
import { isFailure } from "./services/notifications";

const BODY_CHARS = 160;

/** The session in the focused pane, when that pane is a terminal. */
function focusedSession(app: AppContext): string | null {
  const layout = app.workspace.layout.get();
  const paneId = app.workspace.focused.get();
  const pane = layout && paneId ? findPane(layout, paneId)?.pane : undefined;
  return pane?.view === "terminal" ? (pane.props.session ?? null) : null;
}

/** The page's window and the system's notifications; tests supply their own. */
export interface NotificationHost {
  focused(): boolean;
  /** Call `changed` whenever `focused()` may have changed. */
  watchFocus(changed: () => void): void;
  /** One per tag: a newer notification replaces the older one. */
  show(title: string, body: string, tag: string, clicked: () => void): void;
}

const browserHost: NotificationHost = {
  focused: () => !document.hidden && document.hasFocus(),
  watchFocus(changed) {
    window.addEventListener("focus", changed);
    window.addEventListener("blur", changed);
    document.addEventListener("visibilitychange", changed);
  },
  show(title, body, tag, clicked) {
    if (!systemNotificationsAvailable() || Notification.permission !== "granted") return;
    try {
      const shown = new Notification(title, { body, tag });
      shown.onclick = () => {
        window.focus();
        clicked();
        shown.close();
      };
    } catch {
      // Some webviews expose the API without supporting system notifications.
    }
  },
};

export function systemNotificationsAvailable(): boolean {
  return "Notification" in globalThis;
}

function brief(text: string): string {
  const line = text.trim().replace(/\s+/g, " ");
  return line.length > BODY_CHARS ? `${line.slice(0, BODY_CHARS - 1)}…` : line;
}

function tone(kind: string) {
  if (isFailure(kind)) return "danger" as const;
  return kind === "needs_input" ? ("info" as const) : ("success" as const);
}

export function bindNotifications(app: AppContext, host: NotificationHost = browserHost): void {
  const { notifications, preferences } = app.services;
  const known = (name: string) => app.hub.sessions.get().some((session) => session.name === name);
  const open = (name: string) => {
    if (known(name)) openTerminal(app, name);
  };

  // The focused pane of a focused window is the only thing that counts as seen; the
  // daemon keeps notices of merely visible panes. Dismissing also clears a latched bell,
  // so the next one notifies again.
  const rung = (name: string) =>
    app.hub.sessions.get().some((session) => session.name === name && session.runtime?.bell);
  const seen = () => {
    const name = host.focused() ? focusedSession(app) : null;
    if (name && (notifications.forSession(name).length || rung(name))) notifications.dismiss([], name);
  };
  const reportFocus = () => {
    notifications.focus(host.focused());
    seen();
  };
  host.watchFocus(reportFocus);
  app.workspace.focused.subscribe(seen);
  app.workspace.layout.subscribe(seen);
  notifications.pending.subscribe(seen);
  app.hub.sessions.subscribe(seen);
  reportFocus();

  notifications.onDelivery((delivery: Delivery) => {
    const focused = host.focused();
    // The user is already looking at it: nothing left pending, and nothing to tell unless
    // it failed, since a dead pane or a failed task does not explain itself.
    if (focused && delivery.session && focusedSession(app) === delivery.session) {
      if (delivery.persistent) notifications.dismiss([delivery.id]);
      if (!isFailure(delivery.kind)) return;
    }
    const body = brief(delivery.body);
    const inApp = delivery.inApp && preferences.layers.get().device.showAlerts !== false;
    if (inApp) {
      showNotice(
        body ? `${delivery.title}: ${body}` : delivery.title,
        tone(delivery.kind),
        known(delivery.session) ? { label: "Open", run: () => open(delivery.session) } : undefined,
      );
    }
    if (delivery.os && (!focused || !inApp)) {
      const tag = `slopworld-${delivery.session || delivery.taskId || delivery.id}`;
      host.show(delivery.title, body, tag, () => open(delivery.session));
    }
  });
}

/** Ask for system notification permission; call from a user gesture. */
export async function requestSystemNotifications(): Promise<NotificationPermission | "unavailable"> {
  if (!systemNotificationsAvailable()) return "unavailable";
  if (Notification.permission !== "default") return Notification.permission;
  return Notification.requestPermission();
}
