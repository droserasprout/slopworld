//! A daemon read that follows a changing input, such as a form's preview: each new input
//! replaces the request in flight, and only the newest reply on the connection it was
//! made for publishes. `ui/kit/request.ts` drives it from a component.

import { describeError } from "../protocol/wire";
import type { Hub } from "./hub";
import { Value } from "./value";

export interface LatestRequestOptions {
  /** The connection the request belongs to; a later one fails it. Defaults to the current one. */
  readonly generation?: number;
  /** Wait this long after the input last changed before asking. */
  readonly delay?: number;
  /** Ask again after a failure this many times, waiting a second longer each time. */
  readonly retries?: number;
  readonly timers?: {
    setTimeout(run: () => void, ms: number): unknown;
    clearTimeout(timer: unknown): void;
  };
}

export class LatestRequest<I, T> {
  readonly value = new Value<T | undefined>(undefined);
  /** True from a new input until its reply, also while the delay runs. */
  readonly busy = new Value(false);
  readonly error = new Value<string | null>(null);

  readonly #generation: number;
  readonly #timers: NonNullable<LatestRequestOptions["timers"]>;
  /** Bumped by every new input and by `stop`; an older request never publishes. */
  #request = 0;
  #timer: unknown;

  constructor(
    private readonly hub: Hub,
    private readonly load: (input: I) => Promise<T>,
    private readonly options: LatestRequestOptions = {},
  ) {
    this.#generation = options.generation ?? hub.generation;
    this.#timers = options.timers ?? {
      setTimeout: (run, ms) => setTimeout(run, ms),
      clearTimeout: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>),
    };
  }

  /** Ask for `input`, dropping the request in flight. Undefined asks nothing and shows `failure`, if any. */
  ask(input: I | undefined, failure: string | null = null): void {
    const request = this.#supersede();
    this.value.set(undefined);
    this.error.set(failure);
    this.busy.set(input !== undefined && failure === null);
    if (input === undefined || failure !== null) return;
    const attempt = (tries: number) => {
      this.#timer = undefined;
      void this.#attempt(request, input, tries);
    };
    if (this.options.delay) this.#timer = this.#timers.setTimeout(() => attempt(1), this.options.delay);
    else attempt(1);
  }

  /** Drop the request in flight, as when its owner goes away. */
  stop(): void {
    this.#supersede();
  }

  async #attempt(request: number, input: I, tries: number): Promise<void> {
    const current = () => request === this.#request;
    this.busy.set(true);
    this.error.set(null);
    try {
      this.#requireConnection();
      const result = await this.load(input);
      this.#requireConnection();
      if (!current()) return;
      this.value.set(result);
      this.busy.set(false);
    } catch (failure) {
      if (!current()) return;
      this.error.set(describeError(failure));
      this.busy.set(false);
      if (tries <= (this.options.retries ?? 0) && this.#generation === this.hub.generation) {
        this.#timer = this.#timers.setTimeout(() => {
          this.#timer = undefined;
          void this.#attempt(request, input, tries + 1);
        }, 1000 * tries);
      }
    }
  }

  #requireConnection(): void {
    if (!this.hub.connected || this.hub.generation !== this.#generation)
      throw new Error("Connection changed. Check the latest daemon state before retrying.");
  }

  #supersede(): number {
    if (this.#timer !== undefined) this.#timers.clearTimeout(this.#timer);
    this.#timer = undefined;
    return ++this.#request;
  }
}
