//! Workspace layout tree: pure data and operations, no DOM.
//!
//! The tree is splits of tab groups. Every leaf is a pane naming a registered view
//! and its string props (`views/registry.ts`). Operations return new trees and never
//! mutate; the workspace store owns the current tree, focus and persistence.
//!
//! Invariants kept by `normalize`: splits have at least two children, a split never
//! directly contains a split in its own direction, sizes are positive and sum to 1,
//! groups are non-empty and `active` points at one of their panes.

type Direction = "row" | "column";

export interface PaneRef {
  readonly id: string;
  readonly view: string;
  readonly props: Readonly<Record<string, string>>;
}

export interface Group {
  readonly kind: "group";
  readonly id: string;
  readonly panes: readonly PaneRef[];
  readonly active: string;
}

export interface Split {
  readonly kind: "split";
  readonly id: string;
  readonly direction: Direction;
  readonly children: readonly LayoutNode[];
  readonly sizes: readonly number[];
}

export type LayoutNode = Group | Split;
export type Side = "left" | "right" | "up" | "down";

let counter = 0;
function newId(prefix: string): string {
  counter++;
  return `${prefix}-${Date.now().toString(36)}-${counter.toString(36)}`;
}

export function group(panes: readonly PaneRef[], active?: string): Group {
  return { kind: "group", id: newId("g"), panes, active: active ?? panes[0]!.id };
}

export function pane(view: string, props: Record<string, string> = {}): PaneRef {
  return { id: newId("p"), view, props };
}

/**
 * Screens: views that cover the whole workspace instead of sharing it. Alt+A/S and the
 * Open list leave them out, and closing one returns to the pane used before it.
 */
const OVERLAY_VIEWS: ReadonlySet<string> = new Set([
  "settings",
  "inbox",
  "tasks",
  "task",
  "board",
  "flows",
  "flow",
  "run",
  "browse",
  "library",
  "projects",
  "help",
  "jukebox",
]);

/** Screens that show one item: another item takes the open pane, unless it holds a draft. */
export const ITEM_VIEWS: ReadonlySet<string> = new Set(["flow", "run", "task"]);

/** The `place` prop of a file pane shown in the Code screen rather than beside an agent. */
export const CODE_PLACE = "code";

const isFileView = (view: string) => view === "code" || view === "reader";

/** A file pane of the Code screen, or that screen with no file. */
export function inCode(pane: PaneRef): boolean {
  return pane.view === "browse" || (isFileView(pane.view) && pane.props.place === CODE_PLACE);
}

/** The pane covers the whole workspace while it has focus. */
export function isScreen(pane: PaneRef): boolean {
  return OVERLAY_VIEWS.has(pane.view) || inCode(pane);
}

// ---- queries -----------------------------------------------------------------

export function groups(node: LayoutNode): Group[] {
  return node.kind === "group" ? [node] : node.children.flatMap(groups);
}

export function findPane(node: LayoutNode, paneId: string): { group: Group; pane: PaneRef } | null {
  for (const g of groups(node)) {
    const found = g.panes.find((p) => p.id === paneId);
    if (found) return { group: g, pane: found };
  }
  return null;
}

/** First pane showing `view` with matching props (all given keys equal). */
export function findView(node: LayoutNode, view: string, props: Record<string, string> = {}): PaneRef | null {
  for (const g of groups(node)) {
    for (const p of g.panes) {
      if (p.view === view && Object.entries(props).every(([k, v]) => p.props[k] === v)) return p;
    }
  }
  return null;
}

// ---- edits -------------------------------------------------------------------

function mapGroups(node: LayoutNode, fn: (g: Group) => LayoutNode | null): LayoutNode | null {
  if (node.kind === "group") return fn(node);
  const children: LayoutNode[] = [];
  const sizes: number[] = [];
  node.children.forEach((child, i) => {
    const next = mapGroups(child, fn);
    if (next) {
      children.push(next);
      sizes.push(node.sizes[i] ?? 1);
    }
  });
  if (children.length === 0) return null;
  return { ...node, children, sizes };
}

function normalize(node: LayoutNode | null): LayoutNode | null {
  if (!node) return null;
  if (node.kind === "group") {
    if (node.panes.length === 0) return null;
    const active = node.panes.some((p) => p.id === node.active) ? node.active : node.panes[0]!.id;
    return active === node.active ? node : { ...node, active };
  }
  const children: LayoutNode[] = [];
  const sizes: number[] = [];
  node.children.forEach((child, i) => {
    const next = normalize(child);
    if (!next) return;
    const size = Math.max(0.0001, node.sizes[i] ?? 1);
    if (next.kind === "split" && next.direction === node.direction) {
      next.children.forEach((c, j) => {
        children.push(c);
        sizes.push(size * next.sizes[j]!);
      });
    } else {
      children.push(next);
      sizes.push(size);
    }
  });
  if (children.length === 0) return null;
  if (children.length === 1) return children[0]!;
  const total = sizes.reduce((a, b) => a + b, 0);
  return { ...node, children, sizes: sizes.map((s) => s / total) };
}

/** Add a pane as a tab in `groupId` (or the first group) and make it active. */
export function addTab(root: LayoutNode | null, ref: PaneRef, groupId?: string): LayoutNode {
  if (!root) return group([ref]);
  const target = groupId ?? groups(root)[0]!.id;
  return normalize(mapGroups(root, (g) => (g.id === target ? { ...g, panes: [...g.panes, ref], active: ref.id } : g)))!;
}

/** Place `ref` in a new group beside the group holding `paneId`. */
export function splitBeside(root: LayoutNode, paneId: string, ref: PaneRef, side: Side): LayoutNode {
  const host = findPane(root, paneId)?.group ?? groups(root)[0]!;
  const direction: Direction = side === "left" || side === "right" ? "row" : "column";
  const fresh = group([ref]);
  const replace = (node: LayoutNode): LayoutNode => {
    if (node.kind === "group") {
      if (node.id !== host.id) return node;
      const children = side === "left" || side === "up" ? [fresh, node] : [node, fresh];
      return { kind: "split", id: newId("s"), direction, children, sizes: [0.5, 0.5] };
    }
    // Splitting inside a same-direction parent: share the host's slot.
    const index = node.children.findIndex((c) => c.kind === "group" && c.id === host.id);
    if (index >= 0 && node.direction === direction) {
      const children = [...node.children];
      const sizes = [...node.sizes];
      const half = sizes[index]! / 2;
      const at = side === "left" || side === "up" ? index : index + 1;
      sizes[index] = half;
      children.splice(at, 0, fresh);
      sizes.splice(at, 0, half);
      return { ...node, children, sizes };
    }
    return { ...node, children: node.children.map(replace) };
  };
  return normalize(replace(root))!;
}

export function closePane(root: LayoutNode, paneId: string): LayoutNode | null {
  return normalize(
    mapGroups(root, (g) => {
      if (!g.panes.some((p) => p.id === paneId)) return g;
      const index = g.panes.findIndex((p) => p.id === paneId);
      const panes = g.panes.filter((p) => p.id !== paneId);
      if (panes.length === 0) return null;
      const active = g.active === paneId ? panes[Math.min(index, panes.length - 1)]!.id : g.active;
      return { ...g, panes, active };
    }),
  );
}

export function activate(root: LayoutNode, paneId: string): LayoutNode {
  return mapGroups(root, (g) => (g.panes.some((p) => p.id === paneId) ? { ...g, active: paneId } : g))!;
}

export function updateProps(root: LayoutNode, paneId: string, props: Record<string, string>): LayoutNode {
  return mapGroups(root, (g) => ({
    ...g,
    panes: g.panes.map((p) => (p.id === paneId ? { ...p, props: { ...p.props, ...props } } : p)),
  }))!;
}

/** Swap a pane's view and props in place, keeping its id, tab position and focus. */
export function replacePane(root: LayoutNode, paneId: string, view: string, props: Record<string, string>): LayoutNode {
  return mapGroups(root, (g) => ({
    ...g,
    panes: g.panes.map((p) => (p.id === paneId ? { ...p, view, props: { ...props } } : p)),
  }))!;
}

/** Move a pane into another group as a tab, or beside it when `side` is given. */
export function movePane(root: LayoutNode, paneId: string, targetGroupId: string, side?: Side): LayoutNode {
  const found = findPane(root, paneId);
  if (!found) return root;
  if (!side && found.group.id === targetGroupId) return root;
  const target = groups(root).find((g) => g.id === targetGroupId);
  if (!target) return root;
  if (side && found.group.id === targetGroupId && found.group.panes.length === 1) return root;
  // Anchor on a pane that survives the move, so a pane split off its own group lands beside that group.
  const anchor = target.panes.find((p) => p.id !== paneId)!.id;
  const without = closePane(root, paneId);
  if (!without) return group([found.pane]);
  if (side) {
    const anchorStill = findPane(without, anchor) ? anchor : groups(without)[0]!.panes[0]!.id;
    return splitBeside(without, anchorStill, found.pane, side);
  }
  const targetStill = groups(without).some((g) => g.id === targetGroupId) ? targetGroupId : undefined;
  return addTab(without, found.pane, targetStill);
}

export function resizeSplit(root: LayoutNode, splitId: string, sizes: readonly number[]): LayoutNode {
  const walk = (node: LayoutNode): LayoutNode =>
    node.kind === "group"
      ? node
      : node.id === splitId && sizes.length === node.children.length
        ? { ...node, sizes }
        : { ...node, children: node.children.map(walk) };
  return normalize(walk(root))!;
}

// ---- geometry for keyboard navigation -------------------------------------------

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Unit-square rectangles for each group, used for directional focus moves. */
function groupRects(node: LayoutNode, rect: Rect = { x: 0, y: 0, w: 1, h: 1 }): Map<string, Rect> {
  const out = new Map<string, Rect>();
  if (node.kind === "group") {
    out.set(node.id, rect);
    return out;
  }
  let offset = 0;
  node.children.forEach((child, i) => {
    const size = node.sizes[i]!;
    const sub =
      node.direction === "row"
        ? { x: rect.x + rect.w * offset, y: rect.y, w: rect.w * size, h: rect.h }
        : { x: rect.x, y: rect.y + rect.h * offset, w: rect.w, h: rect.h * size };
    offset += size;
    for (const [id, r] of groupRects(child, sub)) out.set(id, r);
  });
  return out;
}

/** The nearest group in `side` direction from `groupId`, or null at the edge. */
export function neighbor(root: LayoutNode, groupId: string, side: Side): string | null {
  const rects = groupRects(root);
  const from = rects.get(groupId);
  if (!from) return null;
  const cx = from.x + from.w / 2;
  const cy = from.y + from.h / 2;
  const eps = 1e-6;
  let best: { id: string; score: number } | null = null;
  for (const [id, r] of rects) {
    if (id === groupId) continue;
    let ahead: boolean;
    let overlap: boolean;
    let distance: number;
    switch (side) {
      case "left":
        ahead = r.x + r.w <= from.x + eps;
        overlap = r.y < from.y + from.h - eps && r.y + r.h > from.y + eps;
        distance = from.x - (r.x + r.w);
        break;
      case "right":
        ahead = r.x >= from.x + from.w - eps;
        overlap = r.y < from.y + from.h - eps && r.y + r.h > from.y + eps;
        distance = r.x - (from.x + from.w);
        break;
      case "up":
        ahead = r.y + r.h <= from.y + eps;
        overlap = r.x < from.x + from.w - eps && r.x + r.w > from.x + eps;
        distance = from.y - (r.y + r.h);
        break;
      case "down":
        ahead = r.y >= from.y + from.h - eps;
        overlap = r.x < from.x + from.w - eps && r.x + r.w > from.x + eps;
        distance = r.y - (from.y + from.h);
        break;
    }
    if (!ahead || !overlap) continue;
    const across = side === "left" || side === "right" ? Math.abs(r.y + r.h / 2 - cy) : Math.abs(r.x + r.w / 2 - cx);
    const score = distance * 10 + across;
    if (!best || score < best.score) best = { id, score };
  }
  return best?.id ?? null;
}

// ---- persistence ---------------------------------------------------------------

/** Parse a persisted layout, dropping panes whose view is unknown. */
export function parseLayout(json: unknown, knownView: (view: string) => boolean): LayoutNode | null {
  const walk = (raw: unknown): LayoutNode | null => {
    if (!raw || typeof raw !== "object") return null;
    const node = raw as Record<string, unknown>;
    if (node.kind === "group" && Array.isArray(node.panes)) {
      const panes = node.panes.flatMap((p): PaneRef[] => {
        if (!p || typeof p !== "object") return [];
        const { id, view, props } = p as Record<string, unknown>;
        if (typeof id !== "string" || typeof view !== "string" || !knownView(view)) return [];
        const clean: Record<string, string> = {};
        if (props && typeof props === "object") {
          for (const [k, v] of Object.entries(props)) if (typeof v === "string") clean[k] = v;
        }
        return [{ id, view, props: clean }];
      });
      if (panes.length === 0) return null;
      const active = typeof node.active === "string" ? node.active : panes[0]!.id;
      return { kind: "group", id: typeof node.id === "string" ? node.id : newId("g"), panes, active };
    }
    if (node.kind === "split" && Array.isArray(node.children)) {
      const direction: Direction = node.direction === "column" ? "column" : "row";
      const children = node.children.map(walk);
      const rawSizes = Array.isArray(node.sizes) ? node.sizes : [];
      const kept = children.flatMap((c, i) => (c ? [{ c, s: Number(rawSizes[i]) || 1 }] : []));
      return {
        kind: "split",
        id: typeof node.id === "string" ? node.id : newId("s"),
        direction,
        children: kept.map((k) => k.c),
        sizes: kept.map((k) => k.s),
      };
    }
    return null;
  };
  return normalize(walk(json));
}
