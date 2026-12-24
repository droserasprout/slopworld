//! The Inbox: open decisions by project, newest first, answered here, and alerts (pending
//! notifications) to open or dismiss. Laid out for a phone first: one column, wide buttons.
//! The pane's `decision` prop names a decision to bring into view (a notification opened it),
//! once per navigation (`nav`): later snapshots leave the scroll to the user.
//! `InboxService` owns the items and refused answers (kept so the user sees who answered).
//! `DecisionCard.tsx` draws and answers one decision.

import { createEffect, createMemo, For, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { decisionsByProject } from "../../app/services/inbox";
import { isFailure } from "../../app/services/notifications";
import { agoText } from "../../app/services/tasks";
import type { Notification } from "../../protocol/gen/slopworld_pb";
import { Button, EmptyState, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import { findView } from "../../workspace/layout";
import { openTerminal } from "../agents/sessionUi";
import { projectLabel } from "../flows/flowActions";
import type { ViewDefinition, ViewProps } from "../registry";
import { openTask } from "../tasks/taskActions";
import { DecisionCard, RefusalNote } from "./DecisionCard";
import { QueueHead } from "./QueueHead";
import "./inbox.css";

export const inboxView: ViewDefinition = {
  id: "inbox",
  icon: "inbox",
  title: () => "Queue",
  component: InboxView,
};

/** F8: close the Inbox when focused, else open it or bring it forward. */
export function toggleInbox(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const inbox = layout && findView(layout, "inbox");
  if (!inbox) app.workspace.open("inbox");
  else if (app.workspace.focused.get() === inbox.id) app.workspace.close(inbox.id);
  else app.workspace.focus(inbox.id);
}

/**
 * The scroll a pane's props ask for: a key for the navigation to its decision once that is
 * listed, or null when there is none, it is not listed yet, or `done` is this navigation.
 */
export function pendingScroll(
  props: { readonly decision?: string; readonly nav?: string },
  listed: ReadonlySet<string>,
  done: string,
): string | null {
  const id = props.decision ?? "";
  const request = `${id}\n${props.nav ?? ""}`;
  return id && listed.has(id) && request !== done ? request : null;
}

function InboxView(props: ViewProps) {
  const app = useApp();
  const { inbox, projects } = app.services;
  const reply = useValue(inbox.inbox.value);
  const loading = useValue(inbox.inbox.loading);
  const error = useValue(inbox.inbox.error);
  const alerts = useValue(inbox.alerts);
  const catalog = useValue(projects.catalog.value);
  const refused = useValue(inbox.refusals);
  let root!: HTMLElement;

  createEffect(
    () => props.visible(),
    (visible) => {
      if (!visible) return;
      const releaseInbox = inbox.retain();
      const releaseProjects = projects.catalog.retain();
      const releaseBoards = app.services.boards.catalog.retain();
      return () => {
        releaseInbox();
        releaseProjects();
        releaseBoards();
      };
    },
  );

  const groups = createMemo(() => decisionsByProject(reply()?.decisions ?? []));
  const listed = createMemo(() => new Set(groups().flatMap((group) => group.decisions.map(({ id }) => id))));
  /** Refused answers whose decision has left the list: shown until the user dismisses them. */
  const gone = () => [...refused()].filter(([id]) => !listed().has(id));

  // A decision named by the pane (a notification opened it) scrolls into view once listed,
  // once per navigation: a later snapshot must not pull the user back while they read another.
  let scrolledFor = "";
  createEffect(
    () => [props.pane.props.decision ?? "", props.pane.props.nav, listed(), props.visible()] as const,
    ([id, nav, ids, visible]) => {
      const request = visible ? pendingScroll({ decision: id, nav }, ids, scrolledFor) : null;
      if (!request) return;
      scrolledFor = request;
      requestAnimationFrame(() => {
        root.querySelector(`[data-decision="${CSS.escape(id)}"]`)?.scrollIntoView({ block: "start" });
      });
    },
  );

  const empty = () => reply() && !groups().length && !alerts().length && !refused().size;

  return (
    <section class="inbox-view" ref={root}>
      <QueueHead page="inbox">
        <Button onClick={() => void inbox.inbox.refresh()} disabled={loading()}>
          Refresh
        </Button>
      </QueueHead>
      <Status busy={loading() && !reply()} error={error() ? `Decisions: ${error()}` : null} />
      <Show when={empty()}>
        <EmptyState>Nothing waits for you.</EmptyState>
      </Show>
      <For each={gone()} keyed={([id]) => id}>
        {(entry) => (
          <article class="inbox-card refused" data-decision={entry()[0]}>
            <RefusalNote refusal={entry()[1]} />
            <Button onClick={() => inbox.forgetRefusal(entry()[0])}>Dismiss</Button>
          </article>
        )}
      </For>
      <For each={groups()} keyed={(group) => group.project}>
        {(group) => (
          <section class="inbox-project">
            <h2>{projectLabel(catalog(), group().project)}</h2>
            <For each={group().decisions} keyed={(decision) => decision.id}>
              {(decision) => (
                <DecisionCard
                  decision={decision()}
                  highlighted={props.pane.props.decision === decision().id}
                  refusal={refused().get(decision().id)}
                />
              )}
            </For>
          </section>
        )}
      </For>
      <Show when={alerts().length}>
        <section class="inbox-alerts">
          <header class="inbox-alerts-header">
            <h2>Alerts</h2>
            <Button onClick={() => inbox.dismissAlerts(alerts().map(({ id }) => id))}>Dismiss all</Button>
          </header>
          <For each={alerts()} keyed={(alert) => alert.id}>
            {(alert) => <AlertRow alert={alert()} />}
          </For>
        </section>
      </Show>
    </section>
  );
}

function AlertRow(props: { alert: Notification }) {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const known = () => sessions().some((session) => session.name === props.alert.session);
  const opens = () => known() || !!props.alert.taskId;
  const openAlert = () => {
    if (known()) openTerminal(app, props.alert.session);
    else if (props.alert.taskId) openTask(app, props.alert.taskId);
  };
  return (
    <article class={["inbox-alert", { failed: isFailure(props.alert.kind) }]}>
      <Icon slot={isFailure(props.alert.kind) ? "cross" : "bell"} />
      <div class="inbox-alert-text">
        <strong>{props.alert.title}</strong>
        <Show when={props.alert.body}>
          <span class="inbox-alert-body">{props.alert.body}</span>
        </Show>
        <span class="inbox-dim">
          {props.alert.session ? `${props.alert.session} · ` : ""}
          {agoText(props.alert.atMs)}
        </span>
      </div>
      <div class="inbox-alert-actions">
        <Show when={opens()}>
          <Button onClick={openAlert}>Open</Button>
        </Show>
        <Button onClick={() => app.services.inbox.dismissAlerts([props.alert.id])}>Dismiss</Button>
      </div>
    </article>
  );
}
