//! Present daemon notifications: workspace toasts and system notifications.
//!
//! The daemon sets each delivery's channels (`inApp`, `os`) from the global settings,
//! and sets `os` only on the client that can show system notifications and was focused
//! most recently. This client reports focus and that ability, skips progress on the
//! session the user is attending to (failures still alert), raises a system notification
//! only while the user is not attending (or when the in-app channel is off), and keeps
//! one per session. A decision's notification opens it in the Inbox.
//!
//! Attending decides only what shows, never what stays pending: a pending notification is an
//! Inbox alert until its cause clears in the daemon or the user dismisses it.
//!
//! Attending means a focused window with user input in the last `IDLE_MS`: a desktop
//! left fullscreen with the screensaver inhibited stays focused for hours with nobody
//! in front of it.

import type { Notification as Delivery } from "../protocol/gen/slopworld_pb";
import { showNotice } from "../ui/kit/notice";
import { openTerminal } from "../views/agents/sessionUi";
import { openDecision, openFlowLink } from "../views/inbox/links";
import { findPane } from "../workspace/layout";
import type { AppContext } from "./context";
import { DECISION_NOTIFICATION, notifiedDecision } from "./services/inbox";
import { FLOW_NOTICE, isFailure, isFromFlow } from "./services/notifications";

const BODY_CHARS = 160;

/** The session in the focused pane, when that pane is a terminal. */
function focusedSession(app: AppContext): string | null {
  const layout = app.workspace.layout.get();
  const paneId = app.workspace.focused.get();
  const pane = layout && paneId ? findPane(layout, paneId)?.pane : undefined;
  return pane?.view === "terminal" ? (pane.props.session ?? null) : null;
}

/** Without input for this long, a focused window no longer counts as watched. */
const IDLE_MS = 60_000;

/** The page's window, its user and the system's notifications; tests supply their own. */
export interface NotificationHost {
  focused(): boolean;
  /** The user gave input within the last `IDLE_MS`. */
  present(): boolean;
  /** System notifications can be shown here: supported and allowed. */
  canNotify(): boolean;
  /** Call `changed` whenever focus or `canNotify()` may have changed, and on the first input after idle. */
  watch(changed: () => void): void;
  /** One per tag: a newer notification replaces the older one. */
  show(title: string, body: string, tag: string, clicked: () => void): void;
}

const hostChanged = new Set<() => void>();
const changed = () => {
  for (const listener of hostChanged) listener();
};
let lastInput = Date.now();
// Chromium on Android exposes `Notification` but its constructor throws; pages there
// must go through a service worker. Learnt from the first failure elsewhere too.
let constructorBroken =
  (globalThis.navigator as { userAgentData?: { mobile?: boolean } } | undefined)?.userAgentData?.mobile === true;

function noteInput(): void {
  const now = Date.now();
  const wasIdle = now - lastInput > IDLE_MS;
  lastInput = now;
  if (wasIdle) changed();
}

const browserHost: NotificationHost = {
  focused: () => !document.hidden && document.hasFocus(),
  present: () => Date.now() - lastInput <= IDLE_MS,
  canNotify: () => systemNotificationsAvailable() && !constructorBroken && Notification.permission === "granted",
  watch(listener) {
    if (!hostChanged.size) {
      window.addEventListener("focus", changed);
      window.addEventListener("blur", changed);
      document.addEventListener("visibilitychange", changed);
      // Capture, so terminal and dialog handlers that stop propagation still count.
      for (const kind of ["keydown", "pointerdown", "pointermove", "wheel"]) {
        window.addEventListener(kind, noteInput, { capture: true, passive: true });
      }
      void watchPermission();
    }
    hostChanged.add(listener);
  },
  show(title, body, tag, clicked) {
    if (!browserHost.canNotify()) return;
    try {
      const shown = new Notification(title, { body, tag });
      shown.onclick = () => {
        window.focus();
        clicked();
        shown.close();
      };
    } catch {
      // Some webviews expose the API without supporting system notifications; stop
      // claiming them so the daemon gives them to a client that can.
      constructorBroken = true;
      changed();
    }
  },
};

/** Follow permission changes made outside the page, such as in the browser's site settings. */
async function watchPermission(): Promise<void> {
  try {
    const status = await navigator.permissions?.query({ name: "notifications" });
    if (status) status.onchange = changed;
  } catch {
    // No Permissions API for notifications here; the Settings click still reports.
  }
}

export function systemNotificationsAvailable(): boolean {
  return "Notification" in globalThis;
}

function brief(text: string): string {
  const line = text.trim().replace(/\s+/g, " ");
  return line.length > BODY_CHARS ? `${line.slice(0, BODY_CHARS - 1)}…` : line;
}

function tone(kind: string) {
  if (isFailure(kind)) return "danger" as const;
  const asks = kind === "needs_input" || kind === DECISION_NOTIFICATION || kind === FLOW_NOTICE;
  return asks ? ("info" as const) : ("success" as const);
}

export function bindNotifications(app: AppContext, host: NotificationHost = browserHost): void {
  const { notifications, preferences } = app.services;
  const known = (name: string) => app.hub.sessions.get().some((session) => session.name === name);
  /**
   * What a delivery's Open does: its decision or what a flow reported in the Inbox, the
   * run of a flow's report that was not kept, else its session's terminal. A
   * toast or system notification outlives its moment, so the click checks again: the same
   * daemon is connected, and the session still exists.
   */
  const opener = (delivery: Delivery): (() => void) | undefined => {
    const endpoint = app.hub.endpointIdentity.get();
    const sameDaemon = () => {
      if (app.hub.endpointIdentity.get() === endpoint) return true;
      showNotice(`${delivery.title}: this came from another daemon`, "danger");
      return false;
    };
    if (delivery.kind === DECISION_NOTIFICATION) {
      return () => {
        if (sameDaemon()) openDecision(app, notifiedDecision(delivery));
      };
    }
    if (isFromFlow(delivery.kind)) {
      const link = delivery.about[0];
      if (!delivery.persistent && !link) return undefined;
      return () => {
        if (!sameDaemon()) return;
        if (delivery.persistent) openDecision(app, undefined);
        else if (link) openFlowLink(app, link, delivery.project);
      };
    }
    const name = delivery.session;
    if (!known(name)) return undefined;
    return () => {
      if (!sameDaemon()) return;
      if (known(name)) openTerminal(app, name);
      else showNotice(`${name} is no longer running`, "danger");
    };
  };

  // The focused pane of a window the user is attending to counts as watched. It decides what
  // shows, never what stays pending: this client sends no dismissal of its own. Pending items
  // leave when the daemon resolves their cause or the user dismisses them in the Inbox.
  const attending = () => host.focused() && host.present();
  const report = () => notifications.focus(host.focused(), host.canNotify());
  host.watch(report);
  report();

  notifications.onDelivery((delivery: Delivery) => {
    const watched = attending();
    // The user is already looking at it: nothing to tell unless it failed, since a dead pane
    // or a failed task does not explain itself. It stays pending all the same.
    if (watched && delivery.session && focusedSession(app) === delivery.session && !isFailure(delivery.kind)) return;
    const body = brief(delivery.body);
    const inApp = delivery.inApp && preferences.layers.get().device.showAlerts !== false;
    const open = opener(delivery);
    if (inApp) {
      showNotice(
        body ? `${delivery.title}: ${body}` : delivery.title,
        tone(delivery.kind),
        open ? { label: "Open", run: open } : undefined,
      );
    }
    if (delivery.os && (!watched || !inApp)) {
      const tag = `slopworld-${delivery.session || notifiedDecision(delivery) || delivery.taskId || delivery.id}`;
      host.show(delivery.title, body, tag, () => open?.());
    }
  });
}

/** Ask for system notification permission; call from a user gesture. */
export async function requestSystemNotifications(): Promise<NotificationPermission | "unavailable"> {
  if (!systemNotificationsAvailable()) return "unavailable";
  if (Notification.permission !== "default") return Notification.permission;
  const permission = await Notification.requestPermission();
  // The daemon gives system notifications only to clients that report they can show them.
  changed();
  return permission;
}
