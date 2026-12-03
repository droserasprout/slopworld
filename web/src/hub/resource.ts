//! One daemon-backed value with authoritative refresh.
//!
//! Ownership rules (ported from the mod's `SnapshotRequest`):
//! - A refresh publishes only if it is still the newest request and the connection
//!   generation it started on is still current.
//! - Push events named in `refreshOn` never overwrite state; they trigger a refresh.
//!   `applyPush` may publish a push directly when the push carries the full value;
//!   that supersedes any read already in flight.
//! - Concurrent `refresh()` callers share the winning result.
//! - Loading is lazy: the first `retain()` starts it, the last `release()` stops
//!   following pushes and reconnects. The value stays cached.

import type { EventCase, EventValue, Hub } from "./hub";
import { describeError } from "../protocol/wire";
import { Value } from "./value";

export interface ResourceOptions<T, C extends EventCase = EventCase> {
  load(hub: Hub): Promise<T>;
  /** Socket events that make the current value stale. */
  refreshOn?: readonly C[];
  /** Publish a push directly instead of refreshing. Return undefined to refresh instead. */
  applyPush?: (kind: C, value: EventValue<C>) => T | undefined;
}

export class Resource<T, C extends EventCase = EventCase> {
  readonly value = new Value<T | null>(null);
  readonly error = new Value<string | null>(null);
  readonly loading = new Value(false);

  #revision = 0;
  #refs = 0;
  #pending: Promise<void> | null = null;
  #detach: (() => void)[] = [];

  #endpoint: number | undefined;

  constructor(
    readonly hub: Hub,
    readonly options: ResourceOptions<T, C>,
  ) {
    this.#endpoint = hub.endpointIdentity?.get();
  }

  retain(): () => void {
    if (this.#refs++ === 0) this.#attach();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (--this.#refs === 0) this.#detachAll();
    };
  }

  /** Authoritative read. Resolves once the newest outstanding read settles. */
  refresh(): Promise<void> {
    this.#resetEndpoint();
    const revision = ++this.#revision;
    const generation = this.hub.generation;
    if (!this.hub.connected) return Promise.resolve();
    this.loading.set(true);
    const run = (async () => {
      try {
        const next = await this.options.load(this.hub);
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        this.error.set(null);
        this.value.set(next);
      } catch (error) {
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        this.error.set(describeError(error));
      } finally {
        if (revision === this.#revision) this.loading.set(false);
      }
    })();
    this.#pending = run;
    return run.then(() => (this.#pending && this.#pending !== run ? this.#pending : undefined));
  }

  /** Publish a locally known newer value (e.g. a mutation reply); stale reads lose. */
  publish(value: T): void {
    this.#revision++;
    this.loading.set(false);
    this.error.set(null);
    this.value.set(value);
  }

  #resetEndpoint(): void {
    const endpoint = this.hub.endpointIdentity?.get();
    if (endpoint === this.#endpoint) return;
    this.#endpoint = endpoint;
    this.#revision++;
    this.#pending = null;
    this.loading.set(false);
    this.error.set(null);
    this.value.set(null);
  }

  #attach(): void {
    const offEndpoint = this.hub.endpointIdentity?.subscribe(() => this.#resetEndpoint());
    if (offEndpoint) this.#detach.push(offEndpoint);
    this.#detach.push(this.hub.onConnected(() => void this.refresh()));
    for (const kind of this.options.refreshOn ?? []) {
      this.#detach.push(
        this.hub.on(kind, (pushed) => {
          const direct = this.options.applyPush?.(kind, pushed);
          if (direct === undefined) void this.refresh();
          else this.publish(direct);
        }),
      );
    }
    void this.refresh();
  }

  #detachAll(): void {
    for (const off of this.#detach.splice(0)) off();
  }
}
