//! Page visibility, and polling that pauses while the page is hidden.

export interface PageVisibility {
  hidden(): boolean;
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

/** Tick every `intervalMs` while shown; showing the page again ticks at once. */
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
