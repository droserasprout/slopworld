//! Default sidebar policy: grouping and order, as pure functions.
//!
//! Agents tree:
//! - sessions without a project come first, with no header (orphan workers without
//!   one get a trailing "no project" header);
//! - then one header per project, A to Z by ordinal name, including empty projects;
//! - inside a group: workers whose parent is not shown, then shells and errands by
//!   name, then agents by natural name, each followed by its nested workers.
//! Workers nest only under a shown configured agent, or under a run row when a flow run spawned
//! them (parent `flow:NAME#RUN`); run rows come first in their project. Header counts take saved
//! project sessions other than hosts, errands and workers.
//!
//! The agent list also has a section of the agents that need the user, above everything, and
//! folds each project's stopped agents under one row at its end, and rolls workers up into
//! their agent's or run's row.
//!
//! Open files: file readers and diffs in workspace order, listed by the Code screen. They
//! keep separate preview collections: Files and Git share one, Search has its own.

import { parseRunLabel } from "../../app/services/runs";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import type { LayoutNode } from "../../workspace/layout";
import { groups } from "../../workspace/layout";
import {
  ATTENTION_SECTION,
  attentionNodeId,
  type ProjectNode,
  projectNodeId,
  type RunNode,
  runNodeId,
  type SessionNode,
  type SessionRole,
  sessionNodeId,
  stoppedNodeId,
  type TreeNode,
  type ViewNode,
  viewNodeId,
} from "./nodes";

export function sessionRole(session: SessionView): SessionRole {
  if (session.worker?.enabled) return "worker";
  if (session.ephemeral && (!session.host || session.launch?.cmd)) return "errand";
  return session.host ? "shell" : "agent";
}

function isConfiguredAgent(session: SessionView): boolean {
  return !session.host && !session.ephemeral && !session.worker?.enabled && !!session.launch?.agent;
}

/** Natural name order: digit runs compare by value, letters case-insensitively. */
export function compareNames(a: string, b: string): number {
  let i = 0;
  let j = 0;
  const digit = (c: string | undefined) => c !== undefined && c >= "0" && c <= "9";
  while (i < a.length && j < b.length) {
    if (digit(a[i]) && digit(b[j])) {
      const si = i;
      const sj = j;
      while (digit(a[i])) i++;
      while (digit(b[j])) j++;
      const na = a.slice(si, i).replace(/^0+/, "");
      const nb = b.slice(sj, j).replace(/^0+/, "");
      if (na.length !== nb.length) return na.length - nb.length;
      if (na !== nb) return na < nb ? -1 : 1;
      continue;
    }
    const ca = a[i]!.toLowerCase();
    const cb = b[j]!.toLowerCase();
    if (ca !== cb) return ca < cb ? -1 : 1;
    i++;
    j++;
  }
  if (i < a.length) return 1;
  if (j < b.length) return -1;
  return ordinal(a, b);
}

function ordinal(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Shells and errands by ordinal name, then agents by natural name. */
function byRow(a: SessionView, b: SessionView): number {
  const agentA = isConfiguredAgent(a);
  const agentB = isConfiguredAgent(b);
  if (agentA !== agentB) return agentA ? 1 : -1;
  return agentA ? compareNames(a.name, b.name) : ordinal(a.name, b.name);
}

export interface AgentTreeInput {
  readonly sessions: readonly SessionView[];
  /** Known project names; each gets a header even when empty. */
  readonly projects: readonly string[];
  readonly projectVisible?: (project: string, ephemeral?: boolean) => boolean;
  /** Row status filter. Hidden sessions keep their header counts. */
  readonly visible?: (session: SessionView) => boolean;
  /** Sessions with a question or an unseen notice, listed again on top. */
  readonly needsYou?: ReadonlySet<string>;
  /** Fold each project's stopped agents under one row, except those open in a pane. */
  readonly foldStopped?: { readonly except: ReadonlySet<string> };
  /** Workers start folded into their parent's row. */
  readonly rollUp?: boolean;
  /** Leave out projects without a shown session, as a text filter does. */
  readonly hideEmpty?: boolean;
}

export function agentTree({
  sessions,
  projects,
  visible = () => true,
  projectVisible = () => true,
  needsYou = new Set(),
  foldStopped,
  rollUp = false,
  hideEmpty = false,
}: AgentTreeInput): TreeNode[] {
  const rows = sessions.filter((session) => projectVisible(session.project, session.ephemeral));
  const byName = new Map(rows.map((session) => [session.name, session]));
  const shown = new Set(rows.filter((s) => s.worker?.enabled !== true && visible(s)).map((s) => s.name));

  // Bucket: nested workers by parent, other workers and sessions by project.
  const workersByParent = new Map<string, SessionView[]>();
  const workersByProject = new Map<string, SessionView[]>();
  /** Workers a run spawned, by project then run label. */
  const workersByRun = new Map<string, Map<string, SessionView[]>>();
  const sessionsByProject = new Map<string, SessionView[]>();
  const top: SessionView[] = [];
  const push = (map: Map<string, SessionView[]>, key: string, session: SessionView) => {
    const list = map.get(key);
    if (list) list.push(session);
    else map.set(key, [session]);
  };
  for (const session of rows) {
    if (session.worker?.enabled) {
      if (!visible(session)) continue;
      const parentName = session.worker.parent;
      const parent = parentName ? byName.get(parentName) : undefined;
      if (parseRunLabel(parentName)) {
        const runs = workersByRun.get(session.project) ?? new Map<string, SessionView[]>();
        workersByRun.set(session.project, runs);
        push(runs, parentName, session);
      } else if (parent && isConfiguredAgent(parent) && shown.has(parent.name))
        push(workersByParent, parentName, session);
      else push(workersByProject, session.project, session);
      continue;
    }
    if (!shown.has(session.name)) continue;
    if (session.project) push(sessionsByProject, session.project, session);
    else top.push(session);
  }

  const node = (session: SessionView, depth: number): SessionNode => {
    const workers = depth > 32 ? [] : (workersByParent.get(session.name) ?? []);
    return {
      kind: "session",
      id: sessionNodeId(session.name),
      name: session.name,
      role: sessionRole(session),
      session,
      startsFolded: rollUp && workers.length > 0,
      children: workers
        .slice()
        .sort(byRow)
        .map((worker) => node(worker, depth + 1)),
    };
  };

  // Count over the whole catalog, filtered or not.
  const active = new Map<string, number>();
  const total = new Map<string, number>();
  for (const session of rows) {
    if (session.host || session.ephemeral || session.worker?.enabled || !session.project) continue;
    total.set(session.project, (total.get(session.project) ?? 0) + 1);
    if (session.runtime?.alive && session.runtime.state === "working") {
      active.set(session.project, (active.get(session.project) ?? 0) + 1);
    }
  }

  // Orphan workers without a project get a trailing "no project" header.
  const keys = new Set<string>([
    ...projects.filter((name) => projectVisible(name)),
    ...sessionsByProject.keys(),
    ...workersByProject.keys(),
    ...workersByRun.keys(),
  ]);
  keys.delete("");
  const ordered = [...keys].sort(ordinal);
  if (workersByProject.has("") || workersByRun.has("")) ordered.push("");
  const runNodes = (project: string): RunNode[] =>
    [...(workersByRun.get(project) ?? [])]
      .sort(([a], [b]) => compareNames(a, b))
      .flatMap(([label, workers]) => {
        const parsed = parseRunLabel(label);
        if (!parsed) return [];
        return [
          {
            kind: "run" as const,
            id: runNodeId(label),
            label,
            flow: parsed.flow,
            run: parsed.run,
            startsFolded: rollUp,
            children: workers
              .slice()
              .sort(byRow)
              .map((worker) => node(worker, 1)),
          },
        ];
      });
  /** A project's rows, its stopped agents without workers last under a folded row. */
  const projectRows = (project: string): TreeNode[] => {
    const nodes = [
      ...(workersByProject.get(project) ?? []).slice().sort(byRow),
      ...(sessionsByProject.get(project) ?? []).slice().sort(byRow),
    ].map((session) => node(session, 0));
    const isStopped = (each: SessionNode) =>
      !!foldStopped &&
      !foldStopped.except.has(each.name) &&
      each.role === "agent" &&
      !each.session.runtime?.alive &&
      !each.children.length;
    const stopped = nodes.filter(isStopped);
    if (!stopped.length) return nodes;
    return [
      ...nodes.filter((each) => !isStopped(each)),
      { kind: "section", id: stoppedNodeId(project), label: "Stopped", startsFolded: true, children: stopped },
    ];
  };
  const projectNodes: ProjectNode[] = ordered
    .map(
      (project): ProjectNode => ({
        kind: "project",
        id: projectNodeId(project),
        project,
        active: active.get(project) ?? 0,
        total: total.get(project) ?? 0,
        children: [...runNodes(project), ...projectRows(project)],
      }),
    )
    .filter(({ children }) => !hideEmpty || children.length);

  const waiting = rows
    .filter((session) => needsYou.has(session.name) && visible(session))
    .sort(byRow)
    .map((session): SessionNode => ({ ...node(session, 33), id: attentionNodeId(session.name) }));
  return [
    ...(waiting.length
      ? [{ kind: "section" as const, id: ATTENTION_SECTION, label: "Needs you", children: waiting }]
      : []),
    ...top.sort(byRow).map((session) => node(session, 0)),
    ...projectNodes,
  ];
}

/** Views that appear as open-file rows, and their preview collection. */
export function viewCollection(view: string, props: Readonly<Record<string, string>>): string | null {
  if (view === "reader" || view === "code") return props.source === "search" ? "search" : "files";
  return null;
}

/** Open file panes in workspace order: groups left to right, panes in order. */
export function openViewNodes(layout: LayoutNode | null): ViewNode[] {
  if (!layout) return [];
  return groups(layout).flatMap((group) =>
    group.panes.flatMap((pane) => {
      const collection = viewCollection(pane.view, pane.props);
      if (!collection) return [];
      return [
        {
          kind: "view" as const,
          id: viewNodeId(pane.id),
          paneId: pane.id,
          view: pane.view,
          props: pane.props,
          collection,
          pinned: pane.props.pinned === "1",
          shown: group.active === pane.id,
        },
      ];
    }),
  );
}
