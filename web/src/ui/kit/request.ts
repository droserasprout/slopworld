//! A component's daemon read that follows a reactive input (`hub/latestRequest.ts`).

import { type Accessor, createEffect, createSignal, onCleanup } from "solid-js";
import type { Hub } from "../../hub/hub";
import { LatestRequest, type LatestRequestOptions } from "../../hub/latestRequest";
import { describeError } from "../../protocol/wire";
import { useValue } from "../reactive";

export interface DaemonRequest<T> {
  readonly value: Accessor<T | undefined>;
  readonly busy: Accessor<boolean>;
  readonly error: Accessor<string | null>;
  /** Ask again for the same input. */
  readonly retry: () => void;
}

/**
 * Ask `load` whenever `input` changes; undefined asks nothing. An input that throws
 * shows its error instead. The request belongs to the connection the component started
 * on unless `options.generation` names another.
 */
export function useDaemonRequest<I, T>(
  hub: Hub,
  input: () => I | undefined,
  load: (input: I) => Promise<T>,
  options: Omit<LatestRequestOptions, "timers"> = {},
): DaemonRequest<T> {
  const request = new LatestRequest(hub, load, options);
  const [attempt, setAttempt] = createSignal(0);
  createEffect(
    () => {
      attempt();
      try {
        return { input: input(), failure: null };
      } catch (failure) {
        return { input: undefined, failure: describeError(failure) };
      }
    },
    ({ input, failure }) => request.ask(input, failure),
  );
  onCleanup(() => request.stop());
  return {
    value: useValue(request.value),
    busy: useValue(request.busy),
    error: useValue(request.error),
    retry: () => setAttempt((count) => count + 1),
  };
}
