//! Tasks sidebar tab: the host's durable task board. Rows stay
//! compact; the full conversation and actions live in the task reader. Click opens a
//! task, Ctrl+click toggles it, Shift+click selects a range, right-click acts on the
//! selection.

import { createEffect, createMemo, For, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { compactAge, type TaskStatus, taskDirection, taskStatus, taskSummary } from "../../app/services/tasks";
import { Value } from "../../hub/value";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { fail } from "../../ui/kit/failure";
import { type MenuItem, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { openTask, taskMenu } from "../../views/tasks/taskActions";
import type { SidebarTab } from "../registry";
import { TabAction } from "../TabAction";
import {
  agentNames,
  DIRECTION_LABELS,
  type FilterSelection,
  headerText,
  TASK_DIRECTIONS,
  TASK_STATUSES,
  TaskFilters,
  TaskSelection,
  taskRows,
} from "./taskBoard";
import "./tasks.css";

/** Board state outlives the tab: filters and selection survive switching tabs. */
const filters = new TaskFilters();
const selection = new TaskSelection();
/** Bumped after a filter or selection change; both are plain mutable models. */
const revision = new Value(0);
const changed = () => revision.set(revision.get() + 1);

function resetTaskFilters(): void {
  filters.clear();
  changed();
}

function selectionItems<T>(
  all: string,
  choice: FilterSelection<T>,
  values: () => readonly T[],
  label: (value: T) => string,
): MenuItem[] {
  const listed = values();
  return [
    {
      label: all,
      checked: () => choice.allSelected,
      keepOpen: true,
      run: () => {
        choice.toggleAll();
        changed();
      },
    },
    ...listed.map(
      (value): MenuItem => ({
        label: label(value),
        checked: () => choice.contains(value),
        keepOpen: true,
        run: () => {
          choice.toggle(value, listed);
          changed();
        },
      }),
    ),
  ];
}

function filterItems(app: AppContext): MenuItem[] {
  const agents = () => agentNames(app.hub.sessions.get(), app.services.tasks.feed.value.get() ?? []);
  return [
    {
      label: "All tasks",
      checked: () => !filters.filtering,
      keepOpen: true,
      run: () => {
        filters.toggleAll();
        changed();
      },
    },
    {
      label: "Status",
      children: () =>
        selectionItems<TaskStatus>(
          "All statuses",
          filters.status,
          () => TASK_STATUSES,
          (status) => status,
        ),
    },
    {
      label: "Direction",
      children: () =>
        selectionItems(
          "All directions",
          filters.direction,
          () => TASK_DIRECTIONS,
          (d) => DIRECTION_LABELS[d],
        ),
    },
    { label: "Agent", children: () => selectionItems("All agents", filters.agent, agents, (name) => name) },
  ];
}

/** The filter menu under `anchor`, or under the tab's filter button (Task: Filter). */
export function openTaskFilterMenu(app: AppContext, anchor?: Element): void {
  if (anchor) {
    openMenuUnder(anchor, () => filterItems(app));
    return;
  }
  app.workspace.revealSidebarTab("tasks");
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
  const tick = useValue(revision);
  const filtering = () => (tick(), filters.filtering);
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
  done: "done",
  failed: "failed",
  canceled: "canceled",
};

function TasksTab() {
  const app = useApp();
  const tasks = app.services.tasks;
  const feed = useValue(tasks.feed.value);
  const loadError = useValue(tasks.feed.error);
  const status = useValue(app.hub.status);
  const tick = useValue(revision);
  onSettled(() => {
    const release = tasks.retain();
    // Entering the tab reads the board again.
    void tasks.feed.refresh().catch(() => {});
    // Ages tick by the minute at most; redraw them twice a minute.
    const timer = setInterval(changed, 30_000);
    return () => {
      clearInterval(timer);
      release();
    };
  });

  const all = () => feed() ?? [];
  const rows = createMemo(() => {
    tick();
    return taskRows(all(), filters);
  });
  // Selection is pruned against every task, never the filter.
  createEffect(all, (list) => selection.prune(list));

  const click = (event: MouseEvent, task: Task) => {
    if (event.shiftKey) selection.range(task, rows().visible, event.ctrlKey);
    else if (event.ctrlKey || event.metaKey) selection.toggle(task);
    else {
      selection.only(task);
      openTask(app, task.id);
    }
    changed();
  };
  const menu = (event: MouseEvent, task: Task) => {
    event.preventDefault();
    if (!selection.has(task)) selection.only(task);
    else selection.anchor = task.id;
    changed();
    const items = taskMenu(app, task, selection.for(task, all()));
    if (items.length) openMenu(event.clientX, event.clientY, items);
  };

  const empty = () =>
    all().length === 0
      ? status().kind === "connected"
        ? "No delegated tasks yet. Right-click an agent to send a task."
        : `daemon ${status().kind}`
      : "No tasks match the current filters.";

  return (
    <section class="tasks-board" aria-label="Tasks">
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
        <p class="tasks-header">{(tick(), headerText(rows(), all().length, filters.filtering, selection.ids.size))}</p>
        <ul class="tasks-list" role="listbox" aria-multiselectable="true" aria-label="Tasks">
          <For each={rows().visible} keyed={(task) => task.id}>
            {(task) => {
              const state = () => taskStatus(task().status);
              return (
                <li
                  role="option"
                  aria-selected={(tick(), selection.has(task())) ? "true" : "false"}
                  class={["task-row", STATUS_CLASS[state()], { selected: (tick(), selection.has(task())) }]}
                  onClick={(event) => click(event, task())}
                  onContextMenu={(event) => menu(event, task())}
                >
                  <span class="task-line">
                    <span class="task-dot" aria-hidden="true" />
                    <span class="task-direction">{taskDirection(task())}</span>
                    <span class="task-status">{state()}</span>
                    <span class="task-age">{(tick(), compactAge(task().updatedMs))}</span>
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

export const tasksTab: SidebarTab = {
  id: "tasks",
  title: "Tasks",
  icon: "check",
  key: "F5",
  order: 5,
  component: TasksTab,
  actions: TasksActions,
  refresh: (app) => refreshTasks(app),
};
