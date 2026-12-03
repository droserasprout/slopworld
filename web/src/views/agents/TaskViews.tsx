//! Workspace task feed and chronological conversation reader.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp, type AppContext } from "../../app/context";
import { taskIsClosed } from "../../app/services/tasks";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { Button, Field, Select, Status } from "../../ui/kit/Fields";
import { confirmAction } from "../../ui/kit/overlay";
import { formatLocal } from "../../platform/locale";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import { openAssignmentDialog, openTaskReply, openWorkerDialog } from "./TaskDialogs";
import { openTerminal, showActionError } from "./sessionUi";
import "./agents.css";

export function openTaskConversation(app: AppContext, id: string): void {
  app.workspace.open("task-conversation", { id }, { reuseBy: ["id"] });
}

export function openTaskFeed(app: AppContext): void {
  app.workspace.open("task-feed", {}, { reuseBy: [] });
}

function useTaskFeed() {
  const { tasks } = useApp().services;
  onSettled(() => tasks.retain());
  return {
    data: useValue(tasks.feed.value),
    error: useValue(tasks.feed.error),
    loading: useValue(tasks.feed.loading),
    refresh: () => void tasks.feed.refresh(),
  };
}

export function TaskFeed(props: { sidebar?: boolean }) {
  const app = useApp();
  const feed = useTaskFeed();
  const [filter, setFilter] = createSignal("all");
  const rows = () => feed.data()?.filter((task) => filter() === "all" || taskIsClosed(task) === (filter() === "closed")) ?? [];
  return (
    <section class={props.sidebar ? "agent-sidebar" : "agent-workspace"} aria-label="Task feed">
      <div class="agent-toolbar">
        <Button kind="primary" onClick={() => openWorkerDialog()}>Spawn worker</Button>
        <Button onClick={() => openAssignmentDialog()}>Delegate task</Button>
        <Show when={props.sidebar}>
          <Button onClick={() => openTaskFeed(app)}>Open feed</Button>
        </Show>
        <Show when={!props.sidebar}>
          <Button onClick={feed.refresh}>Refresh</Button>
          <Field label="Status">
            <Select value={filter} onChange={setFilter} options={[
              { value: "all", label: "All tasks" },
              { value: "open", label: "Open" },
              { value: "closed", label: "Closed" },
            ]} />
          </Field>
        </Show>
      </div>
      <Status busy={feed.loading() && !feed.data()} error={feed.error()} />
      <ul class="agent-list">
        <For each={props.sidebar ? rows().slice(0, 20) : rows()} keyed={(task) => task.id}
          fallback={<Show when={feed.data() && !feed.loading()}><li class="agent-empty">No tasks</li></Show>}>
          {(task) => (
            <li>
              <button type="button" class="task-row" onClick={() => openTaskConversation(app, task().id)}>
                <strong>{task().summary || task().body}</strong>
                <span class="agent-meta">
                  {task().from} → {task().to} · {task().status}
                </span>
              </button>
            </li>
          )}
        </For>
      </ul>
    </section>
  );
}

function TaskConversation(props: ViewProps) {
  const app = useApp();
  const { sessions, tasks } = app.services;
  const feed = useTaskFeed();
  const catalog = useValue(sessions.catalog.value);
  const task = () => feed.data()?.find(({ id }) => id === props.pane.props.id);
  const sessionName = (item: Task) => item.worker?.session || (item.from === "host" ? item.to : item.from);
  const confirm = (item: Task, remove: boolean) => {
    const label = remove ? "Remove task" : "Cancel task";
    confirmAction(label, remove ? "Remove this task and its history?" : "Cancel this assignment?", label, () => {
      const work = remove ? tasks.remove(item.id) : tasks.cancel(item.id);
      void work.catch((error) => showActionError(label, error));
    }, true);
  };
  const status = (item: Task, value: string) => {
    void tasks.update(item.id, value, "").catch((error) => showActionError("Update task", error));
  };

  return (
    <section class="agent-workspace task-conversation" aria-label="Task conversation">
      <Status busy={feed.loading() && !feed.data()} error={feed.error()} />
      <Show when={task()} fallback={<Show when={feed.data() && !feed.loading()}>
        <p class="agent-empty">This task is unavailable.</p>
      </Show>}>
        {(item) => <>
          <header>
            <h2>{item().summary || `Task ${item().id}`}</h2>
            <p class="agent-meta">{item().from} → {item().to} · {item().status}</p>
          </header>
          <ol class="task-messages">
            <li><TaskMessage sender={item().from} timestamp={item().createdMs} text={item().body} /></li>
            <For each={item().history}>
              {(update) => <li><TaskMessage sender={update.sender} timestamp={update.timestampMs}
                text={update.note} status={update.status} /></li>}
            </For>
            <Show when={!item().history.length && item().note}>
              <li><TaskMessage sender={item().to} timestamp={item().updatedMs} text={item().note} /></li>
            </Show>
          </ol>
          <div class="agent-toolbar">
            <Show when={catalog()?.some(({ name }) => name === sessionName(item()))}>
              <Button onClick={() => openTerminal(app, sessionName(item()))}>Open terminal</Button>
            </Show>
            <Show when={!taskIsClosed(item())}>
              <Show when={item().to === "host" && item().status === "queued"}>
                <Button onClick={() => status(item(), "accepted")}>Accept</Button>
              </Show>
              <Show when={item().to === "host" && ["accepted", "working"].includes(item().status)}>
                <Show when={item().status === "accepted"}>
                  <Button onClick={() => status(item(), "working")}>Mark working</Button>
                </Show>
                <Button onClick={() => openTaskReply(item(), "done")}>Finish</Button>
                <Button onClick={() => openTaskReply(item(), "failed")}>Fail</Button>
              </Show>
              <Show when={item().to !== "host" && catalog()?.some((session) =>
                session.name === item().to && session.runtime?.alive,
              )}>
                <Button onClick={() => openTaskReply(item())}>Follow up</Button>
              </Show>
              <Button kind="danger" onClick={() => confirm(item(), false)}>Cancel task</Button>
            </Show>
            <Show when={taskIsClosed(item())}>
              <Button kind="danger" onClick={() => confirm(item(), true)}>Remove task</Button>
            </Show>
          </div>
        </>}
      </Show>
    </section>
  );
}

function TaskMessage(props: { sender: string; timestamp: bigint; text?: string; status?: string }) {
  const layers = useValue(useApp().services.preferences.layers);
  return (
    <article>
      <header class="agent-toolbar">
        <strong>{props.sender}</strong>
        <span class="agent-meta">{props.status}</span>
        <time class="agent-meta">{formatLocal(new Date(Number(props.timestamp)), layers().device)}</time>
      </header>
      <Show when={props.text}><p>{props.text}</p></Show>
    </article>
  );
}

export const taskFeedView: ViewDefinition = {
  id: "task-feed",
  title: () => "Tasks",
  icon: "☷",
  component: () => <TaskFeed />,
};

export const taskConversationView: ViewDefinition = {
  id: "task-conversation",
  title: (props) => `Task ${props.id ?? ""}`,
  icon: "☷",
  component: (props) => <TaskConversation {...props} />,
};
