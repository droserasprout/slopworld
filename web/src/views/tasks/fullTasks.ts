//! Whole tasks for the views that show their text (the task reader and a card's feed).
//! The task feed holds list rows only, so these read each shown task by ID, again
//! whenever the feed's revision moves, and keep the last answer meanwhile.

import { type Accessor, createEffect, createSignal } from "solid-js";
import type { AppContext } from "../../app/context";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../../ui/reactive";

/** The listed tasks among `ids`, whole, in `ids` order; a task not yet read is left out. */
export function useFullTasks(app: AppContext, ids: Accessor<readonly string[]>): Accessor<readonly Task[]> {
  const tasks = app.services.tasks;
  const feed = useValue(tasks.feed.value);
  const [read, setRead] = createSignal<ReadonlyMap<string, Task>>(new Map());
  // One string, so the reads repeat only when the shown IDs or the feed's revision change.
  const wanted = (): string => {
    const rows = feed();
    const listed = ids().filter((id) => rows?.some((row) => row.id === id));
    return JSON.stringify([tasks.revisionOf(rows) ?? "", ...listed]);
  };
  createEffect(wanted, (key) => {
    const [, ...listed] = JSON.parse(key) as string[];
    let current = true;
    void Promise.all(listed.map((id) => tasks.full(id).catch(() => read().get(id)))).then((found) => {
      if (!current) return;
      setRead(new Map(found.filter((task): task is Task => !!task).map((task) => [task.id, task])));
    });
    return () => {
      current = false;
    };
  });
  return () => ids().flatMap((id) => read().get(id) ?? []);
}
