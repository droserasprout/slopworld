//! A flow's diagram as SVG: function groups, typed nodes, labelled edges, and live runs on the
//! node of their current call. Clicking a node jumps the editor to its line; clicking a run
//! marker opens that run. Geometry comes from `diagramLayout.ts`.

import { createMemo, For, Show } from "solid-js";
import { statusLabel } from "../../app/services/runs";
import type { FlowDiagram, RunSummary } from "../../protocol/gen/slopworld_pb";
import { layoutDiagram, NODE_HEIGHT, NODE_WIDTH, type PlacedNode } from "./diagramLayout";

/** Characters of a label that fit a node; the full label is the node's tooltip. */
const LABEL_FIT = 22;

const fit = (label: string) => (label.length > LABEL_FIT ? `${label.slice(0, LABEL_FIT - 1)}…` : label);

const KIND_NAMES: Record<string, string> = {
  start: "Start",
  call: "Call",
  wait: "Wait",
  ask: "Asks you",
  branch: "If",
  loop: "Loop",
  return: "Return",
  fail: "Fail",
  function: "Function",
};

function tooltip(placed: PlacedNode): string {
  const { node, runs } = placed;
  const lines = [`${KIND_NAMES[node.kind] ?? node.kind}: ${node.label}`, node.line ? `line ${node.line}` : ""];
  for (const run of runs)
    lines.push(`run ${run.id}: ${statusLabel(run.status)}${run.waitingOn ? `, ${run.waitingOn}` : ""}`);
  return lines.filter(Boolean).join("\n");
}

export function FlowDiagramView(props: {
  diagram: FlowDiagram;
  runs: readonly RunSummary[];
  onJump: (line: number) => void;
  onRun: (run: RunSummary) => void;
}) {
  const layout = createMemo(() => layoutDiagram(props.diagram, props.runs));
  return (
    <Show
      when={layout().nodes.length}
      fallback={<p class="flows-dim">No diagram yet: the daemon draws one once the flow parses.</p>}
    >
      <div class="flow-diagram">
        <svg
          width={layout().width}
          height={layout().height}
          viewBox={`0 0 ${layout().width} ${layout().height}`}
          role="img"
          aria-label="Flow diagram"
        >
          <defs>
            <marker id="flow-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto">
              <path d="M 0 0 L 8 4 L 0 8 z" class="flow-diagram-arrow" />
            </marker>
          </defs>
          <For each={layout().groups} keyed={(group) => group.name}>
            {(group) => (
              <g class="flow-diagram-group">
                <rect x={group().x} y={group().y} width={group().width} height={group().height} rx="8" />
                <text x={group().x + 10} y={group().y + 16}>
                  {group().name ? `def ${group().name}` : "module"}
                </text>
              </g>
            )}
          </For>
          <For each={layout().edges}>
            {(placed) => (
              <g class={["flow-diagram-edge", { back: placed.back }]}>
                <path d={placed.path} marker-end="url(#flow-arrow)" />
                <Show when={placed.edge.label}>
                  <text x={placed.labelX} y={placed.labelY}>
                    {placed.edge.label}
                  </text>
                </Show>
              </g>
            )}
          </For>
          <For each={layout().nodes} keyed={(placed) => placed.node.id}>
            {(placed) => (
              <g
                class={["flow-diagram-node", `kind-${placed().node.kind}`, { live: placed().runs.length > 0 }]}
                role="button"
                tabindex="0"
                aria-label={tooltip(placed())}
                onClick={() => props.onJump(placed().node.line)}
                onKeyDown={(event) => {
                  if (event.key !== "Enter" && event.key !== " ") return;
                  event.preventDefault();
                  props.onJump(placed().node.line);
                }}
              >
                <title>{tooltip(placed())}</title>
                <rect
                  x={placed().x}
                  y={placed().y}
                  width={NODE_WIDTH}
                  height={NODE_HEIGHT}
                  rx={["start", "return", "fail", "function"].includes(placed().node.kind) ? 15 : 4}
                />
                <text x={placed().x + NODE_WIDTH / 2} y={placed().y + NODE_HEIGHT / 2 + 4} text-anchor="middle">
                  {fit(placed().node.label)}
                </text>
                <Show when={placed().runs.length}>
                  <g
                    class={["flow-diagram-runs", `status-${placed().runs[0]!.status}`]}
                    onClick={(event) => {
                      event.stopPropagation();
                      props.onRun(placed().runs[0]!);
                    }}
                  >
                    <circle cx={placed().x + NODE_WIDTH - 2} cy={placed().y + 2} r="9" />
                    <text x={placed().x + NODE_WIDTH - 2} y={placed().y + 6} text-anchor="middle">
                      {placed().runs.length}
                    </text>
                  </g>
                </Show>
              </g>
            )}
          </For>
        </svg>
      </div>
    </Show>
  );
}
