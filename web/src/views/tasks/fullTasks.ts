//! Whole tasks for the views that show their text (the task reader and a card's feed).
//! The task feed holds list rows only, so these read each shown task by ID through
//! the service's shared whole-task cache: only a task whose row changed is read again,
//! only while the view is shown, and the last answer stays meanwhile.

import { type Accessor, createEffect, createMemo, createSignal } from "solid-js";
import type { AppContext } from "../../app/context";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../../ui/reactive";

/** The listed tasks among `ids`, whole, in `ids` order; a task not yet read is left out. */
export function useFullTasks(
  app: AppContext,
  ids: Accessor<readonly string[]>,
  visible: Accessor<boolean>,
): Accessor<readonly Task[]> {
  const tasks = app.services.tasks;
  const feed = useValue(tasks.feed.value);
  const [read, setRead] = createSignal<ReadonlyMap<string, Task>>(new Map());
  // The shown rows, keyed by their IDs and change times, so the effect reruns only
  // when a shown task changes; hidden, nothing is wanted and the last answer stays.
  const wanted = createMemo(
    (): { rows: readonly Task[]; key: string } | undefined => {
      if (!visible()) return undefined;
      const rows = feed() ?? [];
      const listed = ids().flatMap((id) => rows.find((row) => row.id === id) ?? []);
      return { rows: listed, key: JSON.stringify(listed.map((row) => [row.id, String(row.updatedMs)])) };
    },
    { equals: (a, b) => a?.key === b?.key },
  );
  createEffect(wanted, (shown) => {
    if (!shown) return;
    const listed = shown.rows;
    let current = true;
    void Promise.all(listed.map((row) => tasks.whole(row))).then((found) => {
      if (!current) return;
      setRead(new Map(found.filter((task): task is Task => !!task).map((task) => [task.id, task])));
    });
    return () => {
      current = false;
    };
  });
  return () => ids().flatMap((id) => read().get(id) ?? []);
}
