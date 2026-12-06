//! Default sidebar policy: grouping and order, as pure functions.
//!
//! Agents tree:
//! - sessions without a project come first, with no header (orphan workers without
//!   one get a trailing "no project" header);
//! - then one header per project, A to Z by ordinal name, including empty projects;
//! - inside a group: workers whose parent is not shown, then shells and errands by
//!   name, then agents by natural name, each followed by its nested workers.
//! A worker nests under its parent only when that parent is shown and is a
//! configured agent (not a worker, shell, errand or session without `launch.agent`);
//! otherwise it belongs to its own project. Header counts take every saved project
//! session that is not a host, errand or worker, with or without `launch.agent`.
//!
//! Open panes: every non-terminal pane in workspace order, in an Open section above
//! the sessions (terminal panes are their session rows). File readers and diffs
//! keep separate preview collections: Files and Git share one, Search has its own.

import type { SessionView } from "../../protocol/gen/slopworld_pb";
import type { LayoutNode } from "../../workspace/layout";
import { groups } from "../../workspace/layout";
import {
  OPEN_SECTION,
  type ProjectNode,
  projectNodeId,
  type SectionNode,
  type SessionNode,
  type SessionRole,
  sessionNodeId,
  type TreeNode,
  type ViewNode,
  viewNodeId,
} from "./nodes";

export function sessionRole(session: SessionView): SessionRole {
  if (session.worker?.enabled) return "worker";
  if (session.ephemeral && (!session.host || session.intent || session.launch?.cmd)) return "errand";
  return session.host ? "shell" : "agent";
}

/** Reader sessions (view, edit, diff) are open files, never tree rows. */
export function isReaderSession(session: SessionView): boolean {
  return session.intent === "view" || session.intent === "edit" || session.intent === "diff" || !!session.reader?.path;
}

/** A configured agent: sorted after shells, and the only parent workers nest under. */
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
}

export function agentTree({
  sessions,
  projects,
  visible = () => true,
  projectVisible = () => true,
}: AgentTreeInput): TreeNode[] {
  const rows = sessions.filter(
    (session) => projectVisible(session.project, session.ephemeral) && !isReaderSession(session),
  );
  const byName = new Map(rows.map((session) => [session.name, session]));
  const shown = new Set(rows.filter((s) => s.worker?.enabled !== true && visible(s)).map((s) => s.name));

  // Bucket: nested workers by parent, other workers and sessions by project.
  const workersByParent = new Map<string, SessionView[]>();
  const workersByProject = new Map<string, SessionView[]>();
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
      if (parent && isConfiguredAgent(parent) && shown.has(parent.name)) push(workersByParent, parentName, session);
      else push(workersByProject, session.project, session);
      continue;
    }
    if (!shown.has(session.name)) continue;
    if (session.project) push(sessionsByProject, session.project, session);
    else top.push(session);
  }

  const node = (session: SessionView, depth: number): SessionNode => ({
    kind: "session",
    id: sessionNodeId(session.name),
    name: session.name,
    role: sessionRole(session),
    session,
    children:
      depth > 32
        ? []
        : (workersByParent.get(session.name) ?? [])
            .slice()
            .sort(byRow)
            .map((worker) => node(worker, depth + 1)),
  });

  // Count saved sessions per project (no hosts, errands or workers) over the whole
  // catalog, filtered or not.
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
  ]);
  keys.delete("");
  const ordered = [...keys].sort(ordinal);
  if (workersByProject.has("")) ordered.push("");
  const projectNodes: ProjectNode[] = ordered.map((project) => ({
    kind: "project",
    id: projectNodeId(project),
    project,
    active: active.get(project) ?? 0,
    total: total.get(project) ?? 0,
    children: [
      ...(workersByProject.get(project) ?? []).slice().sort(byRow),
      ...(sessionsByProject.get(project) ?? []).slice().sort(byRow),
    ].map((session) => node(session, 0)),
  }));

  return [...top.sort(byRow).map((session) => node(session, 0)), ...projectNodes];
}

/** Views that appear as open-file rows, and their preview collection. */
export function viewCollection(view: string, props: Readonly<Record<string, string>>): string | null {
  if (view === "reader") return props.source === "search" ? "search" : "files";
  // Host pager, editor and diff terminals (`views/readers/hostReaders.ts`).
  if (view === "terminal" && props.reader) return props.reader === "search" ? "search" : "files";
  return null;
}

/** Pane nodes in workspace order: groups left to right, panes in order. Terminals
 *  are session rows, so they are left out unless they hold a host reader.
 *  `filesOnly` keeps preview-slot views. */
export function openViewNodes(layout: LayoutNode | null, filesOnly = true): ViewNode[] {
  if (!layout) return [];
  const nodes: ViewNode[] = [];
  for (const group of groups(layout)) {
    for (const pane of group.panes) {
      if (pane.view === "terminal" && !pane.props.reader) continue;
      const collection = viewCollection(pane.view, pane.props);
      if (filesOnly && !collection) continue;
      nodes.push({
        kind: "view",
        id: viewNodeId(pane.id),
        paneId: pane.id,
        view: pane.view,
        props: pane.props,
        collection,
        pinned: pane.props.pinned === "1",
        shown: group.active === pane.id,
        children: [],
      });
    }
  }
  return nodes;
}

/** Pane props for an editor session, as `hostReaders.launch` opened it. */
function editorPaneProps(session: SessionView): Record<string, string> {
  const reader = session.reader;
  return {
    session: session.name,
    reader: "files",
    intent: "edit",
    scope: reader?.scope ?? "",
    key: reader?.key ?? "",
    path: reader?.key ?? "",
    line: reader?.line ? String(reader.line) : "",
    label: session.label,
    pinned: "1",
  };
}

/**
 * The Open section: every non-terminal pane, shown above the sessions. Editors are
 * listed from their sessions: an editor outlives its
 * pane, so one without a pane stays here (with no pane id) until it is stopped.
 */
function openSection(layout: LayoutNode | null, sessions: readonly SessionView[] = []): SectionNode | null {
  const children = openViewNodes(layout, false);
  const shown = new Set(children.map(({ props }) => props.session).filter(Boolean));
  for (const session of sessions) {
    if (session.intent !== "edit" || shown.has(session.name)) continue;
    children.push({
      kind: "view",
      id: viewNodeId(`editor:${session.name}`),
      paneId: "",
      view: "terminal",
      props: editorPaneProps(session),
      collection: "files",
      pinned: true,
      shown: false,
      children: [],
    });
  }
  return children.length ? { kind: "section", id: OPEN_SECTION, label: "Open", children } : null;
}

/** The whole workspace tree: open panes, then sessions and projects. */
export function workspaceTree(layout: LayoutNode | null, agents: AgentTreeInput): TreeNode[] {
  const open = openSection(layout, agents.sessions);
  return [...(open ? [open] : []), ...agentTree(agents)];
}
