//! The Queue's Tasks page: the host's durable task board. Rows stay
//! compact; the full conversation and actions live in the task reader. Click opens a
//! task, Ctrl+click toggles it, Shift+click selects a range, right-click acts on the
//! selection. Keys reach the rows through `browse/keyboardRows.ts`: Enter opens, the menu key acts.

import { createEffect, createMemo, For, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { compactAge, type TaskStatus, taskDirection, taskStatus, taskSummary } from "../../app/services/tasks";
import { Value } from "../../hub/value";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { TabAction } from "../../sidebar/TabAction";
import {
  agentNames,
  DIRECTION_LABELS,
  type FilterSelection,
  headerText,
  TASK_DIRECTIONS,
  TASK_STATUSES,
  type TaskDirection,
  TaskFilters,
  TaskSelection,
  taskRows,
} from "../../sidebar/tasks/taskBoard";
import { useMinuteClock } from "../../ui/clock";
import { fail } from "../../ui/kit/failure";
import { type MenuItem, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { focusOnRequest } from "../browse/CodeColumn";
import { QueueHead } from "../inbox/QueueHead";
import type { ViewDefinition, ViewProps } from "../registry";
import { type Screen, toggleScreen } from "../screens";
import { openTask, taskMenu } from "./taskActions";
import "../../sidebar/tasks/tasks.css";

/** Board state outlives the tab: filters and selection survive switching tabs. */
const filters = new Value(new TaskFilters());
const selection = new Value(new TaskSelection());

function resetTaskFilters(): void {
  filters.set(filters.get().clear());
}

/** One of the three filters: read from, and replaced in, `filters`. */
interface FilterSlot<T> {
  get(): FilterSelection<T>;
  set(next: FilterSelection<T>): void;
}

const statusFilter: FilterSlot<TaskStatus> = {
  get: () => filters.get().status,
  set: (status) => filters.set(filters.get().with({ status })),
};
const directionFilter: FilterSlot<TaskDirection> = {
  get: () => filters.get().direction,
  set: (direction) => filters.set(filters.get().with({ direction })),
};
const agentFilter: FilterSlot<string> = {
  get: () => filters.get().agent,
  set: (agent) => filters.set(filters.get().with({ agent })),
};

function selectionItems<T>(
  all: string,
  choice: FilterSlot<T>,
  values: () => readonly T[],
  label: (value: T) => string,
): MenuItem[] {
  const listed = values();
  return [
    {
      label: all,
      checked: () => choice.get().allSelected,
      keepOpen: true,
      run: () => choice.set(choice.get().toggleAll()),
    },
    ...listed.map(
      (value): MenuItem => ({
        label: label(value),
        checked: () => choice.get().contains(value),
        keepOpen: true,
        run: () => choice.set(choice.get().toggle(value, listed)),
      }),
    ),
  ];
}

function filterItems(app: AppContext): MenuItem[] {
  const agents = () => agentNames(app.hub.sessions.get(), app.services.tasks.feed.value.get() ?? []);
  return [
    {
      label: "All tasks",
      checked: () => !filters.get().filtering,
      keepOpen: true,
      run: () => filters.set(filters.get().toggleAll()),
    },
    {
      label: "Status",
      children: () =>
        selectionItems(
          "All statuses",
          statusFilter,
          () => TASK_STATUSES,
          (s) => s,
        ),
    },
    {
      label: "Direction",
      children: () =>
        selectionItems(
          "All directions",
          directionFilter,
          () => TASK_DIRECTIONS,
          (d) => DIRECTION_LABELS[d],
        ),
    },
    { label: "Agent", children: () => selectionItems("All agents", agentFilter, agents, (name) => name) },
  ];
}

/** The filter menu under `anchor`, or under the page's filter button (Task: Filter). */
export function openTaskFilterMenu(app: AppContext, anchor?: Element): void {
  if (anchor) {
    openMenuUnder(anchor, () => filterItems(app));
    return;
  }
  app.workspace.open("tasks", {}, { reuseBy: [] });
  requestAnimationFrame(() => {
    const button = document.getElementById("tasks-filter");
    if (button) openMenuUnder(button, () => filterItems(app));
    else openMenu(window.innerWidth / 2, window.innerHeight / 3, () => filterItems(app));
  });
}

export function refreshTasks(app: AppContext): void {
  void app.services.tasks.feed.refresh().catch((error) => fail("Refresh tasks", error));
}

function TasksActions() {
  const app = useApp();
  const shown = useValue(filters);
  const filtering = () => shown().filtering;
  return (
    <>
      <span id="tasks-filter" style={{ display: "contents" }}>
        <TabAction
          icon="filter"
          active={filtering()}
          tip={
            filtering()
              ? "Task filters are active. Click to change the filters."
              : "Showing all tasks. Click to filter by status, direction, or agent."
          }
          reset={resetTaskFilters}
          run={(anchor) => openTaskFilterMenu(app, anchor)}
        />
      </span>
      <TabAction icon="refresh" tip="Refresh the task list." run={() => refreshTasks(app)} />
    </>
  );
}

const STATUS_CLASS: Record<TaskStatus, string> = {
  queued: "queued",
  accepted: "accepted",
  working: "working",
  checking: "checking",
  done: "done",
  failed: "failed",
  canceled: "canceled",
};

function TasksView(props: ViewProps) {
  const app = useApp();
  const tasks = app.services.tasks;
  const feed = useValue(tasks.feed.value);
  const loadError = useValue(tasks.feed.error);
  const status = useValue(app.hub.status);
  const shownFilters = useValue(filters);
  const picked = useValue(selection);
  const now = useMinuteClock();
  let root!: HTMLElement;
  createEffect(
    () => props.visible(),
    (visible) => {
      if (!visible) return;
      const release = tasks.retain();
      // Entering the page reads the board again.
      void tasks.feed.refresh().catch(() => {});
      return release;
    },
  );
  onSettled(() => focusOnRequest(app, () => root));

  const all = () => feed() ?? [];
  const rows = createMemo(() => taskRows(all(), shownFilters()));
  // Selection is pruned against every task, never the filter.
  createEffect(all, (list) => selection.set(selection.get().prune(list)));

  const click = (event: MouseEvent, task: Task) => {
    const current = selection.get();
    if (event.shiftKey) selection.set(current.range(task, rows().visible, event.ctrlKey));
    else if (event.ctrlKey || event.metaKey) selection.set(current.toggle(task));
    else {
      selection.set(current.only(task));
      openTask(app, task.id);
    }
  };
  const menu = (event: MouseEvent, task: Task) => {
    event.preventDefault();
    const current = selection.get();
    const next = current.has(task) ? current.anchoredAt(task) : current.only(task);
    selection.set(next);
    const items = taskMenu(app, task, next.for(task, all()));
    if (items.length) openMenu(event.clientX, event.clientY, items);
  };

  const empty = () =>
    all().length === 0
      ? status().kind === "connected"
        ? "No tasks yet. Right-click an agent to spawn a worker."
        : `daemon ${status().kind}`
      : "No tasks match the current filters.";

  return (
    <section class="tasks-board" aria-label="Tasks" ref={root}>
      <QueueHead page="tasks">
        <TasksActions />
      </QueueHead>
      <Show when={loadError()}>
        {(error) => (
          <p class="tasks-note danger" role="alert">
            {error()}
          </p>
        )}
      </Show>
      <Show
        when={rows().visible.length}
        fallback={
          <Show when={feed() || status().kind !== "connected"}>
            <p class="tasks-note">{empty()}</p>
          </Show>
        }
      >
        <p class="tasks-header">{headerText(rows(), all().length, shownFilters().filtering, picked().ids.size)}</p>
        <ul class="tasks-list" role="listbox" aria-multiselectable="true" aria-label="Tasks" ref={keyboardRows}>
          <For each={rows().visible} keyed={(task) => task.id}>
            {(task) => {
              const state = () => taskStatus(task().status);
              return (
                <li
                  role="option"
                  tabindex="-1"
                  aria-selected={picked().has(task()) ? "true" : "false"}
                  class={["task-row", STATUS_CLASS[state()], { selected: picked().has(task()) }]}
                  onClick={(event) => click(event, task())}
                  onContextMenu={(event) => menu(event, task())}
                >
                  <span class="task-line">
                    <span class="task-dot" aria-hidden="true" />
                    <span class="task-direction">{taskDirection(task())}</span>
                    <span class="task-status">{state()}</span>
                    <span class="task-age">{compactAge(task().updatedMs, now())}</span>
                  </span>
                  <span class="task-summary">{taskSummary(task())}</span>
                </li>
              );
            }}
          </For>
        </ul>
      </Show>
    </section>
  );
}

export const tasksView: ViewDefinition = {
  id: "tasks",
  icon: "check",
  title: () => "Tasks",
  component: TasksView,
};

export const tasksScreen: Screen = {
  id: "tasks",
  title: "Tasks",
  command: "sidebar.tasks",
  keys: ["F5"],
  shows: ({ view }) => view === "tasks",
  toggle: (app) => toggleScreen(app, "tasks"),
  refresh: (app) => refreshTasks(app),
};
