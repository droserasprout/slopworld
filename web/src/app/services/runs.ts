//! Flow runs: run lists, one run's detail, run actions, removing ended runs, and starting and
//! dry-running flows.
//!
//! The daemon owns runs (`/api/runs`). Lists are conditional reads (`since=REVISION`,
//! `unchanged` keeps the held value), one per filter (`project`, `flow`, `live`) while a view
//! holds it, refreshed by every `runs` push. A run's detail is held per ID while a view shows
//! it and read again only when a `runs` push names it (an empty list names every run). Both
//! publish through `Resource`, so a reply from a replaced connection or an overtaken read never
//! lands. An action's reply is the run's new summary; the detail and lists are read again on
//! the connection the action ran on, never on a later one, where its outcome is unknown.
//!
//! Starting a flow with a key value that already has a live run is refused (409); the refusal
//! names the live run (`LiveKeyRefusal`); any other conflict passes through as the daemon sent it.

import { create } from "@bufbuild/protobuf";
import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { Value } from "../../hub/value";
import {
  type FlowDryRunReply,
  type FlowSource,
  type RunDetail,
  type RunSummary,
  RunSummarySchema,
  type RunsRemoved,
  type RunsReply,
} from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { DaemonHttpError } from "../../transport/types";
import { requireConnection } from "./connection";
import { HOST } from "./tasks";

const RUN_STATUSES = ["running", "waiting", "needs_you", "uncertain", "done", "failed", "cancelled"] as const;
type RunStatus = (typeof RUN_STATUSES)[number];

const LIVE: ReadonlySet<string> = new Set(["running", "waiting", "needs_you", "uncertain"]);

const STATUS_LABELS: Record<RunStatus, string> = {
  running: "running",
  waiting: "waiting",
  needs_you: "needs you",
  uncertain: "uncertain",
  done: "done",
  failed: "failed",
  cancelled: "cancelled",
};

/** A run that has not ended: it may still act, wait or ask. */
export function isLive(run: Pick<RunSummary, "status">): boolean {
  return LIVE.has(run.status);
}

/** The runs Clear removes: done and cancelled ones. A failed run stays until it is removed itself. */
export function clearable<T extends Pick<RunSummary, "status">>(runs: readonly T[]): T[] {
  return runs.filter(({ status }) => status === "done" || status === "cancelled");
}

/** How a status reads; an unknown wire value shows as itself. */
export function statusLabel(status: string): string {
  return STATUS_LABELS[status as RunStatus] ?? status;
}

/** The flow and run an author label (`flow:NAME#RUN`) names, or null for any other author. */
export function parseRunLabel(label: string): { flow: string; run: string } | null {
  const match = /^flow:([^#\s]+)#(\S+)$/.exec(label);
  return match ? { flow: match[1]!, run: match[2]! } : null;
}

export interface RunFilter {
  readonly project?: string;
  readonly flow?: string;
  readonly live?: boolean;
}

/** A live run parked on you: on its decision, or on retry or skip of an interrupted call. */
export function needsYou(run: Pick<RunSummary, "status">): boolean {
  return run.status === "needs_you" || run.status === "uncertain";
}

/** Newest change first; ties by ID, so a list never reorders between equal reads. */
const newestFirst = (a: RunSummary, b: RunSummary) =>
  a.updatedMs === b.updatedMs ? a.id.localeCompare(b.id) : a.updatedMs > b.updatedMs ? -1 : 1;

export interface RunsByAttention {
  /** Parked on you. */
  readonly needsYou: RunSummary[];
  /** Live, acting or waiting on something else. */
  readonly running: RunSummary[];
  readonly ended: RunSummary[];
}

/** Runs by what they ask of you, newest change first in each group. */
export function runsByAttention(runs: readonly RunSummary[]): RunsByAttention {
  const sorted = [...runs].sort(newestFirst);
  return {
    needsYou: sorted.filter(needsYou),
    running: sorted.filter((run) => isLive(run) && !needsYou(run)),
    ended: sorted.filter((run) => !isLive(run)),
  };
}

/** The daemon refused a start: a run with the same key value is live. */
export class LiveKeyRefusal extends Error {
  constructor(
    message: string,
    /** The live run holding the key. */
    readonly run: RunSummary,
  ) {
    super(message);
  }
}

/** The run a refusal names in the daemon's wording, `live run RUN_ID holds key KEY`. */
export function statedLiveRun(message: string): string | undefined {
  return /\blive run (\S+) holds key\b/.exec(message)?.[1];
}

/** A run's held detail. */
export interface HeldRun {
  readonly value: Value<RunDetail | null>;
  readonly error: Value<string | null>;
  readonly loading: Value<boolean>;
  refresh(): Promise<void>;
  release(): void;
}

/** A held run list for one filter. */
export interface HeldRuns {
  readonly value: Value<RunsReply | null>;
  readonly error: Value<string | null>;
  readonly loading: Value<boolean>;
  refresh(): Promise<void>;
  release(): void;
}

interface Entry<T> {
  readonly resource: Resource<T>;
  readonly release: () => void;
  users: number;
}

const filterKey = (filter: RunFilter) => `${filter.project ?? ""}\n${filter.flow ?? ""}\n${filter.live ? "1" : ""}`;

const queryOf = (filter: RunFilter) => ({
  project: filter.project || undefined,
  flow: filter.flow || undefined,
  live: filter.live ? "true" : undefined,
});

/** What a start sends: input name to a raw value (worktree ID or name, agent name, card key, scalar). */
export type StartInputs = Readonly<Record<string, string | number | boolean>>;

export class RunsService {
  readonly #lists = new Map<string, Entry<RunsReply>>();
  readonly #runs = new Map<string, Entry<RunDetail>>();

  constructor(readonly hub: Hub) {
    // A push names the runs that changed; none named means any may have.
    hub.on("runs", ({ runs }) => {
      for (const [id, entry] of this.#runs) {
        if (!runs.length || runs.includes(id)) void entry.resource.refresh();
      }
    });
  }

  /** Runs matching `filter`, read now and again on every `runs` push, until released. */
  watchRuns(filter: RunFilter = {}): HeldRuns {
    const key = filterKey(filter);
    let entry = this.#lists.get(key);
    if (!entry) {
      const query = queryOf(filter);
      const resource: Resource<RunsReply> = new Resource<RunsReply>(this.hub, {
        load: async (hub) => {
          const held = resource.value.get();
          const since = held?.revision || undefined;
          const reply = await hub.call("flowRuns", "GET", { query: { ...query, since }, caller: HOST });
          return reply.unchanged && held ? held : reply;
        },
        refreshOn: ["runs"],
      });
      entry = { resource, release: resource.retain(), users: 0 };
      this.#lists.set(key, entry);
    }
    return this.#hold(this.#lists, key, entry);
  }

  /** One run's detail, read now and again whenever a push names it, until released. */
  watchRun(id: string): HeldRun {
    let entry = this.#runs.get(id);
    if (!entry) {
      const resource = new Resource<RunDetail>(this.hub, {
        load: (hub) => hub.call("flowRun", "GET", { params: { id }, caller: HOST }),
      });
      entry = { resource, release: resource.retain(), users: 0 };
      this.#runs.set(id, entry);
    }
    return this.#hold(this.#runs, id, entry);
  }

  #hold<T>(map: Map<string, Entry<T>>, key: string, entry: Entry<T>) {
    entry.users++;
    let released = false;
    return {
      value: entry.resource.value,
      error: entry.resource.error,
      loading: entry.resource.loading,
      refresh: () => entry.resource.refresh(),
      release: () => {
        if (released) return;
        released = true;
        if (--entry.users) return;
        entry.release();
        if (map.get(key) === entry) map.delete(key);
      },
    };
  }

  /** Every held list, read again: something changed that a push may not have reached yet. */
  #refreshAfter(generation: number, id?: string): void {
    if (this.hub.generation !== generation) return;
    for (const entry of this.#lists.values()) void entry.resource.refresh();
    if (id) void this.#runs.get(id)?.resource.refresh();
  }

  /**
   * Act on a run: `cancel`, `retry` or `skip` an uncertain call, `reassign` fixes to `agent`.
   * Returns the run's new summary; throws when the daemon refuses or the connection changed.
   */
  async act(id: string, action: "cancel" | "retry" | "skip" | "reassign", agent?: string): Promise<RunSummary> {
    const generation = requireConnection(this.hub);
    try {
      const summary = await this.hub.call("flowRun", "POST", {
        params: { id },
        body: { action, agent: action === "reassign" ? agent : undefined },
        caller: HOST,
      });
      requireConnection(this.hub, generation);
      return summary;
    } finally {
      this.#refreshAfter(generation, id);
    }
  }

  /** Runs matching `filter` as the daemon holds them now, read once. */
  async read(filter: RunFilter): Promise<RunSummary[]> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("flowRuns", "GET", { query: queryOf(filter), caller: HOST });
    requireConnection(this.hub, generation);
    return reply.runs;
  }

  /**
   * Remove ended runs for good: timelines, logs and inputs. The reply names those the daemon
   * kept and why; IDs it does not know are ignored, so a retry after a lost reply is safe.
   */
  async remove(ids: readonly string[]): Promise<RunsRemoved> {
    const generation = requireConnection(this.hub);
    try {
      const reply = await this.hub.call("flowRunsRemove", "POST", { body: { ids: [...ids] } });
      requireConnection(this.hub, generation);
      return reply;
    } finally {
      this.#refreshAfter(generation);
    }
  }

  /**
   * Start a flow with typed inputs. A live run with the same key value refuses it: that is a
   * `LiveKeyRefusal` naming the run when the daemon's text names it or one live run holds the key;
   * every other failure passes through unchanged.
   */
  async start(project: string, name: string, inputs: StartInputs, keyInput?: string): Promise<RunSummary> {
    const generation = requireConnection(this.hub);
    try {
      const run = await this.hub.call("flowStart", "POST", {
        params: { project, name },
        body: { inputsJson: JSON.stringify(inputs), dryRun: false },
        caller: HOST,
      });
      requireConnection(this.hub, generation);
      return run;
    } catch (error) {
      if (!(error instanceof DaemonHttpError) || error.status !== 409) throw error;
      const message = describeError(error);
      const stated = statedLiveRun(message);
      if (stated) throw new LiveKeyRefusal(message, create(RunSummarySchema, { id: stated }));
      // Other wording: a key refusal only when exactly one live run holds this key's value. Any
      // other conflict (a cap on live runs, say) passes through as it came.
      const keyValue = keyInput !== undefined && keyInput in inputs ? String(inputs[keyInput]) : undefined;
      if (keyValue === undefined || this.hub.generation !== generation) throw error;
      const live = await this.hub
        .call("flowRuns", "GET", { query: { project, flow: name, live: "true" }, caller: HOST })
        .then((reply) => reply.runs.filter((run) => run.key === keyValue))
        .catch(() => []);
      if (live.length === 1 && this.hub.generation === generation) throw new LiveKeyRefusal(message, live[0]!);
      throw error;
    } finally {
      this.#refreshAfter(generation);
    }
  }

  /**
   * The flow as run `run` follows it: the source it is pinned to (`RunDetail.source_hash`) and the
   * files that loads, as they were; null once the store dropped one.
   */
  async source(project: string, name: string, hash: string, run: string): Promise<FlowSource | null> {
    try {
      return await this.hub.call("flow", "GET", { params: { project, name }, query: { hash, run }, caller: HOST });
    } catch (error) {
      if (error instanceof DaemonHttpError && error.status === 404) return null;
      throw error;
    }
  }

  /** Run the saved flow against a recorded event (or inputs) with no side effects. */
  dryRun(
    project: string,
    name: string,
    body: { outbox?: string; seq?: bigint; inputs?: StartInputs },
  ): Promise<FlowDryRunReply> {
    return this.hub.call("flowDryRun", "POST", {
      params: { project, name },
      body: { outbox: body.outbox ?? "", seq: body.seq ?? 0n, inputsJson: JSON.stringify(body.inputs ?? {}) },
      caller: HOST,
    });
  }
}
