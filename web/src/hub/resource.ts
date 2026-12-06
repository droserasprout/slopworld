//! One daemon-backed value with authoritative refresh.
//!
//! Ownership rules:
//! - A refresh publishes only if it is still the newest request and the connection
//!   generation it started on is still current.
//! - Push events named in `refreshOn` never overwrite state; they trigger a refresh.
//!   `applyPush` may publish a push directly when the push carries the full value;
//!   that supersedes any read already in flight.
//! - Concurrent `refresh()` callers share the winning result.
//! - Loading is lazy: the first `retain()` starts it, the last `release()` stops
//!   following pushes and reconnects. The value stays cached.
//! - A `snapshot` value arrives in the socket's first messages (the daemon's
//!   `send_initial_snapshot`), so a connect reads nothing over HTTP and
//!   applies those pushes directly. Only a missing push falls back to a read.

import { describeError } from "../protocol/wire";
import type { EventCase, EventValue, Hub } from "./hub";
import { Value } from "./value";

/** How long a `snapshot` resource waits for its push after a connect before reading. */
const SNAPSHOT_GRACE_MS = 2000;

export interface ResourceOptions<T, C extends EventCase = EventCase> {
  load(hub: Hub): Promise<T>;
  /** Socket events that make the current value stale. */
  refreshOn?: readonly C[];
  /** Publish a push directly instead of refreshing. Return undefined to refresh instead. */
  applyPush?(kind: C, value: EventValue<C>): T | undefined;
  /**
   * The daemon pushes this value right after every connect (to clients allowed to
   * read it): skip the HTTP read on connect unless no value arrives meanwhile.
   */
  snapshot?: boolean;
  /**
   * Refresh after every reconnect (the default). A value whose reads depend on another
   * resource opts out and lets that owner refresh it once its own value is current.
   */
  connectRefresh?: boolean;
}

export class Resource<T, C extends EventCase = EventCase> {
  readonly value = new Value<T | null>(null);
  readonly error = new Value<string | null>(null);
  readonly loading = new Value(false);

  #revision = 0;
  /** Counts values published, by a read or a push. */
  #published = 0;
  #refs = 0;
  #snapshotTimer: unknown = null;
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
    // Offline there is nothing to read. Leave the revision alone: a read still in
    // flight from the lost connection must clear `loading` when it settles.
    if (!this.hub.connected) return Promise.resolve();
    const revision = ++this.#revision;
    const generation = this.hub.generation;
    this.loading.set(true);
    const run = (async () => {
      try {
        const next = await this.options.load(this.hub);
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        this.error.set(null);
        this.#markPublished();
        this.value.set(next);
      } catch (error) {
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        this.error.set(describeError(error));
      } finally {
        if (revision === this.#revision) this.loading.set(false);
      }
    })();
    this.#pending = run;
    return this.#settled(run);
  }

  /** Wait for `run`, then for every newer read that superseded it meanwhile. */
  async #settled(run: Promise<void>): Promise<void> {
    let last = run;
    await last;
    while (this.#pending && this.#pending !== last) {
      last = this.#pending;
      await last;
    }
  }

  /** Publish a locally known newer value (e.g. a mutation reply); stale reads lose. */
  publish(value: T): void {
    this.#revision++;
    this.#markPublished();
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
    this.#detach.push(
      this.hub.onConnected((generation) => {
        if (this.options.snapshot) this.#awaitSnapshot(generation);
        else if (this.options.connectRefresh !== false) void this.refresh();
      }),
    );
    for (const kind of this.options.refreshOn ?? []) {
      this.#detach.push(
        this.hub.on(kind, (pushed) => {
          const direct = this.options.applyPush?.(kind, pushed);
          if (direct !== undefined) this.publish(direct);
          else {
            // The push is the snapshot the connect waits for; its read is now running.
            this.#cancelSnapshotWait();
            void this.refresh();
          }
        }),
      );
    }
    void this.refresh();
  }

  #awaitSnapshot(generation: number): void {
    this.#cancelSnapshotWait();
    const published = this.#published;
    this.#snapshotTimer = this.hub.clock.setTimeout(() => {
      this.#snapshotTimer = null;
      if (this.#refs && generation === this.hub.generation && published === this.#published) void this.refresh();
    }, SNAPSHOT_GRACE_MS);
  }

  #markPublished(): void {
    this.#published++;
    this.#cancelSnapshotWait();
  }

  #cancelSnapshotWait(): void {
    if (this.#snapshotTimer === null) return;
    this.hub.clock.clearTimeout(this.#snapshotTimer);
    this.#snapshotTimer = null;
  }

  #detachAll(): void {
    this.#cancelSnapshotWait();
    for (const off of this.#detach.splice(0)) off();
  }
}
