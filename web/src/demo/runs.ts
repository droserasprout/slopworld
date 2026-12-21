//! Canned flow runs for the demo: one Deliver run of each status (a live one parked on the
//! Inbox's review decision, one uncertain), a timeline for each, the diagrams of the demo
//! flows, and the replies of Test, Try and Start. Run actions and starts apply in memory and
//! push `runs` like the daemon; a start whose key value has a live run is refused, naming it.

import type { MessageInitShape } from "@bufbuild/protobuf";
import type {
  FlowCallViewSchema,
  FlowDiagramSchema,
  FlowLinkSchema,
  RunDetailSchema,
  RunSummarySchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import type { DemoDaemon } from "./daemon";

type RunInit = MessageInitShape<typeof RunSummarySchema>;
type DetailInit = MessageInitShape<typeof RunDetailSchema>;
type CallInit = MessageInitShape<typeof FlowCallViewSchema>;
type DiagramInit = MessageInitShape<typeof FlowDiagramSchema>;
type LinkInit = MessageInitShape<typeof FlowLinkSchema>;

const PROJECT = "p-slopworld";
/** The preset-path-check worktree (`world.ts`), under review in run r-12. */
const PRESET = "5f2c9a81d4e07b36";
const HASH = "5e1f0c7d9a2b4c6e8f1a3b5c7d9e0f2a4b6c8d0e1f3a5b7c9d1e3f5a7b9c1d3e";

const at = (minutes: number) => BigInt(Math.round(Date.now() - minutes * 60_000));
const ahead = (minutes: number) => BigInt(Math.round(Date.now() + minutes * 60_000));

const worktree = (id: string, label: string): LinkInit => ({ kind: "worktree", id, label });

/** The demo Deliver's diagram (`flows.ts` DELIVER), as `flows::diagram` draws it. */
export const DELIVER_DIAGRAM: DiagramInit = {
  nodes: [
    { id: "n0", kind: "function", label: "fix", line: 1, function: "fix" },
    { id: "n1", kind: "wait", label: "task.send", line: 3, function: "fix" },
    { id: "n2", kind: "return", label: "return", line: 3, function: "fix" },
    { id: "n3", kind: "function", label: "deliver", line: 5, function: "deliver" },
    { id: "n4", kind: "loop", label: "for round in range(6)", line: 7, function: "deliver" },
    { id: "n5", kind: "call", label: "wt.rebase", line: 8, function: "deliver" },
    { id: "n6", kind: "branch", label: "not rebase.ok", line: 9, function: "deliver" },
    { id: "n7", kind: "call", label: "fix", line: 10, function: "deliver" },
    { id: "n8", kind: "ask", label: "ask.host", line: 12, function: "deliver" },
    { id: "n9", kind: "branch", label: 'you.choice == "land"', line: 21, function: "deliver" },
    { id: "n10", kind: "call", label: "wt.land", line: 22, function: "deliver" },
    { id: "n11", kind: "return", label: "return wt.land()", line: 22, function: "deliver" },
    { id: "n12", kind: "call", label: "fix", line: 23, function: "deliver" },
    { id: "n13", kind: "fail", label: "fail: gave up after 6 rounds", line: 24, function: "deliver" },
    { id: "n14", kind: "start", label: "Deliver", line: 26, function: "" },
  ],
  edges: [
    { from: "n0", to: "n1" },
    { from: "n1", to: "n2" },
    { from: "n3", to: "n4" },
    { from: "n4", to: "n5", label: "next" },
    { from: "n5", to: "n6" },
    { from: "n6", to: "n7", label: "yes" },
    { from: "n7", to: "n4", label: "repeat" },
    { from: "n6", to: "n8", label: "no" },
    { from: "n8", to: "n9" },
    { from: "n9", to: "n10", label: "yes" },
    { from: "n10", to: "n11" },
    { from: "n9", to: "n12", label: "no" },
    { from: "n12", to: "n4", label: "repeat" },
    { from: "n4", to: "n13", label: "exit" },
    { from: "n14", to: "n3" },
  ],
};

/** The demo Tidy's diagram. */
export const TIDY_DIAGRAM: DiagramInit = {
  nodes: [
    { id: "n0", kind: "function", label: "tidy", line: 1, function: "tidy" },
    { id: "n1", kind: "call", label: "worktree.list", line: 3, function: "tidy" },
    { id: "n2", kind: "loop", label: "for wt in worktree.list(landed=True)", line: 3, function: "tidy" },
    { id: "n3", kind: "call", label: "wt.remove", line: 4, function: "tidy" },
    { id: "n4", kind: "return", label: "return", line: 4, function: "tidy" },
    { id: "n5", kind: "start", label: "Tidy landed worktrees", line: 6, function: "" },
  ],
  edges: [
    { from: "n0", to: "n1" },
    { from: "n1", to: "n2" },
    { from: "n2", to: "n3", label: "next" },
    { from: "n3", to: "n2", label: "repeat" },
    { from: "n2", to: "n4", label: "exit" },
    { from: "n5", to: "n0" },
  ],
};

const rebase = (idx: number, minutes: number, moved: boolean, links: LinkInit[]): CallInit => ({
  idx,
  name: "worktree.rebase",
  argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
  state: "finished",
  outcomeJson: JSON.stringify({ $type: "RebaseResult", ok: true, moved, error: "" }),
  line: 8,
  startedMs: at(minutes),
  finishedMs: at(minutes - 0.2),
  links,
});

/** A review round: rebase, ask, and a fix after "changes". */
function round(first: number, minutes: number, subject: LinkInit, decision: string, task: string): CallInit[] {
  return [
    rebase(first, minutes, first > 0, [subject]),
    {
      idx: first + 1,
      name: "ask.host",
      argsJson: JSON.stringify({ about: { $ref: "worktree" }, text: "ready for review", choices: ["land", "changes"] }),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "Answer", choice: "changes", comment: "Cover the hidden-path case." }),
      line: 12,
      startedMs: at(minutes - 1),
      finishedMs: at(minutes - 30),
      links: [{ kind: "decision", id: decision, label: "review" }, subject],
    },
    {
      idx: first + 2,
      name: "task.send",
      argsJson: JSON.stringify({
        to: { $ref: "agent" },
        text: "Changes requested:\nCover the hidden-path case.",
        wait: true,
      }),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "Task", id: task, status: "done" }),
      line: 3,
      startedMs: at(minutes - 30),
      finishedMs: at(minutes - 60),
      links: [
        { kind: "task", id: task, label: task },
        { kind: "agent", id: "lead", label: "lead" },
      ],
    },
  ];
}

interface CannedRun {
  summary: RunInit;
  detail: Omit<DetailInit, "run">;
}

function cannedRuns(): CannedRun[] {
  const preset = worktree(PRESET, "preset-path-check");
  const run = (summary: RunInit, calls: CallInit[], extra: Partial<Omit<DetailInit, "run">> = {}): CannedRun => ({
    summary: {
      project: PROJECT,
      flow: "deliver",
      mode: "on",
      owner: "host",
      calls: calls.length,
      ...summary,
    },
    detail: {
      calls,
      log: [],
      inputsJson: JSON.stringify({ worktree: summary.subject?.label ?? "", agent: "lead" }),
      sourceHash: HASH,
      created: [],
      ...extra,
    },
  });
  return [
    run(
      {
        id: "r-12",
        status: "needs_you",
        subject: preset,
        key: PRESET,
        waitingOn: "your decision",
        deadlineMs: ahead(6 * 60),
        startedMs: at(190),
        updatedMs: at(12),
        decision: "d-7",
        line: 12,
      },
      [
        ...round(0, 190, preset, "d-5", "t-201"),
        rebase(3, 70, true, [preset]),
        {
          idx: 4,
          name: "ask.host",
          argsJson: JSON.stringify({
            about: { $ref: "worktree" },
            text: "ready for review",
            choices: ["land", "changes"],
          }),
          state: "started",
          line: 12,
          startedMs: at(12),
          links: [
            { kind: "decision", id: "d-7", label: "review" },
            { kind: "card", id: "SW-42", label: "SW-42" },
            preset,
          ],
        },
      ],
      {
        log: ["round 1: rebased cleanly", "round 1: changes requested", "round 2: rebased onto 6d3f7b2"],
        created: [{ kind: "task", id: "t-201", label: "t-201: Changes requested" }],
      },
    ),
    run(
      {
        id: "r-13",
        status: "running",
        subject: worktree("w-docs", "sandbox-docs"),
        key: "w-docs",
        startedMs: at(1),
        updatedMs: at(0.2),
        line: 8,
      },
      [
        {
          idx: 0,
          name: "worktree.rebase",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          state: "started",
          line: 8,
          startedMs: at(0.2),
          links: [worktree("w-docs", "sandbox-docs")],
        },
      ],
    ),
    run(
      {
        id: "r-14",
        status: "waiting",
        subject: worktree("w-quota", "disk-quota"),
        key: "w-quota",
        waitingOn: "task t-203 finished",
        deadlineMs: ahead(7 * 60),
        startedMs: at(75),
        updatedMs: at(60),
        line: 3,
      },
      [
        rebase(0, 75, false, [worktree("w-quota", "disk-quota")]),
        {
          idx: 1,
          name: "task.send",
          argsJson: JSON.stringify({ to: { $ref: "agent" }, text: "disk-quota: rebase on main conflicts", wait: true }),
          state: "started",
          line: 3,
          startedMs: at(60),
          links: [
            { kind: "task", id: "t-203", label: "t-203" },
            { kind: "agent", id: "tests", label: "tests" },
          ],
        },
      ],
      { created: [{ kind: "task", id: "t-203", label: "t-203: rebase conflicts" }] },
    ),
    run(
      {
        id: "r-11",
        status: "uncertain",
        subject: worktree("w-timer", "timer-preview"),
        key: "w-timer",
        waitingOn: "your decision on an interrupted call",
        startedMs: at(300),
        updatedMs: at(240),
        line: 8,
      },
      [
        rebase(0, 300, false, [worktree("w-timer", "timer-preview")]),
        {
          idx: 1,
          name: "worktree.rebase",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          state: "started",
          line: 8,
          startedMs: at(240),
          links: [worktree("w-timer", "timer-preview")],
        },
      ],
      { log: ["the daemon restarted while worktree.rebase ran"] },
    ),
    run(
      {
        id: "r-9",
        status: "done",
        subject: worktree("w-resume", "resume-conversation"),
        startedMs: at(60 * 26),
        updatedMs: at(60 * 24),
        finishedMs: at(60 * 24),
        line: 22,
      },
      [
        rebase(0, 60 * 26, false, [worktree("w-resume", "resume-conversation")]),
        {
          idx: 1,
          name: "worktree.land",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" } }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "LandResult", ok: true, head: "b81c0de" }),
          line: 22,
          startedMs: at(60 * 24),
          finishedMs: at(60 * 24),
          links: [worktree("w-resume", "resume-conversation")],
        },
      ],
    ),
    run(
      {
        id: "r-8",
        status: "failed",
        subject: preset,
        error: "gave up after 6 rounds",
        startedMs: at(60 * 50),
        updatedMs: at(60 * 30),
        finishedMs: at(60 * 30),
        line: 24,
      },
      [rebase(0, 60 * 50, false, [preset])],
    ),
    run(
      {
        id: "r-7",
        status: "cancelled",
        subject: preset,
        startedMs: at(60 * 72),
        updatedMs: at(60 * 70),
        finishedMs: at(60 * 70),
        line: 8,
      },
      [rebase(0, 60 * 72, false, [preset])],
    ),
  ];
}

const LIVE = new Set(["running", "waiting", "needs_you", "uncertain"]);

export class DemoRuns {
  #runs = cannedRuns();
  #revision = 1;
  #next = 15;
  /** Called after runs change: the flow list's counts move with them. */
  changed: () => void = () => undefined;

  constructor(readonly daemon: DemoDaemon) {
    daemon.on("flowRuns", ({ query }) => {
      const revision = String(this.#revision);
      if (query.get("since") === revision) return { unchanged: true, revision };
      const project = query.get("project");
      const flow = query.get("flow");
      const live = query.get("live") === "true";
      const runs = this.#runs
        .map(({ summary }) => summary)
        .filter(
          (run) =>
            (!project || run.project === project || project === "slopworld") &&
            (!flow || run.flow === flow) &&
            (!live || LIVE.has(run.status ?? "")),
        );
      return { runs, revision };
    });
    daemon.on("flowRun", ({ params }) => {
      const found = this.#runs.find((each) => each.summary.id === params.id);
      return found ? { run: found.summary, ...found.detail } : undefined;
    });
    daemon.change("flowRun", ({ params, request }) => this.#act(String(params.id), request));
    daemon.change("flowStart", ({ params, request }) =>
      this.#start(String(params.name), String(request.inputsJson ?? "{}")),
    );
    daemon.change("flowTest", () => ({
      tests: [
        {
          name: "test_lands_when_approved",
          passed: true,
          line: 1,
          calls: [
            { idx: 0, name: "worktree.rebase", state: "planned", line: 8, argsJson: '{"onto":"main"}' },
            { idx: 1, name: "ask.host", state: "planned", line: 12, outcomeJson: '{"choice":"land"}' },
            { idx: 2, name: "worktree.land", state: "planned", line: 22 },
          ],
        },
      ],
    }));
    daemon.change("flowDryRun", ({ request }) => ({
      outcome: "waiting",
      calls: [
        {
          idx: 0,
          name: "worktree.rebase",
          state: "planned",
          line: 8,
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          outcomeJson: JSON.stringify({ $type: "RebaseResult", ok: true, moved: false }),
        },
        {
          idx: 1,
          name: "ask.host",
          state: "planned",
          line: 12,
          argsJson: JSON.stringify({ about: { $ref: "worktree" }, choices: ["land", "changes"] }),
        },
      ],
      log: [request.outbox ? `trigger: ${String(request.outbox)}:${String(request.seq)}` : "no trigger event"],
    }));
  }

  /** Live and needing-you counts of a flow, for its summary. */
  counts(flow: string): { liveRuns: number; needsYou: number } {
    const runs = this.#runs.filter(({ summary }) => summary.flow === flow && LIVE.has(summary.status ?? ""));
    return { liveRuns: runs.length, needsYou: runs.filter(({ summary }) => summary.status === "needs_you").length };
  }

  #publish(ids: string[]): void {
    this.#revision++;
    this.changed();
    queueMicrotask(() => this.daemon.emit({ case: "runs", value: { runs: ids } }));
  }

  #act(id: string, request: Record<string, unknown>): RunInit {
    const found = this.#runs.find((each) => each.summary.id === id);
    if (!found) throw new DaemonHttpError(404, new Uint8Array(), `No run ${id}.`);
    const run = found.summary;
    const action = String(request.action ?? "");
    const now = BigInt(Date.now());
    if (!LIVE.has(run.status ?? "")) throw new DaemonHttpError(409, new Uint8Array(), `Run ${id} has ended.`);
    if (action === "cancel") {
      Object.assign(run, { status: "cancelled", finishedMs: now, waitingOn: "", deadlineMs: undefined });
      Object.assign(run, { decision: undefined });
    } else if (action === "retry" || action === "skip") {
      if (run.status !== "uncertain") {
        throw new DaemonHttpError(409, new Uint8Array(), `Run ${id} has no uncertain call.`);
      }
      const last = found.detail.calls?.at(-1);
      if (last) Object.assign(last, { state: action === "skip" ? "skipped" : "finished", finishedMs: now });
      Object.assign(run, { status: "running", waitingOn: "" });
    } else if (action !== "reassign") {
      throw new DaemonHttpError(400, new Uint8Array(), `Unknown action ${action}.`);
    } else {
      found.detail.log = [...(found.detail.log ?? []), `fixes now go to ${String(request.agent ?? "")}`];
    }
    run.updatedMs = now;
    this.#publish([id]);
    return run;
  }

  #start(flow: string, inputsJson: string): RunInit {
    let inputs: Record<string, unknown> = {};
    try {
      inputs = JSON.parse(inputsJson) as Record<string, unknown>;
    } catch {
      throw new DaemonHttpError(400, new Uint8Array(), "The inputs are not a JSON object.");
    }
    const key = String(inputs.worktree ?? "");
    const live = this.#runs.find(
      ({ summary }) =>
        summary.flow === flow &&
        LIVE.has(summary.status ?? "") &&
        (summary.key === key || summary.subject?.label === key),
    );
    if (live) {
      throw new DaemonHttpError(
        409,
        new Uint8Array(),
        `Worktree ${key} already has a live run of ${flow}: ${String(live.summary.id)}.`,
      );
    }
    const id = `r-${this.#next++}`;
    const now = BigInt(Date.now());
    const label = key || "worktree";
    const summary: RunInit = {
      id,
      project: PROJECT,
      flow,
      status: "running",
      mode: "on",
      owner: "host",
      subject: worktree(key, label),
      key,
      startedMs: now,
      updatedMs: now,
      calls: 0,
      line: 8,
    };
    this.#runs.unshift({
      summary,
      detail: { calls: [], log: [], inputsJson, sourceHash: HASH, created: [] },
    });
    this.#publish([id]);
    return summary;
  }
}
