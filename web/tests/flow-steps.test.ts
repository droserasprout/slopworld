import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { DELIVER_DIAGRAM, LINE } from "../src/demo/runs";
import { type FlowDiagram, FlowDiagramSchema, RunSummarySchema } from "../src/protocol/gen/slopworld_pb";
import {
  enteredFunction,
  flowFunctions,
  functionDiagram,
  leadingFunction,
  runMarks,
  runPath,
  runsPerFunction,
  stepDepths,
} from "../src/views/flows/flowSteps";

const deliver = create(FlowDiagramSchema, DELIVER_DIAGRAM);
const main = functionDiagram(deliver, "deliver");
const node = (diagram: FlowDiagram, id: string) => diagram.nodes.find((each) => each.id === id)!;
const run = (id: string, line: number) =>
  create(RunSummarySchema, { id, line, status: "waiting" } as MessageInitShape<typeof RunSummarySchema>);

describe("flow steps", () => {
  it("draws one function at a time, the main one from the flow's start", () => {
    expect(flowFunctions(deliver)).toEqual(["deliver", "alert", "fix", "vm", "review"]);
    // The start and the function's head are one step.
    expect(main.nodes[0]).toMatchObject({ kind: "start", label: "Deliver" });
    expect(main.nodes.some(({ kind }) => kind === "function")).toBe(false);
    expect(main.edges.filter(({ from }) => from === main.nodes[0]!.id).map(({ to }) => to)).toEqual(["n24"]);
    const fix = functionDiagram(deliver, "fix");
    expect(fix.nodes[0]).toMatchObject({ kind: "function", label: "fix" });
    expect(new Set(fix.nodes.map((each) => each.function))).toEqual(new Set(["fix"]));
    expect(functionDiagram(deliver, "gone").nodes).toEqual([]);
  });

  it("knows a call of the flow's own function from one of the API", () => {
    expect(enteredFunction(deliver, node(deliver, "n38"))).toBe("review");
    expect(enteredFunction(deliver, node(deliver, "n29"))).toBeUndefined();
  });

  it("nests steps as the source does", () => {
    const depth = stepDepths(main);
    // In the loop, in `if not rebase.ok`, and back at the loop's level after its `continue`.
    expect(["n24", "n25", "n27", "n28", "n29", "n31", "n32"].map((id) => depth.get(id))).toEqual([0, 1, 2, 1, 2, 3, 1]);
    // After the loop.
    expect(depth.get("n50")).toBe(0);
    const cycle = create(FlowDiagramSchema, {
      nodes: [{ id: "a" }, { id: "b" }],
      edges: [
        { from: "a", to: "b", label: "next" },
        { from: "b", to: "a" },
      ],
    });
    expect([...stepDepths(cycle)]).toEqual([
      ["a", 0],
      ["b", 1],
    ]);
  });

  it("stands a run inside a helper on its call, when there is only one", () => {
    const runs = [run("here", LINE.rebase), run("asking", LINE.ask), run("fixing", LINE.fix)];
    const marks = runMarks(deliver, "deliver", runs);
    expect([...marks].map(([id, list]) => [id, list.map((each) => each.id)])).toEqual([
      ["n25", ["here"]],
      ["n38", ["asking"]],
      // `fix` is called from four places: only its own drawing can place the run.
    ]);
    expect([...runMarks(deliver, "fix", runs).keys()]).toEqual(["n5"]);
    expect(runsPerFunction(deliver, runs)).toEqual(
      new Map([
        ["deliver", 1],
        ["review", 1],
        ["fix", 1],
      ]),
    );
  });
});

describe("the way a run took", () => {
  const call = (name: string, line: number) => ({ name, line });
  const review = [
    call("prompt", LINE.prompt),
    call("worker.spawn", LINE.spawn),
    call("worker.result", LINE.spawn),
    call("card.update", LINE.toReview),
    call("ask.host", LINE.ask),
  ];

  it("takes the arms between its calls", () => {
    const path = runPath(deliver, "deliver", main, [call("worktree.rebase", LINE.rebase), ...review]);
    expect([...path.nodes]).toEqual(["n52", "n24", "n25", "n26", "n28", "n32", "n33", "n34", "n35", "n37", "n38"]);
    expect(path.at).toBe("n38");
    // The branch did not move, so the checks were passed over.
    expect(path.nodes.has("n29")).toBe(false);
    expect([...path.edges].map(({ from, to }) => `${from}>${to}`)).toContain("n28>n32");
  });

  it("finds which call of a helper it went through, and the loop back", () => {
    const calls = [
      call("worktree.rebase", LINE.rebase),
      call("checks.run", LINE.checks),
      call("task.send", LINE.fix),
      call("worktree.rebase", LINE.rebase),
    ];
    const fixing = runPath(deliver, "deliver", main, calls.slice(0, 3));
    expect(fixing.at).toBe("n31");
    expect(fixing.nodes.has("n27")).toBe(false);
    expect(runPath(deliver, "deliver", main, calls).at).toBe("n25");
  });

  it("stays in a helper while it loops, and tells two calls of a plain one apart", () => {
    const asked = [call("worktree.rebase", LINE.rebase), ...review];
    // Deploy, then asked again: all inside `review`.
    const again = [...asked, call("host.run", LINE.deploy), call("ask.host", LINE.ask)];
    expect(runPath(deliver, "deliver", main, again).at).toBe("n38");
    const landing = [...again, call("host.run", LINE.vmStatus), call("host.run", LINE.vmStatus)];
    expect(runPath(deliver, "deliver", main, landing).at).toBe("n42");
    const landed = runPath(deliver, "deliver", main, [...landing, call("worktree.land", LINE.land)], "done");
    expect(landed.at).toBe("n47");
    expect(landed.nodes.has("n43")).toBe(true);
  });

  it("marks only the call where no way leads to it, and only calls in a helper", () => {
    const jumped = runPath(deliver, "deliver", main, [call("worktree.land", LINE.land)]);
    expect([...jumped.nodes]).toEqual(["n52", "n43"]);
    expect(jumped.edges.size).toBe(0);
    expect(runPath(deliver, "deliver", main, [call("gone", 999)]).at).toBe("n52");
    const helper = runPath(deliver, "review", functionDiagram(deliver, "review"), review);
    expect([...helper.nodes]).toEqual(["n18"]);
    expect(helper.at).toBe("n18");
  });
});

describe("steps in a loaded file", () => {
  // `simplify.star`: main hands everything to `survey`, whose line 4 is main's `return` line too.
  const lib = { function: "survey", path: "survey.star" };
  const thin = create(FlowDiagramSchema, {
    nodes: [
      { id: "m", kind: "function", label: "simplify", line: 3, function: "simplify" },
      { id: "c", kind: "call", label: "survey", line: 4, function: "simplify" },
      { id: "r", kind: "return", label: "return survey(…)", line: 4, function: "simplify" },
      { id: "f", kind: "function", label: "survey", line: 1, ...lib },
      { id: "w", kind: "call", label: "worker.spawn", line: 4, ...lib },
      { id: "a", kind: "ask", label: "ask.host", line: 6, ...lib },
      { id: "e", kind: "return", label: "return", line: 7, ...lib },
      { id: "s", kind: "start", label: "Simplify", line: 9 },
    ],
    edges: [
      { from: "m", to: "c" },
      { from: "c", to: "r" },
      { from: "f", to: "w" },
      { from: "w", to: "a" },
      { from: "a", to: "e" },
      { from: "s", to: "m" },
    ],
  });
  const calls = [
    { name: "worker.spawn", line: 4, path: "survey.star" },
    { name: "worker.spawn", line: 4, path: "survey.star" },
    { name: "ask.host", line: 6, path: "survey.star" },
  ];

  it("shows the helper first where main only hands over to it", () => {
    expect(flowFunctions(thin)).toEqual(["simplify", "survey"]);
    expect(leadingFunction(thin)).toBe("survey");
    expect(leadingFunction(deliver)).toBe("deliver");
    expect(leadingFunction(create(FlowDiagramSchema, {}))).toBe("");
  });

  it("marks a run's calls by file and line", () => {
    const inside = runPath(thin, "survey", functionDiagram(thin, "survey"), calls);
    expect([...inside.nodes]).toEqual(["w", "a"]);
    expect(inside.at).toBe("a");
    const outside = runPath(thin, "simplify", functionDiagram(thin, "simplify"), calls, "done");
    expect([...outside.nodes]).toEqual(["s", "c", "r"]);
    // A call journaled before files were recorded is on main's line.
    const old = [{ name: "worker.spawn", line: 4 }];
    expect(runPath(thin, "simplify", functionDiagram(thin, "simplify"), old).at).toBe("c");
    expect(runPath(thin, "survey", functionDiagram(thin, "survey"), old).nodes.size).toBe(0);
    expect(leadingFunction(thin, old)).toBe("simplify");
    expect(leadingFunction(thin, calls)).toBe("survey");
  });
});
