//! Task palette commands: each picks a task from
//! the current board, and Set Status then picks the status.

import type { AppContext } from "../../app/context";
import {
  SETTABLE_STATUSES,
  taskCanCancel,
  taskIncoming,
  taskIsClosed,
  taskLabel,
  taskStatus,
} from "../../app/services/tasks";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { openTaskFilterMenu, refreshTasks } from "../../sidebar/tasks/TasksTab";
import { openPaletteAt } from "../../ui/CommandPalette";
import { fail } from "../../ui/kit/failure";
import type { Command, CommandChoice } from "../../workspace/commands";
import { cancelTasks, openTask, removeTasks, setTaskStatus } from "./taskActions";

export function taskCommands(app: AppContext): Command[] {
  const { tasks } = app.services;
  const pick = (
    include: (task: Task) => boolean,
    empty: string,
    choose: (task: Task) => CommandChoice,
  ): CommandChoice[] => {
    const list = (tasks.feed.value.get() ?? []).filter((task) => task.id && include(task)).map(choose);
    return list.length ? list : [{ label: empty, enabled: () => false }];
  };
  const picker = (id: string, title: string, entries: () => CommandChoice[]): Command => {
    const children = () => {
      // The palette reads the board as it stands; refresh it for the next look.
      void tasks.feed.refresh().catch(() => {});
      return entries();
    };
    return {
      id,
      title,
      category: "Task",
      children,
      run: () => openPaletteAt(app, { title: `Task: ${title}`, command: id, entries: children }),
    };
  };
  const action =
    (run: (task: Task) => void) =>
    (task: Task): CommandChoice => ({ label: taskLabel(task), run: () => run(task) });

  // A child level can outlive completion, removal or reassignment; resolve again.
  const statusTarget = (id: string) => {
    const task = tasks.find(id);
    return task && taskIncoming(task) && !taskIsClosed(task) ? task : undefined;
  };
  const statusChoices = (id: string): CommandChoice[] => {
    const task = statusTarget(id);
    if (!task) return [{ label: "(task is no longer available for status updates)", enabled: () => false }];
    return SETTABLE_STATUSES.map((status) => ({
      label: status,
      enabled: () => taskStatus(task.status) !== status,
      run: () => {
        const current = statusTarget(id);
        if (!current) fail("Change status", "task is no longer available for status updates");
        else if (taskStatus(current.status) !== status) setTaskStatus(app, current, status);
      },
    }));
  };

  return [
    picker("task.open", "Open", () =>
      pick(
        () => true,
        "(no tasks)",
        action((task) => openTask(app, task.id)),
      ),
    ),
    picker("task.cancel", "Cancel", () =>
      pick(
        taskCanCancel,
        "(no cancelable tasks)",
        action((task) => cancelTasks(app, [task])),
      ),
    ),
    picker("task.remove", "Remove", () =>
      pick(
        taskIsClosed,
        "(no completed tasks)",
        action((task) => removeTasks(app, [task])),
      ),
    ),
    picker("task.status", "Set Status", () =>
      pick(
        (task) => taskIncoming(task) && !taskIsClosed(task),
        "(no incoming tasks to update)",
        (task) => ({ label: taskLabel(task), children: () => statusChoices(task.id) }),
      ),
    ),
    { id: "task.filter", title: "Filter", category: "Task", run: () => openTaskFilterMenu(app) },
    { id: "tasks.refresh", title: "Refresh", category: "Tasks", group: "Refresh", run: () => refreshTasks(app) },
  ];
}
