//! The Inbox: open decisions to answer and alerts (pending notifications) to act on.
//!
//! Decisions come from `GET /api/inbox`, a conditional read (`since=REVISION`) refreshed by
//! the `inbox` push, which only invalidates; its open count updates the badge at once. Alerts
//! are the pending notifications the `attention` push carries whole (`NotificationsService`),
//! the same list the Inbox read returns, so they show even while the read fails. A decision's
//! own notification is not an alert: the decision stands for it. Nothing here dismisses
//! anything because it was seen; alerts leave on an explicit dismissal or when the daemon
//! resolves their cause, and decisions when answered, withdrawn or expired.
//!
//! Answering is root-only and the first answer wins: a later one is refused (409), and the
//! refusal carries the decision as it now stands, read again, so the view can say who
//! answered and how.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { Decision, DecisionChoice, InboxReply, Notification } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { DaemonHttpError } from "../../transport/types";
import { requireConnection } from "./connection";
import type { NotificationsService } from "./notifications";
import { HOST } from "./tasks";

/** The notification kind a new decision raises. */
export const DECISION_NOTIFICATION = "decision";

/**
 * The decision a notification is about: its `decision` field. The generated `Notification`
 * does not carry that field yet (a contract request is open); until it does, a daemon that
 * sends none is read the old way, with the ID in `task_id`.
 */
export function notifiedDecision(notification: Notification): string | undefined {
  if (notification.kind !== DECISION_NOTIFICATION) return undefined;
  const decision = (notification as Notification & { readonly decision?: string }).decision;
  return decision || notification.taskId || undefined;
}

/** Pending notifications shown as alerts, newest first: every kind but decisions. */
export function inboxAlerts(pending: readonly Notification[]): Notification[] {
  return pending.filter((notification) => notification.kind !== DECISION_NOTIFICATION).reverse();
}

/** Open decisions grouped by project; groups ordered by their newest decision, each newest first. */
export function decisionsByProject(decisions: readonly Decision[]): { project: string; decisions: Decision[] }[] {
  const open = decisions.filter((decision) => decision.state === "open");
  const sorted = [...open].sort((a, b) =>
    a.createdMs > b.createdMs ? -1 : a.createdMs < b.createdMs ? 1 : a.id.localeCompare(b.id),
  );
  const groups = new Map<string, Decision[]>();
  for (const decision of sorted) {
    const group = groups.get(decision.project);
    if (group) group.push(decision);
    else groups.set(decision.project, [decision]);
  }
  return [...groups].map(([project, list]) => ({ project, decisions: list }));
}

/** The comment rule for answering with `choice`: a choice's own, or the open question's. */
export function commentRule(decision: Decision, choice: string): "none" | "optional" | "required" {
  const rule = decision.choices.length
    ? decision.choices.find((each: DecisionChoice) => each.key === choice)?.comment
    : decision.comment;
  return rule === "required" || rule === "optional" ? rule : "none";
}

/** The comment sent with `choice`: none for a choice that takes none, whatever was typed for another. */
export function answerComment(decision: Decision, choice: string, comment: string): string {
  return commentRule(decision, choice) === "none" ? "" : comment.trim();
}

/** Why an answer cannot be sent as it stands, or null when it can. */
export function answerProblem(decision: Decision, choice: string, comment: string): string | null {
  if (decision.state !== "open") return "This decision is no longer open.";
  if (decision.choices.length && !decision.choices.some((each) => each.key === choice)) return "Pick a choice.";
  const rule = commentRule(decision, choice);
  if (rule === "required" && !comment.trim()) {
    return decision.choices.length ? "This choice needs a comment." : "Write an answer.";
  }
  return null;
}

/** The daemon kept an earlier answer: the first answer wins. */
export class AnswerRefused extends Error {
  constructor(
    message: string,
    /** The decision as it stands after the refusal, when it could be read. */
    readonly decision: Decision | undefined,
  ) {
    super(message);
  }
}

/** A refused answer, kept so the user sees who answered first. */
export interface Refusal {
  readonly message: string;
  /** The decision as it stands after the refusal, when it could be read. */
  readonly decision: Decision | undefined;
}

export class InboxService {
  readonly inbox: Resource<InboxReply>;
  /** Open decisions, from the last read or the newer count a push announced. */
  readonly openDecisions = new Value(0);
  /** Alerts: pending notifications, newest first. */
  readonly alerts: Value<readonly Notification[]>;
  /** Open decisions and alerts: the top bar's badge. */
  readonly count = new Value(0);
  /** Refused answers by decision ID, until dismissed or the daemon changes. */
  readonly refusals = new Value<ReadonlyMap<string, Refusal>>(new Map());

  constructor(
    readonly hub: Hub,
    readonly notifications: NotificationsService,
  ) {
    this.inbox = new Resource<InboxReply>(hub, {
      load: async (hub) => {
        const held = this.inbox.value.get();
        const reply = await hub.call("inbox", "GET", { query: { since: held?.revision || undefined } });
        return reply.unchanged && held ? held : reply;
      },
      refreshOn: ["inbox"],
    });
    this.alerts = new Value<readonly Notification[]>(inboxAlerts(notifications.pending.get()));
    notifications.pending.subscribe((pending) => this.alerts.set(inboxAlerts(pending)));
    this.inbox.value.subscribe((reply) => {
      if (reply) this.openDecisions.set(reply.decisions.filter((decision) => decision.state === "open").length);
    });
    hub.on("inbox", ({ openDecisions }) => this.openDecisions.set(openDecisions));
    const count = () => this.count.set(this.openDecisions.get() + this.alerts.get().length);
    this.openDecisions.subscribe(count);
    this.alerts.subscribe(count);
    count();
    // Another daemon's decisions and refusals are not this one's; its alerts clear with the
    // pending list (`NotificationsService`).
    hub.endpointIdentity?.subscribe(() => {
      this.openDecisions.set(0);
      this.refusals.set(new Map());
    });
  }

  /** Follow the Inbox until the returned release. */
  retain(): () => void {
    return this.inbox.retain();
  }

  find(id: string): Decision | undefined {
    return this.inbox.value.get()?.decisions.find((decision) => decision.id === id);
  }

  /**
   * Answer a decision with a choice (empty for an open question) and a comment, sent only
   * where the choice takes one. A refusal (someone answered first, or it expired) throws
   * `AnswerRefused` with the decision read again, and is kept in `refusals` while the daemon
   * that refused is still the one connected.
   */
  async answer(asked: Decision, choice: string, comment: string): Promise<Decision> {
    const { id } = asked;
    const endpoint = this.hub.endpointIdentity?.get();
    const generation = requireConnection(this.hub);
    try {
      const decision = await this.hub.call("decisionAnswer", "POST", {
        params: { id },
        body: { choice, comment: answerComment(asked, choice, comment) },
      });
      requireConnection(this.hub, generation);
      return decision;
    } catch (error) {
      if (!(error instanceof DaemonHttpError) || error.status !== 409) throw error;
      // The decision ID is the refusing daemon's: never ask another one about it.
      const sameDaemon = () => endpoint === this.hub.endpointIdentity?.get() && generation === this.hub.generation;
      const current = sameDaemon()
        ? await this.hub.call("decision", "GET", { params: { id }, caller: HOST }).catch(() => undefined)
        : undefined;
      const refused = new AnswerRefused(describeError(error), sameDaemon() ? current : undefined);
      if (endpoint === this.hub.endpointIdentity?.get()) {
        this.refusals.set(
          new Map(this.refusals.get()).set(id, { message: refused.message, decision: refused.decision }),
        );
      }
      throw refused;
    } finally {
      if (this.hub.generation === generation) void this.inbox.refresh();
    }
  }

  /** Stop showing a refused answer. */
  forgetRefusal(id: string): void {
    if (!this.refusals.get().has(id)) return;
    const next = new Map(this.refusals.get());
    next.delete(id);
    this.refusals.set(next);
  }

  /**
   * Dismiss alerts by ID; the daemon publishes the pending list without them. Only IDs still
   * listed go out: an ID from another daemon's list would name an unrelated alert here.
   */
  dismissAlerts(ids: readonly bigint[]): void {
    const listed = new Set(this.alerts.get().map(({ id }) => id));
    this.notifications.dismiss(ids.filter((id) => listed.has(id)));
  }
}
