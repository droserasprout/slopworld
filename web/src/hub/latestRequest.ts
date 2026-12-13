//! A daemon read that follows a changing input, such as a form's preview: each new input
//! replaces the request in flight, and only the newest reply on the connection it was
//! made for publishes. A reconnect asks again for an input that has no reply yet, so a
//! form that outlives its connection recovers. `ui/kit/request.ts` drives it from a component.

import { describeError } from "../protocol/wire";
import type { Hub } from "./hub";
import { Value } from "./value";

export interface LatestRequestOptions {
  /** Wait this long after the input last changed before asking. */
  readonly delay?: number;
  /** Ask again after a failure this many times, waiting a second longer each time. */
  readonly retries?: number;
  readonly timers?: {
    setTimeout(run: () => void, ms: number): unknown;
    clearTimeout(timer: unknown): void;
  };
}

export const NOT_CONNECTED = "Not connected to the daemon.";
export const CONNECTION_CHANGED = "Connection changed. Check the latest daemon state before retrying.";

export class LatestRequest<I, T> {
  readonly value = new Value<T | undefined>(undefined);
  /** True from a new input until its reply, also while the delay runs. */
  readonly busy = new Value(false);
  readonly error = new Value<string | null>(null);

  readonly #timers: NonNullable<LatestRequestOptions["timers"]>;
  /** Bumped by every new input and by `stop`; an older request never publishes. */
  #request = 0;
  #timer: unknown;
  /** The input asked for last, while it is to be followed across reconnects. */
  #input: { readonly input: I } | null = null;
  #unsubscribe: (() => void) | null = null;
  /** The input's reply is shown; it may itself be undefined. */
  #answered = false;

  constructor(
    private readonly hub: Hub,
    private readonly load: (input: I) => Promise<T>,
    private readonly options: LatestRequestOptions = {},
  ) {
    this.#timers = options.timers ?? {
      setTimeout: (run, ms) => setTimeout(run, ms),
      clearTimeout: (timer) => clearTimeout(timer as ReturnType<typeof setTimeout>),
    };
  }

  /** Ask for `input`, dropping the request in flight. Undefined asks nothing and shows `failure`, if any. */
  ask(input: I | undefined, failure: string | null = null): void {
    const request = this.#supersede();
    this.#answered = false;
    this.value.set(undefined);
    this.error.set(failure);
    this.busy.set(input !== undefined && failure === null);
    if (input === undefined || failure !== null) {
      this.#follow(null);
      return;
    }
    this.#follow({ input });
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
    this.#follow(null);
  }

  #follow(input: { readonly input: I } | null): void {
    this.#input = input;
    if (input && !this.#unsubscribe) this.#unsubscribe = this.hub.onConnected(() => this.#reconnected());
    if (!input && this.#unsubscribe) {
      this.#unsubscribe();
      this.#unsubscribe = null;
    }
  }

  /** A reply already shown stays; a failed or unanswered input asks the new connection. */
  #reconnected(): void {
    const followed = this.#input;
    if (followed && !this.#answered) this.ask(followed.input);
  }

  async #attempt(request: number, input: I, tries: number): Promise<void> {
    const current = () => request === this.#request;
    const generation = this.hub.generation;
    this.busy.set(true);
    this.error.set(null);
    try {
      this.#requireConnection(generation);
      const result = await this.load(input);
      this.#requireConnection(generation);
      if (!current()) return;
      this.#answered = true;
      this.value.set(result);
      this.busy.set(false);
    } catch (failure) {
      if (!current()) return;
      this.error.set(describeError(failure));
      this.busy.set(false);
      // A reply lost to a reconnect is asked again on the new connection instead.
      if (tries <= (this.options.retries ?? 0) && generation === this.hub.generation) {
        this.#timer = this.#timers.setTimeout(() => {
          this.#timer = undefined;
          void this.#attempt(request, input, tries + 1);
        }, 1000 * tries);
      }
    }
  }

  #requireConnection(generation: number): void {
    if (this.hub.generation !== generation) throw new Error(CONNECTION_CHANGED);
    if (!this.hub.connected) throw new Error(NOT_CONNECTED);
  }

  #supersede(): number {
    if (this.#timer !== undefined) this.#timers.clearTimeout(this.#timer);
    this.#timer = undefined;
    return ++this.#request;
  }
}
