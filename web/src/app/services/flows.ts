//! Flows: the flow list, one flow's saved source, saves, settings, deletes and checks of unsaved
//! text.
//!
//! The daemon owns flows (`/api/flows`); this service holds what views show. The list is a
//! conditional read (`since=REVISION`, `unchanged` keeps the held value) refreshed by the
//! `flows` and `runs` pushes, which only invalidate: run counts live in each flow's summary.
//! A flow's source is held per (project, name) while a view shows it and is read again when a
//! `flows` push names its project. Saves, settings, deletes and reloads of a held source are ordered
//! here, the one place that publishes into it: each takes the next place in the source's
//! operation order on its connection, and a reply publishes only while nothing newer (another
//! operation, a push, a reconnect) started since; an overtaken reply reads the source again
//! instead. A save with a stale `base_hash` fails as `FlowConflict`. Checks of unsaved text
//! are pure and hold no state: the page (`views/flows/flowPage.ts`) orders their replies.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { Value } from "../../hub/value";
import type {
  FlowCheckReply,
  FlowSource,
  FlowSummary,
  FlowsReply,
  FlowTemplate,
} from "../../protocol/gen/slopworld_pb";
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

const APPROVAL_LABELS: Record<string, string> = {
  pending: "needs approval",
  approved: "approved",
  not_required: "no approval needed",
};

/** How a flow's approval state reads; an unknown wire value shows as itself. */
export function approvalLabel(approval: string): string {
  return APPROVAL_LABELS[approval] ?? approval;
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
function newFlowText(name: string): string {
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

/**
 * The save that creates a new flow: a copy of a built-in template's text and tests (never a
 * link: later template changes do not reach it), else a minimal flow named `name`.
 */
export function newFlowSave(project: string, name: string, template: FlowTemplate | undefined): FlowSave {
  return template
    ? { project, name, text: template.text, testText: template.testText || undefined }
    : { project, name, text: newFlowText(name) };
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
  /** Bumped by every operation on the source and every push naming it. */
  order: number;
}

/** An operation's place in a held source's order, on the connection it started on. */
interface Ticket {
  readonly entry: SourceEntry | undefined;
  readonly order: number;
  readonly generation: number;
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
        if (!projects.length || projects.includes(entry.project)) void this.#refresh(entry);
      }
    });
  }

  /** Follow the list until the returned release. */
  watch(): () => void {
    return this.list.retain();
  }

  /** One flow's saved source, read now and again whenever its project's flows change. */
  watchSource(project: string, name: string): HeldFlow {
    const key = flowKey(project, name);
    let entry = this.#sources.get(key);
    if (!entry) {
      const resource = new Resource<FlowSource>(this.hub, {
        load: (hub) => hub.call("flow", "GET", { params: { project, name }, caller: HOST }),
      });
      entry = { project, resource, release: resource.retain(), users: 0, order: 0 };
      this.#sources.set(key, entry);
    }
    entry.users++;
    const held = entry;
    let released = false;
    return {
      value: held.resource.value,
      error: held.resource.error,
      loading: held.resource.loading,
      refresh: () => this.#refresh(held),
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
   * was saved since then (`FlowConflict`), its tests included (`baseTestsHash`).
   */
  async save(body: FlowSave): Promise<FlowSource> {
    const ticket = this.#begin(body.project ?? "", body.name ?? "");
    const { generation } = ticket;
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
    this.#land(ticket, (resource) => resource.publish(reply));
    return reply;
  }

  /**
   * Read a held flow's source afresh and return it as the source now stands; throws when that
   * read fails, unlike a refresh, which keeps the last value. The read is the held source's
   * own, so an operation that lands later still wins, and what this returns is what it holds.
   * The page reloads a draft away only on this answer.
   */
  async reload(project: string, name: string): Promise<FlowSource> {
    const generation = requireConnection(this.hub);
    const entry = this.#sources.get(flowKey(project, name));
    if (!entry) return this.hub.call("flow", "GET", { params: { project, name }, caller: HOST });
    await this.#refresh(entry);
    requireConnection(this.hub, generation);
    const failure = entry.resource.error.get();
    const source = entry.resource.value.get();
    if (failure) throw new Error(failure);
    if (!source) throw new Error("The flow could not be read.");
    return source;
  }

  /**
   * Change a flow's mode or approval; the daemon refuses what the flow may not do yet. The
   * reply's summary joins a held source only when nothing started on it since (the order, not
   * the hash, decides between two changes of the same text), it describes the same saved
   * version, and no read is under way; otherwise the source is read again, so a summary never
   * pairs with another version's text (whose hash a later save would send as its base).
   */
  async settings(project: string, name: string, body: FlowSettingsChange): Promise<FlowSummary> {
    const ticket = this.#begin(project, name);
    const { generation } = ticket;
    try {
      const summary = await this.hub.call("flowSettings", "PUT", { params: { project, name }, body, caller: HOST });
      this.#land(ticket, (held, entry) => {
        const source = held.value.get();
        if (source && source.summary?.hash === summary.hash && !held.loading.get())
          held.publish({ ...source, summary });
        else void this.#refresh(entry);
      });
      return summary;
    } finally {
      if (this.hub.generation === generation) void this.list.refresh();
    }
  }

  /**
   * Delete a flow and its tests; the daemon refuses while it has live runs. A source still held
   * (a page with a draft) is read again and reports the flow gone.
   */
  async remove(project: string, name: string): Promise<void> {
    const ticket = this.#begin(project, name);
    try {
      await this.hub.call("flow", "DELETE", { params: { project, name }, caller: HOST });
      this.#land(ticket, (_, entry) => void this.#refresh(entry));
    } finally {
      if (this.hub.generation === ticket.generation) void this.list.refresh();
    }
  }

  /** Read a held source again; it takes a place in the order, so replies started before it re-read. */
  #refresh(entry: SourceEntry): Promise<void> {
    entry.order++;
    return entry.resource.refresh();
  }

  /** Start an operation on a flow: its place in the held source's order, on this connection. */
  #begin(project: string, name: string): Ticket {
    const generation = requireConnection(this.hub);
    const entry = this.#sources.get(flowKey(project, name));
    return { entry, order: entry ? ++entry.order : 0, generation };
  }

  /**
   * Publish an operation's reply into the held source if nothing newer started on it since;
   * otherwise read the source again, which serves whatever the overlap left. A reply from a
   * replaced connection throws: its outcome is unknown there.
   */
  #land(ticket: Ticket, publish: (resource: Resource<FlowSource>, entry: SourceEntry) => void): void {
    requireConnection(this.hub, ticket.generation);
    const { entry } = ticket;
    // Released (and maybe held again as a new entry): the next holder reads afresh.
    if (!entry?.users) return;
    if (entry.order === ticket.order) publish(entry.resource, entry);
    else void this.#refresh(entry);
  }

  /** Diagnostics (and with `runTests` test results) for unsaved text; writes nothing. */
  check(body: FlowCheck, signal?: AbortSignal): Promise<FlowCheckReply> {
    return this.hub.call("flowCheck", "POST", { body, signal });
  }
}
