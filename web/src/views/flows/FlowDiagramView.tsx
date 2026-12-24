//! A flow's diagram, one function at a time: the main one first, a helper on demand. A wide
//! screen draws it as a graph that fits its width (`diagramLayout.ts`), a narrow one as a list
//! of steps nested as in the source. Live runs stand on the node of their current call, and a
//! run's page marks the way it took (`flowSteps.ts`). A step that calls a helper shows the
//! helper; any other jumps to its source line.

import { createMemo, createSignal, For, Show } from "solid-js";
import { statusLabel } from "../../app/services/runs";
import { narrowScreen } from "../../platform/narrow";
import type { FlowCallView, FlowDiagram, FlowDiagramNode, RunSummary } from "../../protocol/gen/slopworld_pb";
import { type MenuItem, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { GROUP_TITLE, layoutDiagram, NODE_HEIGHT, NODE_WIDTH } from "./diagramLayout";
import {
  enteredFunction,
  flowFunctions,
  functionDiagram,
  leadingFunction,
  type RunPath,
  runMarks,
  runPath,
  runsPerFunction,
  stepDepths,
} from "./flowSteps";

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

function tooltip(node: FlowDiagramNode, runs: readonly RunSummary[], entered: string | undefined): string {
  const lines = [
    `${KIND_NAMES[node.kind] ?? node.kind}: ${node.label}`,
    node.line ? `${node.path} line ${node.line}`.trimStart() : "",
  ];
  if (entered) lines.push(`Shows ${entered}`);
  for (const run of runs)
    lines.push(`run ${run.id}: ${statusLabel(run.status)}${run.waitingOn ? `, ${run.waitingOn}` : ""}`);
  return lines.filter(Boolean).join("\n");
}

/** The runs on one diagram node as menu rows, each opening its run. */
export function runMenuItems(runs: readonly RunSummary[], onRun: (run: RunSummary) => void): MenuItem[] {
  return runs.map((run) => ({
    label: `#${run.id}`,
    detail: statusLabel(run.status),
    tip: run.waitingOn ? `waiting on ${run.waitingOn}` : undefined,
    run: () => onRun(run),
  }));
}

/** The run whose way is marked: its journal, and how it stands. */
export interface TracedRun {
  readonly calls: readonly Pick<FlowCallView, "line" | "name" | "path">[];
  readonly status: string;
}

interface StepProps {
  readonly drawn: FlowDiagram;
  readonly marks: ReadonlyMap<string, readonly RunSummary[]>;
  readonly path: RunPath | undefined;
  readonly status: string;
  entered(node: FlowDiagramNode): string | undefined;
  open(node: FlowDiagramNode): void;
  openRuns(marker: Element, runs: readonly RunSummary[]): void;
}

export function FlowDiagramView(props: {
  diagram: FlowDiagram;
  runs?: readonly RunSummary[];
  trace?: TracedRun;
  /** A step's source line; `path` names the loaded file it is in, empty for the flow's own. */
  onJump: (line: number, path: string) => void;
  onRun?: (run: RunSummary) => void;
}) {
  const narrow = useValue(narrowScreen);
  const names = createMemo(() => flowFunctions(props.diagram));
  const [chosen, setChosen] = createSignal("");
  // An edit may drop the function on show: the leading one takes its place.
  const shown = createMemo(() =>
    names().includes(chosen()) ? chosen() : leadingFunction(props.diagram, props.trace?.calls),
  );
  const runs = () => props.runs ?? [];
  const counts = createMemo(() => runsPerFunction(props.diagram, runs()));
  const drawn = createMemo(() => functionDiagram(props.diagram, shown()));
  const marks = createMemo(() => runMarks(props.diagram, shown(), runs()));
  const path = createMemo(() =>
    props.trace ? runPath(props.diagram, shown(), drawn(), props.trace.calls, props.trace.status) : undefined,
  );
  const entered = (node: FlowDiagramNode) => enteredFunction(props.diagram, node);
  const open = (node: FlowDiagramNode) => {
    const helper = entered(node);
    if (helper) setChosen(helper);
    else props.onJump(node.line, node.path);
  };
  // One run opens at once; several are listed under the marker, each reachable.
  const openRuns = (marker: Element, at: readonly RunSummary[]) => {
    const onRun = props.onRun ?? (() => undefined);
    if (at.length === 1) onRun(at[0]!);
    else openMenuUnder(marker, runMenuItems(at, onRun));
  };
  return (
    <Show
      when={props.diagram.nodes.length}
      fallback={<p class="flows-dim">No diagram yet: the daemon draws one once the flow parses.</p>}
    >
      <div class="flow-diagram">
        <Show when={names().length > 1}>
          <nav class="flow-functions" aria-label="Functions">
            <For each={names()}>
              {(name) => (
                <button
                  type="button"
                  class={["flow-function", { active: shown() === name }]}
                  aria-pressed={shown() === name ? "true" : "false"}
                  onClick={() => setChosen(name)}
                >
                  {name || "module"}
                  <Show when={counts().get(name)}>
                    {(count) => (
                      <span
                        class="flow-function-runs"
                        title={count() === 1 ? "1 live run here" : `${count()} live runs here`}
                      >
                        {count()}
                      </span>
                    )}
                  </Show>
                </button>
              )}
            </For>
          </nav>
        </Show>
        <Show
          when={narrow()}
          fallback={
            <Graph
              drawn={drawn()}
              marks={marks()}
              path={path()}
              status={props.trace?.status ?? ""}
              entered={entered}
              open={open}
              openRuns={openRuns}
            />
          }
        >
          <Steps
            drawn={drawn()}
            marks={marks()}
            path={path()}
            status={props.trace?.status ?? ""}
            entered={entered}
            open={open}
            openRuns={openRuns}
          />
        </Show>
      </div>
    </Show>
  );
}

/** Enter and Space act as a click on an SVG control. */
const pressed = (act: (target: Element) => void) => (event: KeyboardEvent & { currentTarget: Element }) => {
  if (event.key !== "Enter" && event.key !== " ") return;
  event.preventDefault();
  event.stopPropagation();
  act(event.currentTarget);
};

/** How a node stands to the traced run. */
const traceClass = (path: RunPath | undefined, id: string, status: string) =>
  path ? (path.at === id ? ["taken", "at", `status-${status}`] : path.nodes.has(id) ? ["taken"] : ["untaken"]) : [];

function Graph(props: StepProps) {
  const layout = createMemo(() => layoutDiagram(props.drawn, props.marks));
  const height = () => Math.max(0, layout().height - GROUP_TITLE);
  const taken = (edge: { from: string; to: string }) =>
    !!props.path && [...props.path.edges].some((each) => each.from === edge.from && each.to === edge.to);
  return (
    <svg
      class={{ traced: !!props.path }}
      style={{ "max-width": `${layout().width}px` }}
      viewBox={`0 ${GROUP_TITLE} ${layout().width} ${height()}`}
      role="img"
      aria-label="Flow diagram"
    >
      <defs>
        {/* Sized in the diagram's units, so a taken edge is thicker with the same head. */}
        <marker
          id="flow-arrow"
          viewBox="0 0 8 8"
          refX="7"
          refY="4"
          markerWidth="8"
          markerHeight="8"
          markerUnits="userSpaceOnUse"
          orient="auto"
        >
          <path d="M 0 0 L 8 4 L 0 8 z" class="flow-diagram-arrow" />
        </marker>
      </defs>
      <For each={layout().edges}>
        {(placed) => (
          <g class={["flow-diagram-edge", { back: placed.back, taken: taken(placed.edge) }]}>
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
        {(placed) => {
          const helper = () => props.entered(placed().node);
          const tip = () => tooltip(placed().node, placed().runs, helper());
          return (
            <g
              class={[
                "flow-diagram-node",
                `kind-${placed().node.kind}`,
                { live: placed().runs.length > 0, helper: !!helper() },
                ...traceClass(props.path, placed().node.id, props.status),
              ]}
              role="button"
              tabindex="0"
              aria-label={tip()}
              onClick={() => props.open(placed().node)}
              onKeyDown={pressed(() => props.open(placed().node))}
            >
              <title>{tip()}</title>
              <rect
                x={placed().x}
                y={placed().y}
                width={NODE_WIDTH}
                height={NODE_HEIGHT}
                rx={["start", "return", "fail", "function"].includes(placed().node.kind) ? 15 : 4}
              />
              <text x={placed().x + NODE_WIDTH / 2} y={placed().y + NODE_HEIGHT / 2 + 4} text-anchor="middle">
                {fit(placed().node.label)}
                {helper() ? " ›" : ""}
              </text>
              <Show when={placed().runs.length}>
                <g
                  class={["flow-diagram-runs", `status-${placed().runs[0]!.status}`]}
                  role="button"
                  tabindex="0"
                  aria-label={
                    placed().runs.length === 1
                      ? `Open run ${placed().runs[0]!.id}`
                      : `${placed().runs.length} runs here`
                  }
                  aria-haspopup={placed().runs.length > 1 ? "menu" : undefined}
                  onClick={(event) => {
                    event.stopPropagation();
                    props.openRuns(event.currentTarget, placed().runs);
                  }}
                  onKeyDown={pressed((target) => props.openRuns(target, placed().runs))}
                >
                  <circle cx={placed().x + NODE_WIDTH - 2} cy={placed().y + 2} r="9" />
                  <text x={placed().x + NODE_WIDTH - 2} y={placed().y + 6} text-anchor="middle">
                    {placed().runs.length}
                  </text>
                </g>
              </Show>
            </g>
          );
        }}
      </For>
    </svg>
  );
}

/** The same steps as a list, nested as in the source. */
function Steps(props: StepProps) {
  const depths = createMemo(() => stepDepths(props.drawn));
  const steps = () => props.drawn.nodes.filter((node) => node.kind !== "start" && node.kind !== "function");
  // The first step is a level below the start only when a loop or branch opens there.
  const text = (node: FlowDiagramNode) => (node.kind === "branch" ? `if ${node.label}` : node.label);
  return (
    <ol class={["flow-steps", { traced: !!props.path }]}>
      <For each={steps()} keyed={(node) => node.id}>
        {(node) => {
          const runs = () => props.marks.get(node().id) ?? [];
          return (
            <li
              class={["flow-step", `kind-${node().kind}`, ...traceClass(props.path, node().id, props.status)]}
              style={{ "--depth": depths().get(node().id) ?? 0 }}
            >
              <button type="button" class="flow-step-main" onClick={() => props.open(node())}>
                <span class="flow-step-mark" aria-hidden="true" />
                <span class="flow-step-text">{text(node())}</span>
                <Show when={props.entered(node())}>
                  <span class="flows-dim">›</span>
                </Show>
              </button>
              <Show when={runs().length}>
                <button
                  type="button"
                  class={["flow-step-runs", `status-${runs()[0]!.status}`]}
                  aria-label={runs().length === 1 ? `Open run ${runs()[0]!.id}` : `${runs().length} runs here`}
                  onClick={(event) => props.openRuns(event.currentTarget, runs())}
                >
                  {runs().length === 1 ? `#${runs()[0]!.id}` : `${runs().length} runs`}
                </button>
              </Show>
            </li>
          );
        }}
      </For>
    </ol>
  );
}
