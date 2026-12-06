//! Whether the page is shown, and polling that pauses while it is not.
//!
//! A background browser tab keeps its timers and sockets. Work whose only reader is
//! the screen (terminal frames, board and file polls) stops while the page is hidden
//! and catches up once when it shows again.

export interface PageVisibility {
  hidden(): boolean;
  /** Called with the new state on every change; returns the unsubscribe. */
  subscribe(listener: (hidden: boolean) => void): () => void;
}

/** The document's visibility; always shown where there is no document (tests, workers). */
export const documentVisibility: PageVisibility = {
  hidden: () => typeof document !== "undefined" && document.hidden,
  subscribe(listener) {
    if (typeof document === "undefined") return () => {};
    const changed = () => listener(document.hidden);
    document.addEventListener("visibilitychange", changed);
    return () => document.removeEventListener("visibilitychange", changed);
  },
};

/** Test and embedding helper: visibility set by hand. */
export class ManualVisibility implements PageVisibility {
  #hidden: boolean;
  readonly #listeners = new Set<(hidden: boolean) => void>();

  constructor(hidden = false) {
    this.#hidden = hidden;
  }

  hidden(): boolean {
    return this.#hidden;
  }

  subscribe(listener: (hidden: boolean) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  set(hidden: boolean): void {
    if (hidden === this.#hidden) return;
    this.#hidden = hidden;
    for (const listener of [...this.#listeners]) listener(hidden);
  }
}

/**
 * Run `tick` every `intervalMs` while the page is shown. A hidden page skips its ticks,
 * and showing it again runs one at once instead of waiting for the next interval.
 */
export function visiblePoll(page: PageVisibility, intervalMs: number, tick: () => void): () => void {
  const timer = setInterval(() => {
    if (!page.hidden()) tick();
  }, intervalMs);
  const off = page.subscribe((hidden) => {
    if (!hidden) tick();
  });
  return () => {
    clearInterval(timer);
    off();
  };
}
