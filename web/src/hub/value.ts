//! Minimal observable value. The hub stays framework-free; the UI adapts these to signals.

export type Listener<T> = (value: T) => void;

/**
 * Where a throwing listener's error goes. A listener belongs to some view or service;
 * its failure must not stop the remaining listeners or the hub transition publishing
 * the value, so it is rethrown outside that call stack. Tests replace `report`.
 */
export const listenerErrors = {
  report(error: unknown): void {
    queueMicrotask(() => {
      throw error;
    });
  },
};

/** Call every listener with `value`, isolating each one's failure. */
export function notify<T>(listeners: Iterable<Listener<T>>, value: T): void {
  for (const listener of [...listeners]) {
    try {
      listener(value);
    } catch (error) {
      listenerErrors.report(error);
    }
  }
}

export class Value<T> {
  #value: T;
  readonly #listeners = new Set<Listener<T>>();

  constructor(initial: T) {
    this.#value = initial;
  }

  get(): T {
    return this.#value;
  }

  set(value: T): void {
    if (Object.is(value, this.#value)) return;
    this.#value = value;
    notify(this.#listeners, value);
  }

  subscribe(listener: Listener<T>): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }
}
