//! What a flow's diagram says one function at a time: the functions it draws, one function's
//! nodes and edges, how deep each step is nested, where live runs stand, and the way an ended
//! or live run took through the main function.
//!
//! The daemon draws every function as its own graph; a call to a flow's own function is a
//! `call` node labelled with that function's name; one from a loaded file is drawn the same way,
//! its nodes naming the file. A run's journal knows only files and source lines, so
//! a call made inside a helper is placed on the helper's call in the main function: the one
//! reachable from where the run was without passing another journaled call.

import { create } from "@bufbuild/protobuf";
import {
  type FlowCallView,
  type FlowDiagram,
  type FlowDiagramEdge,
  type FlowDiagramNode,
  FlowDiagramSchema,
  type RunSummary,
} from "../../protocol/gen/slopworld_pb";
import { nodeForLine } from "./diagramLayout";

/** What places a journaled call: its file (absent: the flow's own), line and name. */
type PlacedCall = Pick<FlowCallView, "line" | "name"> & { readonly path?: string };

/** Nodes that a run passes without a journaled call. */
const SILENT: ReadonlySet<string> = new Set(["start", "function", "branch", "loop"]);

/** The function names a diagram draws, the main one (the `start` node's) first. */
export function flowFunctions(diagram: FlowDiagram): string[] {
  const names: string[] = [];
  for (const node of diagram.nodes)
    if (node.kind !== "start" && !names.includes(node.function)) names.push(node.function);
  const start = diagram.nodes.find((node) => node.kind === "start");
  const target = start && diagram.edges.find((edge) => edge.from === start.id)?.to;
  const main = diagram.nodes.find((node) => node.id === target)?.function;
  return main === undefined ? names : [main, ...names.filter((name) => name !== main)];
}

/** The function a call node enters, or undefined for a call of the flow API. */
export function enteredFunction(diagram: FlowDiagram, node: FlowDiagramNode): string | undefined {
  if (node.kind !== "call") return undefined;
  return diagram.nodes.some((each) => each.kind === "function" && each.function === node.label)
    ? node.label
    : undefined;
}

/**
 * The function to show first: the main one, or, where all it does is hand over to a helper, that
 * helper: a main of one call says nothing about the flow. A run whose `calls` are not placed in
 * the helper (journaled before files were recorded) has its way marked in the main one only.
 */
export function leadingFunction(diagram: FlowDiagram, calls: readonly PlacedCall[] = []): string {
  const main = flowFunctions(diagram)[0] ?? "";
  let name = main;
  for (const seen = new Set<string>(); !seen.has(name); ) {
    seen.add(name);
    const steps = diagram.nodes.filter(
      (node) => node.function === name && !["start", "function", "return"].includes(node.kind),
    );
    const entered = steps.length === 1 ? enteredFunction(diagram, steps[0]!) : undefined;
    if (!entered || seen.has(entered)) break;
    name = entered;
  }
  const inside = calls.some((call) => nodeForCall(diagram.nodes, call)?.function === name);
  return inside || !calls.length ? name : main;
}

/**
 * One function's part of a diagram. The main function starts at the flow's `start` node, which
 * takes the place of the function's own head: they are one step to a reader.
 */
export function functionDiagram(diagram: FlowDiagram, name: string): FlowDiagram {
  const start = flowFunctions(diagram)[0] === name ? diagram.nodes.find((node) => node.kind === "start") : undefined;
  const head = diagram.nodes.find((node) => node.kind === "function" && node.function === name);
  const merged = start && head;
  const nodes = diagram.nodes.filter((node) =>
    node.kind === "start" ? node === start : node.function === name && !(merged && node === head),
  );
  const ids = new Set(nodes.map(({ id }) => id));
  const edges = diagram.edges
    .map((edge) => (merged && edge.from === head.id ? { ...edge, from: start.id } : edge))
    .filter((edge) => ids.has(edge.from) && ids.has(edge.to));
  return create(FlowDiagramSchema, {
    nodes: start ? [start, ...nodes.filter((node) => node !== start)] : nodes,
    edges,
  });
}

/**
 * How deep each step is nested, as in the source: a branch's `yes` arm and a loop's body are one
 * deeper; what follows them (`no`, `exit`) is not. A step reached both ways is at the shallower.
 */
export function stepDepths(diagram: FlowDiagram): Map<string, number> {
  const depth = new Map<string, number>();
  const out = outgoing(diagram.edges);
  const entered = new Set(diagram.edges.map(({ to }) => to));
  // Nodes nothing leads to start a walk; a graph that is one cycle starts at its first node.
  const queue = diagram.nodes.filter(({ id }) => !entered.has(id)).map(({ id }) => id);
  if (!queue.length && diagram.nodes[0]) queue.push(diagram.nodes[0].id);
  for (const id of queue) depth.set(id, 0);
  while (queue.length) {
    const id = queue.shift()!;
    for (const edge of out.get(id) ?? []) {
      const next = depth.get(id)! + (edge.label === "yes" || edge.label === "next" ? 1 : 0);
      const known = depth.get(edge.to);
      if (known !== undefined && known <= next) continue;
      depth.set(edge.to, next);
      queue.push(edge.to);
    }
  }
  return depth;
}

function outgoing(edges: readonly FlowDiagramEdge[]): Map<string, FlowDiagramEdge[]> {
  const out = new Map<string, FlowDiagramEdge[]>();
  for (const edge of edges) {
    const list = out.get(edge.from);
    if (list) list.push(edge);
    else out.set(edge.from, [edge]);
  }
  return out;
}

/** The functions `name` calls, directly or through others, itself included. */
function reached(diagram: FlowDiagram, name: string): Set<string> {
  const found = new Set([name]);
  for (const each of found) {
    for (const node of diagram.nodes) {
      const entered = node.function === each ? enteredFunction(diagram, node) : undefined;
      if (entered) found.add(entered);
    }
  }
  return found;
}

/**
 * Live runs on one function's nodes, by node ID. A run inside a helper stands on the helper's
 * call here when there is only one; with several the diagram cannot tell which.
 */
export function runMarks(diagram: FlowDiagram, name: string, runs: readonly RunSummary[]): Map<string, RunSummary[]> {
  const marks = new Map<string, RunSummary[]>();
  for (const run of runs) {
    const node = nodeForLine(diagram.nodes, run.line, run.path);
    if (!node) continue;
    let at: string | undefined = node.function === name ? node.id : undefined;
    if (!at) {
      const sites = diagram.nodes.filter((each) => {
        const entered = each.function === name ? enteredFunction(diagram, each) : undefined;
        return entered !== undefined && reached(diagram, entered).has(node.function);
      });
      if (sites.length === 1) at = sites[0]!.id;
    }
    if (!at) continue;
    const list = marks.get(at);
    if (list) list.push(run);
    else marks.set(at, [run]);
  }
  return marks;
}

/** Live runs whose current call is in each function. */
export function runsPerFunction(diagram: FlowDiagram, runs: readonly RunSummary[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const run of runs) {
    const node = nodeForLine(diagram.nodes, run.line, run.path);
    if (node) counts.set(node.function, (counts.get(node.function) ?? 0) + 1);
  }
  return counts;
}

/** The part of a function's graph a run went through. */
export interface RunPath {
  readonly nodes: ReadonlySet<string>;
  readonly edges: ReadonlySet<FlowDiagramEdge>;
  /** The node the run stands on, or ended at. */
  readonly at: string | undefined;
}

/** The node a journaled call is: on its line, the one whose label ends like the call's name. */
function nodeForCall(nodes: readonly FlowDiagramNode[], call: PlacedCall) {
  const path = call.path ?? "";
  const verb = call.name.slice(call.name.lastIndexOf(".") + 1);
  return (
    nodes.find(
      (node) =>
        node.line === call.line && node.path === path && node.label.slice(node.label.lastIndexOf(".") + 1) === verb,
    ) ?? nodeForLine(nodes, call.line, path)
  );
}

/**
 * The way a run took through function `name` of the diagram of its own version, from its
 * journal. `drawn` is that function's part (`functionDiagram`). In the main function the steps
 * between two calls are the shortest way that passes no other call; where there is none, only
 * the call itself is marked. A helper may have been entered many times, so only its calls are.
 */
export function runPath(
  diagram: FlowDiagram,
  name: string,
  drawn: FlowDiagram,
  calls: readonly PlacedCall[],
  status = "",
): RunPath {
  const nodes = new Set<string>();
  const edges = new Set<FlowDiagramEdge>();
  const byId = new Map(drawn.nodes.map((node) => [node.id, node]));
  if (flowFunctions(diagram)[0] !== name) {
    let last: string | undefined;
    for (const call of calls) {
      const node = nodeForCall(diagram.nodes, call);
      last = node && byId.has(node.id) ? node.id : undefined;
      if (last) nodes.add(last);
    }
    return { nodes, edges, at: last };
  }
  const out = outgoing(drawn.edges);
  let at: string | undefined = drawn.nodes[0]?.id;
  if (at) nodes.add(at);
  /** The shortest way from `from` to a node `wanted`, through silent steps only. */
  const way = (from: string, wanted: (node: FlowDiagramNode) => boolean): FlowDiagramEdge[] | undefined => {
    const cameBy = new Map<string, FlowDiagramEdge>();
    const queue = [from];
    while (queue.length) {
      const id = queue.shift()!;
      for (const edge of out.get(id) ?? []) {
        const node = byId.get(edge.to);
        if (!node || cameBy.has(edge.to)) continue;
        cameBy.set(edge.to, edge);
        if (wanted(node)) {
          const taken = [edge];
          while (taken[0]!.from !== from) taken.unshift(cameBy.get(taken[0]!.from)!);
          return taken;
        }
        if (SILENT.has(node.kind)) queue.push(edge.to);
      }
    }
    return undefined;
  };
  const go = (wanted: (node: FlowDiagramNode) => boolean): boolean => {
    const taken = at === undefined ? undefined : way(at, wanted);
    if (!taken) return false;
    for (const edge of taken) {
      edges.add(edge);
      nodes.add(edge.to);
    }
    at = taken.at(-1)!.to;
    return true;
  };

  /** Places called since the run entered the helper it is in. */
  let inside = new Set<string>();
  for (const call of calls) {
    const node = nodeForCall(diagram.nodes, call);
    if (!node) continue;
    const place = `${node.path}:${call.line}`;
    const enters = (each: FlowDiagramNode) => {
      const entered = enteredFunction(diagram, each);
      return entered !== undefined && reached(diagram, entered).has(node.function);
    };
    const wanted = node.function === name ? (each: FlowDiagramNode) => each.id === node.id : enters;
    if (node.function !== name) {
      const here = at ? byId.get(at) : undefined;
      // Still in the same helper, unless a line of a helper without a loop comes round again.
      const loops = diagram.nodes.some((each) => each.kind === "loop" && each.function === node.function);
      if (here && enters(here) && (loops || !inside.has(place))) {
        inside.add(place);
        continue;
      }
    }
    inside = new Set([place]);
    if (go(wanted)) continue;
    const alone = drawn.nodes.filter(wanted);
    if (alone.length === 1) {
      at = alone[0]!.id;
      nodes.add(at);
    }
  }
  if (status === "done") go((node) => node.kind === "return");
  if (status === "failed") go((node) => node.kind === "fail");
  return { nodes, edges, at };
}
