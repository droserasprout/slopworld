//! Flows: the flow list, one flow's saved source, saves, settings and checks of unsaved text.
//!
//! The daemon owns flows (`/api/flows`); this service holds what views show. The list is a
//! conditional read (`since=REVISION`, `unchanged` keeps the held value) refreshed by the
//! `flows` and `runs` pushes, which only invalidate: run counts live in each flow's summary.
//! A flow's source is held per (project, name) while a view shows it and is read again when a
//! `flows` push names its project. Saves and settings publish their reply and refresh the
//! list; a save with a stale `base_hash` fails as `FlowConflict`. Checks of unsaved text are
//! pure and hold no state: their caller drops stale replies (the editor's linter compares
//! documents).

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { Value } from "../../hub/value";
import type { FlowCheckReply, FlowSource, FlowSummary, FlowsReply } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { DaemonHttpError } from "../../transport/types";
import { requireConnection } from "./connection";
import { HOST } from "./tasks";

/** A flow's name: its file stem in the project's flow directory. */
const FLOW_NAME = /^[a-z0-9][a-z0-9_-]*$/;

export const FLOW_MODES = ["off", "dry_run", "on"] as const;
export type FlowMode = (typeof FLOW_MODES)[number];

export const MODE_LABELS: Record<FlowMode, string> = { off: "Off", dry_run: "Dry run", on: "On" };

/** Unknown wire values read as off, the mode that does nothing. */
export function flowMode(value: string | undefined): FlowMode {
  return (FLOW_MODES as readonly string[]).includes(value ?? "") ? (value as FlowMode) : "off";
}

export type FlowSave = RequestOf<"flows", "POST">;
export type FlowCheck = RequestOf<"flowCheck", "POST">;
export type FlowSettingsChange = RequestOf<"flowSettings", "PUT">;

/** Why a flow cannot switch to `mode`, or null when it can. */
export function modeBlocked(summary: FlowSummary, mode: FlowMode): string | null {
  if (mode === "off") return null;
  if (!summary.valid) return "Fix the errors and failing tests first: an invalid flow cannot run.";
  if (mode === "on" && summary.approval === "pending") return "Approve this flow first: an agent wrote it.";
  return null;
}

/** The validation message for a new flow's name, or null when it is acceptable. */
export function flowNameError(name: string, taken: readonly string[] = []): string | null {
  if (!name) return "Name the flow.";
  if (!FLOW_NAME.test(name)) return "Use lowercase letters, digits, - and _, starting with a letter or digit.";
  if (name.endsWith("_test")) return "Names ending in _test are the flows' test files.";
  if (taken.includes(name)) return "This project already has a flow with that name.";
  return null;
}

/** A source text for a new flow: an explicit start with a key, and its main function. */
export function newFlowText(name: string): string {
  return `def run(worktree: Worktree):
    print("started for", worktree.name)

flow(
    name="${name}",
    on=start(),
    inputs={"worktree": param.worktree()},
    key="worktree",
    main=run,
)
`;
}

/** The daemon refused a save: the flow changed since `base_hash` was read. */
export class FlowConflict extends Error {}

/** The daemon refused to create a flow: one with that name exists. A create never replaces. */
export class FlowExists extends Error {}

/** A flow's saved source, read while a view holds it. */
export interface HeldFlow {
  readonly value: Value<FlowSource | null>;
  readonly error: Value<string | null>;
  readonly loading: Value<boolean>;
  refresh(): Promise<void>;
  release(): void;
}

interface SourceEntry {
  readonly project: string;
  readonly resource: Resource<FlowSource>;
  readonly release: () => void;
  users: number;
}

const flowKey = (project: string, name: string) => `${project}\n${name}`;

/** Flows grouped by project, in the order the daemon listed the projects first. */
export function flowsByProject(flows: readonly FlowSummary[]): { project: string; flows: FlowSummary[] }[] {
  const groups = new Map<string, FlowSummary[]>();
  for (const flow of flows) {
    const group = groups.get(flow.project);
    if (group) group.push(flow);
    else groups.set(flow.project, [flow]);
  }
  return [...groups].map(([project, list]) => ({
    project,
    flows: list.sort((a, b) => a.name.localeCompare(b.name)),
  }));
}

export class FlowsService {
  readonly list: Resource<FlowsReply>;
  readonly #sources = new Map<string, SourceEntry>();

  constructor(readonly hub: Hub) {
    this.list = new Resource<FlowsReply>(hub, {
      load: async (hub) => {
        const held = this.list.value.get();
        const since = held?.revision || undefined;
        const reply = await hub.call("flows", "GET", { query: { since }, caller: HOST });
        return reply.unchanged && held ? held : reply;
      },
      refreshOn: ["flows", "runs"],
    });
    // A push names the projects whose flows changed; none named means any may have.
    hub.on("flows", ({ projects }) => {
      for (const entry of this.#sources.values()) {
        if (!projects.length || projects.includes(entry.project)) void entry.resource.refresh();
      }
    });
  }

  /** Follow the list until the returned release. */
  watch(): () => void {
    return this.list.retain();
  }

  /** The listed summary of one flow. */
  find(project: string, name: string): FlowSummary | undefined {
    return this.list.value.get()?.flows.find((flow) => flow.project === project && flow.name === name);
  }

  /** One flow's saved source, read now and again whenever its project's flows change. */
  watchSource(project: string, name: string): HeldFlow {
    const key = flowKey(project, name);
    let entry = this.#sources.get(key);
    if (!entry) {
      const resource = new Resource<FlowSource>(this.hub, {
        load: (hub) => hub.call("flow", "GET", { params: { project, name }, caller: HOST }),
      });
      entry = { project, resource, release: resource.retain(), users: 0 };
      this.#sources.set(key, entry);
    }
    entry.users++;
    const held = entry;
    let released = false;
    return {
      value: held.resource.value,
      error: held.resource.error,
      loading: held.resource.loading,
      refresh: () => held.resource.refresh(),
      release: () => {
        if (released) return;
        released = true;
        if (--held.users) return;
        held.release();
        this.#sources.delete(key);
      },
    };
  }

  /**
   * Create or replace a flow's source. Diagnostics never block saving. Without `baseHash` it
   * only creates, refused when the flow exists (`FlowExists`); with it, refused when the flow
   * was saved since then (`FlowConflict`).
   */
  async save(body: FlowSave): Promise<FlowSource> {
    const generation = requireConnection(this.hub);
    let reply: FlowSource;
    try {
      reply = await this.hub.call("flows", "POST", { body, caller: HOST });
    } catch (error) {
      if (error instanceof DaemonHttpError && error.status === 409) {
        if (!body.baseHash) throw new FlowExists(`A flow named ${body.name ?? ""} already exists in this project.`);
        throw new FlowConflict(describeError(error));
      }
      throw error;
    } finally {
      if (this.hub.generation === generation) void this.list.refresh();
    }
    requireConnection(this.hub, generation);
    this.#sources.get(flowKey(body.project ?? "", body.name ?? ""))?.resource.publish(reply);
    return reply;
  }

  /**
   * Read a held flow's source now, publishing it; throws when the read fails, unlike a
   * refresh, which keeps the last value. The page reloads a draft away only on this answer.
   */
  async reload(project: string, name: string): Promise<FlowSource> {
    const generation = requireConnection(this.hub);
    const source = await this.hub.call("flow", "GET", { params: { project, name }, caller: HOST });
    requireConnection(this.hub, generation);
    this.#sources.get(flowKey(project, name))?.resource.publish(source);
    return source;
  }

  /**
   * Change a flow's mode or approval; the daemon refuses what the flow may not do yet. The
   * reply's summary joins a held source only when it describes the same saved version and no
   * read is under way; otherwise the source is read again, so a summary never pairs with
   * another version's text (whose hash a later save would send as its base).
   */
  async settings(project: string, name: string, body: FlowSettingsChange): Promise<FlowSummary> {
    const generation = requireConnection(this.hub);
    try {
      const summary = await this.hub.call("flowSettings", "PUT", { params: { project, name }, body, caller: HOST });
      requireConnection(this.hub, generation);
      const held = this.#sources.get(flowKey(project, name))?.resource;
      const source = held?.value.get();
      if (held && source && source.summary?.hash === summary.hash && !held.loading.get()) {
        held.publish({ ...source, summary });
      } else if (held) void held.refresh();
      return summary;
    } finally {
      if (this.hub.generation === generation) void this.list.refresh();
    }
  }

  /** Diagnostics (and with `runTests` test results) for unsaved text; writes nothing. */
  check(body: FlowCheck, signal?: AbortSignal): Promise<FlowCheckReply> {
    return this.hub.call("flowCheck", "POST", { body, signal });
  }
}
