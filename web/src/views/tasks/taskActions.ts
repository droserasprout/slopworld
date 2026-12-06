//! Task state changes and their menus and confirmations. The
//! sidebar rows, the task reader and the palette all act through here.

import type { AppContext } from "../../app/context";
import {
  SETTABLE_STATUSES,
  taskCanCancel,
  taskCounterpart,
  taskIncoming,
  taskIsClosed,
  taskIsWorker,
  taskStatus,
} from "../../app/services/tasks";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { fail } from "../../ui/kit/failure";
import type { MenuItem } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { openTerminal } from "../agents/sessionUi";

/** One reader pane shows the chosen task; opening another task reuses it. */
export function openTask(app: AppContext, id: string): void {
  app.workspace.open("task", { id }, { reuseBy: [] });
}

export function setTaskStatus(app: AppContext, task: Task, status: string): void {
  void app.services.tasks.update(task.id, status, "").catch((error) => fail("Change status", error));
}

/** Status rows for an open incoming task; the current status is disabled. */
export function statusItems(app: AppContext, task: Task): MenuItem[] {
  if (!taskIncoming(task) || taskIsClosed(task)) return [];
  return SETTABLE_STATUSES.map((status) => ({
    label: status,
    disabled: taskStatus(task.status) === status,
    run: () => setTaskStatus(app, task, status),
  }));
}

/** The row menu; `selection` is every selected task when the row is one of them. */
export function taskMenu(app: AppContext, task: Task, selection: readonly Task[] = [task]): MenuItem[] {
  const items = statusItems(app, task);
  const cancelable = selection.filter(taskCanCancel);
  if (cancelable.length) {
    items.push({
      label: cancelable.length === 1 ? "Cancel" : `Cancel ${cancelable.length} selected tasks`,
      run: () => cancelTasks(app, cancelable),
    });
  }
  const counterpart = app.hub.sessions.get().find(({ name }) => name === taskCounterpart(task));
  if (counterpart) {
    items.push({
      label: "Open agent terminal",
      disabled: !counterpart.runtime?.alive,
      run: () => openTerminal(app, counterpart.name),
    });
  }
  const removable = selection.filter(taskIsClosed);
  if (removable.length) {
    items.push({
      label: removable.length === 1 ? "Remove" : `Remove ${removable.length} selected tasks`,
      run: () => removeTasks(app, removable),
    });
  }
  return items;
}

export function cancelTasks(app: AppContext, tasks: readonly Task[]): void {
  if (!tasks.length) return;
  let prompt =
    tasks.length === 1
      ? `Cancel task '${tasks[0]!.id}'? The daemon will cancel it for both participants.`
      : `Cancel ${tasks.length} selected tasks? The daemon will cancel them for both participants.`;
  if (tasks.some(taskIsWorker)) {
    prompt += " Canceling a worker task prevents further task updates but does not stop its process.";
  }
  const ids = tasks.map(({ id }) => id);
  confirmDialog(
    prompt,
    () => {
      void app.services.tasks.cancelMany(ids).catch((error) => fail("Cancel", error));
    },
    true,
  );
}

export function removeTasks(app: AppContext, tasks: readonly Task[]): void {
  if (!tasks.length) return;
  const prompt =
    tasks.length === 1
      ? `Remove task '${tasks[0]!.id}'? The daemon will remove it from both participants' task lists.`
      : `Remove ${tasks.length} selected tasks? The daemon will remove them from both participants' task lists.`;
  const ids = tasks.map(({ id }) => id);
  confirmDialog(
    prompt,
    () => {
      void app.services.tasks.removeMany(ids).catch((error) => fail("Remove", error));
    },
    true,
  );
}
