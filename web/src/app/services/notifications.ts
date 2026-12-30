//! Agent and task notifications from the daemon.
//!
//! The daemon decides which events notify and on which channels, keeps the pending
//! (persistent) list and picks the connection that raises system notifications. This
//! service holds that list, forwards each delivery, and sends focus and dismissals.
//! `app/notifications.ts` presents deliveries.

import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import type { Notification } from "../../protocol/gen/slopworld_pb";

/** What a flow told the user (`notify.host`): an alert until dismissed, with links. */
export const FLOW_NOTICE = "flow_notice";

/** What flows report: about a run rather than a session, kept until dismissed. */
export function isFromFlow(kind: string): boolean {
  return kind === FLOW_NOTICE || kind === "flow_failed";
}

/** Kinds that report a problem rather than progress. */
export function isFailure(kind: string): boolean {
  return kind === "task_failed" || kind === "session_died" || kind === "flow_failed";
}

export class NotificationsService {
  /** Pending notifications, oldest first. Every connection's first messages carry them. */
  readonly pending = new Value<readonly Notification[]>([]);
  readonly #listeners = new Set<(notification: Notification) => void>();
  #focus: { focused: boolean; canNotify: boolean } | null = null;

  constructor(private readonly hub: Hub) {
    hub.on("attention", (attention) => this.pending.set(attention.pending));
    // Notification IDs are one daemon's: another's list arrives in its first messages.
    hub.endpointIdentity?.subscribe(() => this.pending.set([]));
    hub.on("notification", (notification) => {
      for (const listener of this.#listeners) listener(notification);
    });
    // Focus belongs to the connection; a new one starts unknown to the daemon.
    hub.onConnected(() => {
      if (this.#focus !== null) this.#sendFocus(this.#focus);
    });
  }

  /** Each delivery as it arrives on the current connection. */
  onDelivery(listener: (notification: Notification) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  dismiss(ids: readonly bigint[]): void {
    if (!ids.length) return;
    this.hub.send({ case: "dismiss", value: { ids: [...ids] } });
  }

  /**
   * The window gained or lost focus, or its ability to show system notifications changed.
   * The daemon gives system notifications to the last focused client that can show them.
   */
  focus(focused: boolean, canNotify: boolean): void {
    if (this.#focus?.focused === focused && this.#focus.canNotify === canNotify) return;
    this.#focus = { focused, canNotify };
    this.#sendFocus(this.#focus);
  }

  #sendFocus(focus: { focused: boolean; canNotify: boolean }): void {
    this.hub.send({ case: "focus", value: focus });
  }
}
