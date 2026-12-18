//! Whole tasks for the views that show their text (the task reader and a card's feed).
//! The task feed holds list rows only, so these read each shown task by ID through
//! the service's shared whole-task cache: only a task whose row changed is read again,
//! only while the view is shown, and the last answer stays meanwhile.

import { type Accessor, createEffect, createMemo } from "solid-js";
import type { AppContext } from "../../app/context";
import { Tasks } from "../../app/services/tasks";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../../ui/reactive";

/**
 * What the shown rows want read: their IDs and change times, plus the poll count
 * while any of them is missing or older than its row, so a failed read is retried.
 */
export function wantedKey(listed: readonly Task[], whole: ReadonlyMap<string, Task>, polls: number): string {
  const stale = listed.some((row) => !Tasks.fresh(whole.get(row.id), row));
  return JSON.stringify([stale ? polls : -1, ...listed.map((row) => [row.id, String(row.updatedMs)])]);
}

/** The listed tasks among `ids`, whole, in `ids` order; a task not yet read is left out. */
export function useFullTasks(
  app: AppContext,
  ids: Accessor<readonly string[]>,
  visible: Accessor<boolean>,
): Accessor<readonly Task[]> {
  const tasks = app.services.tasks;
  const feed = useValue(tasks.feed.value);
  const whole = useValue(tasks.wholeTasks);
  const polls = useValue(tasks.polls);
  // The shown rows, keyed by their IDs and change times, so the effect reruns only
  // when a shown task changes or, while one is stale, the feed polls again; hidden,
  // nothing is wanted and the last answer stays.
  const wanted = createMemo(
    (): { rows: readonly Task[]; key: string } | undefined => {
      if (!visible()) return undefined;
      const rows = feed() ?? [];
      const listed = ids().flatMap((id) => rows.find((row) => row.id === id) ?? []);
      return { rows: listed, key: wantedKey(listed, whole(), polls()) };
    },
    { equals: (a, b) => a?.key === b?.key },
  );
  createEffect(wanted, (shown) => {
    for (const row of shown?.rows ?? []) void tasks.whole(row);
  });
  return () => ids().flatMap((id) => whole().get(id) ?? []);
}
