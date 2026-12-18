//! One daemon-backed value with authoritative refresh.
//!
//! Ownership rules:
//! - A refresh publishes only if it is still the newest request and the connection
//!   generation it started on is still current.
//! - Push events named in `refreshOn` never overwrite state; they trigger a refresh.
//!   `applyPush` may publish a push directly when the push carries the full value;
//!   that supersedes any read already in flight.
//! - Concurrent `refresh()` callers share the winning result.
//! - Refreshes coalesce: while a read is in flight on the current connection, further
//!   `refresh()` calls (a burst of pushes, a mutation's own reload) share one trailing
//!   read that starts when it settles, instead of starting one read each. Every caller
//!   still gets a read that started after its call. A read that a `publish` already
//!   superseded is never joined: its result is dropped, so the next refresh starts its
//!   own read at once (a new search must not wait for the aborted one to settle). Reads
//!   have no timeout, so a read that hangs on a live connection holds back every later
//!   refresh on that connection (pushes, mutation reloads, Reload buttons) until it
//!   settles, a `publish` supersedes it, or the connection is replaced.
//! - Loading is lazy: the first `retain()` starts it, the last `release()` stops
//!   following pushes and reconnects. The value stays cached.
//! - A value with a build order (`stale`) arriving by several paths keeps the newest:
//!   an older push is ignored, a newer one is applied without superseding a read in
//!   flight (that read may have been built later still), and a read's result older than
//!   the value is dropped. Orders compare only within one connection, whose daemon
//!   numbered them.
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
   * Whether `next` is older than `current`, the value published on this connection; a
   * stale push or read result is dropped. Without it every result replaces the value.
   */
  stale?(next: T, current: T): boolean;
  /** Refresh after every reconnect (default); dependents opt out and let their owner refresh them. */
  connectRefresh?: boolean;
}

/** A read on one connection, and the single trailing read queued behind it. */
interface InFlight {
  generation: number;
  revision: number;
  /** Settles when the read has published or been dropped. */
  run: Promise<void>;
  next: Promise<void> | null;
  /** A newer read started after a `publish` dropped this one; it serves the queued callers. */
  replaced: boolean;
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
  #inflight: InFlight | null = null;
  #detach: (() => void)[] = [];

  #endpoint: number | undefined;
  /** The connection generation the current value was published on. */
  #valueGeneration = -1;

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
    const generation = this.hub.generation;
    const current = this.#inflight;
    if (current && current.generation === generation && current.revision === this.#revision) {
      // The read in flight may have been served before the caller's change: queue one
      // trailing read for every caller that arrives meanwhile.
      if (!current.next) {
        current.next = (async () => {
          await current.run;
          // A replaced connection refreshes on its own connect, and a replacing read
          // started after every caller queued here; `#settled` follows it.
          if (current.replaced) return;
          if (this.hub.generation === current.generation) await this.refresh();
        })();
        this.#pending = current.next;
      }
      return this.#settled(current.next);
    }
    if (current && current.generation === generation) current.replaced = true;
    const revision = ++this.#revision;
    this.loading.set(true);
    let settle!: () => void;
    const record: InFlight = {
      generation,
      revision,
      run: new Promise<void>((resolve) => (settle = resolve)),
      next: null,
      replaced: false,
    };
    this.#inflight = record;
    const run = (async () => {
      try {
        const next = await this.options.load(this.hub);
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        if (this.#stale(next)) return;
        this.error.set(null);
        this.#markPublished();
        this.value.set(next);
      } catch (error) {
        if (revision !== this.#revision || generation !== this.hub.generation) return;
        this.error.set(describeError(error));
      } finally {
        if (this.#inflight === record) this.#inflight = null;
        // A queued trailing read keeps `loading` set instead of flickering it off and on.
        const trailing = record.next !== null && this.hub.connected && generation === this.hub.generation;
        if (revision === this.#revision && !trailing) this.loading.set(false);
        settle();
      }
    })();
    this.#pending = run;
    return this.#settled(run);
  }

  async #settled(run: Promise<void>): Promise<void> {
    let last = run;
    await last;
    while (this.#pending && this.#pending !== last) {
      last = this.#pending;
      await last;
    }
  }

  /** Whether `next` is older than the value published on this connection. */
  #stale(next: T): boolean {
    const current = this.value.get();
    const { stale } = this.options;
    return !!stale && current !== null && this.#valueGeneration === this.hub.generation && stale(next, current);
  }

  /** A push with a build order: a read in flight is compared when it lands, not dropped. */
  #publishOrdered(value: T): void {
    this.#markPublished();
    this.error.set(null);
    this.value.set(value);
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
    this.#inflight = null;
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
          if (direct === undefined) {
            this.#cancelSnapshotWait();
            void this.refresh();
          } else if (!this.options.stale) this.publish(direct);
          // An older build arriving late leaves the value and any read in flight alone.
          else if (!this.#stale(direct)) this.#publishOrdered(direct);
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
    this.#valueGeneration = this.hub.generation;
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
