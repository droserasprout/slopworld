//! Flow runs: run lists, one run's detail, run actions, and starting, testing and dry-running
//! flows.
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
//! names the live run when the client can tell which (`LiveKeyRefusal`).

import { create } from "@bufbuild/protobuf";
import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { Value } from "../../hub/value";
import {
  type FlowCheckReply,
  type FlowDryRunReply,
  type FlowSource,
  type RunDetail,
  type RunSummary,
  RunSummarySchema,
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

/** How a status reads; an unknown wire value shows as itself. */
export function statusLabel(status: string): string {
  return STATUS_LABELS[status as RunStatus] ?? status;
}

/** A run's identity as the daemon records it on what the run did: `flow:NAME#RUN`. */
export function runLabel(flow: string, run: string): string {
  return `flow:${flow}#${run}`;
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

/** Runs grouped by subject; live runs first, newest first within each, groups by their newest run. */
export function runsBySubject(runs: readonly RunSummary[]): { key: string; label: string; runs: RunSummary[] }[] {
  const order = (a: RunSummary, b: RunSummary) => {
    const live = Number(isLive(b)) - Number(isLive(a));
    if (live) return live;
    if (a.updatedMs !== b.updatedMs) return a.updatedMs > b.updatedMs ? -1 : 1;
    return a.id.localeCompare(b.id);
  };
  const groups = new Map<string, { key: string; label: string; runs: RunSummary[] }>();
  for (const run of [...runs].sort(order)) {
    const subject = run.subject;
    const key = subject?.id ? `${subject.kind}:${subject.id}` : "";
    const label = subject?.id ? subject.label || subject.id : "No subject";
    const group = groups.get(key);
    if (group) group.runs.push(run);
    else groups.set(key, { key, label, runs: [run] });
  }
  // Insertion order follows the sorted runs: a group with a live run comes before one without.
  return [...groups.values()];
}

/** The daemon refused a start: a run with the same key value is live. */
export class LiveKeyRefusal extends Error {
  constructor(
    message: string,
    /** The live run, when the refusal or the live runs name it. */
    readonly run: RunSummary | undefined,
  ) {
    super(message);
  }
}

/**
 * The run a key refusal is about. The daemon says `live run RUN_ID holds key KEY`: that ID wins,
 * as listed among the live runs or, when the list missed it, as the ID alone. Other wording falls
 * back to a live run whose ID the message names, else the live one with the key's value.
 */
export function refusedBy(
  message: string,
  live: readonly RunSummary[],
  keyValue: string | undefined,
): RunSummary | undefined {
  const stated = /\blive run (\S+) holds key\b/.exec(message)?.[1];
  if (stated) return live.find((run) => run.id === stated) ?? create(RunSummarySchema, { id: stated });
  const named = live.filter(
    (run) => run.id && new RegExp(`(^|[^\\w-])${escapeRegExp(run.id)}([^\\w-]|$)`).test(message),
  );
  if (named.length === 1) return named[0];
  if (keyValue === undefined) return undefined;
  const keyed = live.filter((run) => run.key === keyValue);
  return keyed.length === 1 ? keyed[0] : undefined;
}

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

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
      const query = {
        project: filter.project || undefined,
        flow: filter.flow || undefined,
        live: filter.live ? "true" : undefined,
      };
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

  /**
   * Start a flow with typed inputs. A live run with the same key value refuses it
   * (`LiveKeyRefusal`, naming that run when it can be told).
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
      const keyValue = keyInput !== undefined && keyInput in inputs ? String(inputs[keyInput]) : undefined;
      const live =
        this.hub.generation === generation
          ? await this.hub
              .call("flowRuns", "GET", { query: { project, flow: name, live: "true" }, caller: HOST })
              .then((reply) => reply.runs)
              .catch(() => [])
          : [];
      throw new LiveKeyRefusal(
        message,
        this.hub.generation === generation ? refusedBy(message, live, keyValue) : undefined,
      );
    } finally {
      this.#refreshAfter(generation);
    }
  }

  /** The source version a run is pinned to (`RunDetail.source_hash`); 404 once the store dropped it. */
  async source(project: string, name: string, hash: string): Promise<FlowSource | null> {
    try {
      return await this.hub.call("flow", "GET", { params: { project, name }, query: { hash }, caller: HOST });
    } catch (error) {
      if (error instanceof DaemonHttpError && error.status === 404) return null;
      throw error;
    }
  }

  /** Run the saved flow's tests; nothing is written. */
  test(project: string, name: string): Promise<FlowCheckReply> {
    return this.hub.call("flowTest", "POST", { params: { project, name } });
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
