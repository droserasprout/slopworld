//! Adapts framework-free hub values to Solid accessors.

import { type Accessor, createSignal, onSettled } from "solid-js";
import type { Value } from "../hub/value";

/** Track a hub value for the lifetime of the calling component. */
export function useValue<T>(value: Value<T>): Accessor<T> {
  const [get, set] = createSignal<T>(() => value.get());
  onSettled(() => {
    // Catch up with anything published between creation and subscription.
    set(() => value.get());
    return value.subscribe((next) => set(() => next));
  });
  return get;
}
