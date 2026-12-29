//! Sidebar node model: the typed tree every sidebar surface renders.
//!
//! Nodes carry identity and the data a row needs; they say nothing about where a
//! node is drawn. `policy.ts` decides grouping and order, and
//! `folds.ts` owns fold state keyed by node id. Renderers walk `flatten()` output.
//! A later stored layout can replace the policy without touching either side.

import type { SessionView } from "../../protocol/gen/slopworld_pb";

export type SessionRole = "agent" | "shell" | "worker" | "errand";

export interface SessionNode {
  readonly kind: "session";
  readonly id: string;
  readonly name: string;
  readonly role: SessionRole;
  readonly session: SessionView;
  /** Its workers are rolled up until opened, as a section's rows are. */
  readonly startsFolded?: boolean;
  readonly children: readonly SessionNode[];
}

export interface ProjectNode {
  readonly kind: "project";
  readonly id: string;
  /** Project name; "" is the trailing header for orphan workers without one. */
  readonly project: string;
  /** Working agents in the project. */
  readonly active: number;
  /** Configured agents in the project (not hosts, errands or workers). */
  readonly total: number;
  readonly children: readonly TreeNode[];
}

/** An open file or diff pane, a row of the Code screen's Open list. */
export interface ViewNode {
  readonly kind: "view";
  readonly id: string;
  readonly paneId: string;
  readonly view: string;
  readonly props: Readonly<Record<string, string>>;
  /** Preview collection for file views (one unpinned preview each), else null. */
  readonly collection: string | null;
  readonly pinned: boolean;
  /** The pane is its group's visible pane. */
  readonly shown: boolean;
}

/** A grouping row: the agents that need the user, or a project's stopped ones. */
export interface SectionNode {
  readonly kind: "section";
  readonly id: string;
  readonly label: string;
  /** Folded until opened: its saved fold ID means open, not folded. */
  readonly startsFolded?: boolean;
  readonly children: readonly TreeNode[];
}

/** A flow run that spawned workers: their parent row (`WorkerTask.parent` is `flow:NAME#RUN`). */
export interface RunNode {
  readonly kind: "run";
  readonly id: string;
  /** The run's identity, `flow:NAME#RUN`. */
  readonly label: string;
  readonly flow: string;
  readonly run: string;
  readonly startsFolded?: boolean;
  readonly children: readonly SessionNode[];
}

export type TreeNode = ProjectNode | SessionNode | SectionNode | RunNode;

/** Fold ID of the Open list in the Code screen. */
export const OPEN_SECTION = "section:open";
export const ATTENTION_SECTION = "section:attention";

export const sessionNodeId = (name: string) => `session:${name}`;
/** A session's second row, in the section of agents that need the user. */
export const attentionNodeId = (name: string) => `attention:${name}`;
export const stoppedNodeId = (project: string) => `stopped:${project}`;
export const projectNodeId = (project: string) => `project:${project}`;
export const viewNodeId = (paneId: string) => `pane:${paneId}`;
export const runNodeId = (label: string) => `run:${label}`;

export interface FlatRow {
  readonly node: TreeNode;
  /** Nesting below the row's top-level ancestor; project headers are depth 0. */
  readonly depth: number;
  readonly folded: boolean;
}

/** Visible rows in display order. Children of folded nodes are skipped. */
export function flatten(roots: readonly TreeNode[], folded: ReadonlySet<string>): FlatRow[] {
  const rows: FlatRow[] = [];
  const walk = (nodes: readonly TreeNode[], depth: number) => {
    for (const node of nodes) {
      const isFolded = folded.has(node.id) !== ("startsFolded" in node && node.startsFolded === true);
      rows.push({ node, depth, folded: isFolded });
      if (!isFolded) walk(node.children, node.kind === "project" || node.kind === "section" ? depth : depth + 1);
    }
  };
  walk(roots, 0);
  return rows;
}

/** Every agent and run whose workers are rolled up. */
export function rollUps(roots: readonly TreeNode[]): (SessionNode | RunNode)[] {
  return roots.flatMap((node) => [
    ...((node.kind === "session" || node.kind === "run") && node.startsFolded ? [node] : []),
    ...rollUps(node.children),
  ]);
}

/** The section of each project's stopped agents. */
export function stoppedSections(roots: readonly TreeNode[]): SectionNode[] {
  return roots.flatMap((node) =>
    node.kind === "project"
      ? node.children.filter((child): child is SectionNode => child.kind === "section" && child.startsFolded === true)
      : [],
  );
}

/** Session names in display order, for position and cycling shortcuts; second rows do not count. */
export function sessionOrder(rows: readonly FlatRow[]): string[] {
  return rows.flatMap(({ node }) =>
    node.kind === "session" && !node.id.startsWith(attentionNodeId("")) ? [node.name] : [],
  );
}

/** The sessions Alt+1..0 count: rows at the left edge, so workers do not move an agent's number. */
export function numberedSessions(rows: readonly FlatRow[]): string[] {
  return sessionOrder(rows.filter(({ depth }) => depth === 0));
}
