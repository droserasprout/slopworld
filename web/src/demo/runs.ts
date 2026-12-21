//! Canned flow runs for the demo: one Deliver run of each status (a live one parked on the
//! Inbox's review decision, one uncertain), a timeline for each, the diagrams of the demo
//! flows, and the replies of Test, Try and Start. Run actions and starts apply in memory and
//! push `runs` like the daemon; a start whose key value has a live run is refused, naming it.
//!
//! Run r-13 is the Deliver scene's (`scenes.ts`): `DeliverScript` moves it through rebase,
//! checks and the AI review to your decision, and on from the answer (`flows.ts` routes it).

import type { MessageInitShape } from "@bufbuild/protobuf";
import DELIVER_TEST from "../../../slopd/src/flows/templates/deliver_test.star?raw";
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

/** Lines of the Deliver template (`flows.ts` DELIVER) that runs stop at. */
export const LINE = {
  fix: 16,
  ask: 21,
  deploy: 33,
  rebase: 39,
  checks: 46,
  spawn: 51,
  prompt: 55,
  toReview: 64,
  vmStatus: 67,
  land: 69,
  back: 71,
  gaveUp: 75,
} as const;

/** The choices Deliver's `ask.host` offers. */
export const DELIVER_CHOICES = [
  { key: "deploy", label: "Deploy to demo VM", comment: "none" },
  { key: "changes", label: "Request changes", comment: "required" },
  { key: "land", label: "Land", comment: "none" },
];

const at = (minutes: number) => BigInt(Math.round(Date.now() - minutes * 60_000));
const ahead = (minutes: number) => BigInt(Math.round(Date.now() + minutes * 60_000));

const worktree = (id: string, label: string): LinkInit => ({ kind: "worktree", id, label });

/** The Deliver template's diagram (`flows.ts` DELIVER), as `flows::diagram` draws it. */
export const DELIVER_DIAGRAM: DiagramInit = {
  nodes: [
    { id: "n0", kind: "function", label: "fix", line: 14, function: "fix" },
    { id: "n1", kind: "wait", label: "task.send", line: 16, function: "fix" },
    { id: "n2", kind: "return", label: "return", line: 18, function: "fix" },
    { id: "n3", kind: "function", label: "review", line: 18, function: "review" },
    { id: "n4", kind: "loop", label: "for _ in range(20)", line: 20, function: "review" },
    { id: "n5", kind: "ask", label: "ask.host", line: 21, function: "review" },
    { id: "n6", kind: "branch", label: 'you.choice != "deploy"', line: 31, function: "review" },
    { id: "n7", kind: "return", label: "return you", line: 32, function: "review" },
    { id: "n8", kind: "call", label: "host.run", line: 33, function: "review" },
    { id: "n9", kind: "fail", label: "fail: no decision after 20 asks", line: 34, function: "review" },
    { id: "n10", kind: "function", label: "deliver", line: 36, function: "deliver" },
    { id: "n11", kind: "loop", label: "for _ in range(ROUNDS)", line: 38, function: "deliver" },
    { id: "n12", kind: "call", label: "wt.rebase", line: 39, function: "deliver" },
    { id: "n13", kind: "branch", label: "not rebase.ok", line: 40, function: "deliver" },
    { id: "n14", kind: "call", label: "fix", line: 41, function: "deliver" },
    { id: "n15", kind: "branch", label: "rebase.moved", line: 45, function: "deliver" },
    { id: "n16", kind: "call", label: "checks.run", line: 46, function: "deliver" },
    { id: "n17", kind: "branch", label: "not c.passed", line: 47, function: "deliver" },
    { id: "n18", kind: "call", label: "fix", line: 48, function: "deliver" },
    { id: "n19", kind: "call", label: "prompt", line: 55, function: "deliver" },
    { id: "n20", kind: "call", label: "worker.spawn", line: 51, function: "deliver" },
    { id: "n21", kind: "wait", label: "result", line: 51, function: "deliver" },
    { id: "n22", kind: "branch", label: 'verdict == "changes"', line: 60, function: "deliver" },
    { id: "n23", kind: "call", label: "fix", line: 61, function: "deliver" },
    { id: "n24", kind: "call", label: "card.update", line: 64, function: "deliver" },
    { id: "n25", kind: "call", label: "review", line: 65, function: "deliver" },
    { id: "n26", kind: "branch", label: 'you.choice == "land"', line: 66, function: "deliver" },
    { id: "n27", kind: "call", label: "host.run", line: 67, function: "deliver" },
    {
      id: "n28",
      kind: "branch",
      label: 'wt.name in host.run("vm-live", ["status"], timeo…',
      line: 67,
      function: "deliver",
    },
    { id: "n29", kind: "call", label: "host.run", line: 68, function: "deliver" },
    { id: "n30", kind: "call", label: "wt.land", line: 69, function: "deliver" },
    { id: "n31", kind: "return", label: "return wt.land()", line: 69, function: "deliver" },
    { id: "n32", kind: "call", label: "card.update", line: 71, function: "deliver" },
    { id: "n33", kind: "call", label: "fix", line: 72, function: "deliver" },
    { id: "n34", kind: "call", label: "card.update", line: 74, function: "deliver" },
    { id: "n35", kind: "fail", label: "fail", line: 75, function: "deliver" },
    { id: "n36", kind: "start", label: "Deliver", line: 77, function: "" },
  ],
  edges: [
    { from: "n0", to: "n1" },
    { from: "n1", to: "n2" },
    { from: "n3", to: "n4" },
    { from: "n4", to: "n5", label: "next" },
    { from: "n5", to: "n6" },
    { from: "n6", to: "n7", label: "yes" },
    { from: "n6", to: "n8", label: "no" },
    { from: "n8", to: "n4", label: "repeat" },
    { from: "n4", to: "n9", label: "exit" },
    { from: "n10", to: "n11" },
    { from: "n11", to: "n12", label: "next" },
    { from: "n12", to: "n13" },
    { from: "n13", to: "n14", label: "yes" },
    { from: "n14", to: "n11", label: "repeat" },
    { from: "n13", to: "n15", label: "no" },
    { from: "n15", to: "n16", label: "yes" },
    { from: "n16", to: "n17" },
    { from: "n17", to: "n18", label: "yes" },
    { from: "n18", to: "n11", label: "repeat" },
    { from: "n17", to: "n19", label: "no" },
    { from: "n15", to: "n19", label: "no" },
    { from: "n19", to: "n20" },
    { from: "n20", to: "n21" },
    { from: "n21", to: "n22" },
    { from: "n22", to: "n23", label: "yes" },
    { from: "n23", to: "n11", label: "repeat" },
    { from: "n22", to: "n24", label: "no" },
    { from: "n24", to: "n25" },
    { from: "n25", to: "n26" },
    { from: "n26", to: "n27", label: "yes" },
    { from: "n27", to: "n28" },
    { from: "n28", to: "n29", label: "yes" },
    { from: "n29", to: "n30" },
    { from: "n28", to: "n30", label: "no" },
    { from: "n30", to: "n31" },
    { from: "n26", to: "n32", label: "no" },
    { from: "n32", to: "n33" },
    { from: "n33", to: "n11", label: "repeat" },
    { from: "n11", to: "n34", label: "exit" },
    { from: "n34", to: "n35" },
    { from: "n36", to: "n10" },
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
  line: LINE.rebase,
  startedMs: at(minutes),
  finishedMs: at(minutes - 0.2),
  links,
});

const askArgs = (subject: string, notes: string) =>
  JSON.stringify({
    about: { $ref: "worktree" },
    title: `Deliver ${subject}`,
    text: `${subject}\n\nAI review: ${notes}`,
    choices: DELIVER_CHOICES.map(({ key }) => key),
  });

/** A review round: rebase, the AI review, ask, and a fix after "changes". */
function round(first: number, minutes: number, subject: LinkInit, decision: string, task: string): CallInit[] {
  return [
    rebase(first, minutes, false, [subject]),
    {
      idx: first + 1,
      name: "worker.result",
      argsJson: JSON.stringify({ worker: { $ref: "worker" }, timeout: "1h" }),
      state: "finished",
      outcomeJson: JSON.stringify({ verdict: "approve", notes: "Looks right." }),
      line: LINE.spawn,
      startedMs: at(minutes - 0.5),
      finishedMs: at(minutes - 4),
      links: [{ kind: "agent", id: "review-2", label: "review-2" }],
    },
    {
      idx: first + 2,
      name: "ask.host",
      argsJson: askArgs(String(subject.label), "Looks right."),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "Answer", choice: "changes", comment: "Cover the hidden-path case." }),
      line: LINE.ask,
      startedMs: at(minutes - 5),
      finishedMs: at(minutes - 30),
      links: [{ kind: "decision", id: decision, label: "review" }, subject],
    },
    {
      idx: first + 3,
      name: "task.send",
      argsJson: JSON.stringify({
        to: { $ref: "agent" },
        text: "Changes requested:\nCover the hidden-path case.",
        wait: true,
      }),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "Task", id: task, status: "done" }),
      line: LINE.fix,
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

/** The Deliver scene's run, on the sandbox-docs worktree for SW-43. */
export const SCRIPTED = "r-13";
export const DOCS = worktree("w-docs", "sandbox-docs");
export const DOCS_CARD: LinkInit = { kind: "card", id: "c-SW-43", label: "SW-43" };

function run(summary: RunInit, calls: CallInit[], extra: Partial<Omit<DetailInit, "run">> = {}): CannedRun {
  return {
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
  };
}

/** r-13 as the Deliver scene starts it: rebasing sandbox-docs. */
function scriptedRun(): CannedRun {
  return run(
    {
      id: SCRIPTED,
      status: "running",
      subject: DOCS,
      key: "w-docs",
      startedMs: at(0.1),
      updatedMs: at(0),
      line: LINE.rebase,
    },
    [
      {
        idx: 0,
        name: "worktree.rebase",
        argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
        state: "started",
        line: LINE.rebase,
        startedMs: at(0),
        links: [DOCS],
      },
    ],
    { inputsJson: JSON.stringify({ worktree: "sandbox-docs", agent: "docs" }) },
  );
}

function cannedRuns(): CannedRun[] {
  const preset = worktree(PRESET, "preset-path-check");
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
        line: LINE.ask,
      },
      [
        ...round(0, 190, preset, "d-5", "t-201"),
        rebase(4, 70, true, [preset]),
        {
          idx: 5,
          name: "checks.run",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, timeout: "2h" }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "CheckResult", passed: true, summary: "", head: "c27f5d3" }),
          line: LINE.checks,
          startedMs: at(69),
          finishedMs: at(60),
          links: [preset],
        },
        {
          idx: 6,
          name: "ask.host",
          argsJson: askArgs("preset-path-check", "approve, no notes."),
          state: "started",
          line: LINE.ask,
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
    scriptedRun(),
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
        line: LINE.fix,
      },
      [
        {
          idx: 0,
          name: "worktree.rebase",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "RebaseResult", ok: false, moved: false, error: "conflict" }),
          line: LINE.rebase,
          startedMs: at(75),
          finishedMs: at(74.8),
          links: [worktree("w-quota", "disk-quota")],
        },
        {
          idx: 1,
          name: "task.send",
          argsJson: JSON.stringify({ to: { $ref: "agent" }, text: "disk-quota: rebase on main conflicts", wait: true }),
          state: "started",
          line: LINE.fix,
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
        subject: worktree("w-zones", "zone-picker"),
        key: "w-zones",
        waitingOn: "your decision on an interrupted call",
        startedMs: at(300),
        updatedMs: at(240),
        line: LINE.rebase,
      },
      [
        rebase(0, 300, false, [worktree("w-zones", "zone-picker")]),
        {
          idx: 1,
          name: "worktree.rebase",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          state: "started",
          line: LINE.rebase,
          startedMs: at(240),
          links: [worktree("w-zones", "zone-picker")],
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
        line: LINE.land,
      },
      [
        rebase(0, 60 * 26, false, [worktree("w-resume", "resume-conversation")]),
        {
          idx: 1,
          name: "worktree.land",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" } }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "LandResult", ok: true, head: "b81c0de" }),
          line: LINE.land,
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
        line: LINE.gaveUp,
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
        line: LINE.rebase,
      },
      [rebase(0, 60 * 72, false, [preset])],
    ),
  ];
}

const LIVE = new Set(["running", "waiting", "needs_you", "uncertain"]);

type StepCall = Omit<Extract<CallInit, { $typeName?: undefined }>, "idx" | "startedMs">;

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
    // Every test of the template passes; the first shows the calls it scripted.
    daemon.change("flowTest", () => ({
      tests: [...DELIVER_TEST.matchAll(/^def (test_\w+)/gm)].map((match, index) => ({
        name: match[1],
        passed: true,
        line: DELIVER_TEST.slice(0, match.index).split("\n").length,
        calls:
          index === 0
            ? [
                { idx: 0, name: "worktree.rebase", state: "planned", line: LINE.rebase, argsJson: '{"onto":"main"}' },
                { idx: 1, name: "checks.run", state: "planned", line: LINE.checks, outcomeJson: '{"passed":true}' },
                {
                  idx: 2,
                  name: "worker.result",
                  state: "planned",
                  line: LINE.spawn,
                  outcomeJson: '{"verdict":"approve"}',
                },
                { idx: 3, name: "ask.host", state: "planned", line: LINE.ask, outcomeJson: '{"choice":"land"}' },
                { idx: 4, name: "worktree.land", state: "planned", line: LINE.land },
              ]
            : [],
      })),
    }));
    daemon.change("flowDryRun", ({ request }) => ({
      outcome: "waiting",
      calls: [
        {
          idx: 0,
          name: "worktree.rebase",
          state: "planned",
          line: LINE.rebase,
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, onto: "main" }),
          outcomeJson: JSON.stringify({ $type: "RebaseResult", ok: true, moved: false }),
        },
        {
          idx: 1,
          name: "worker.spawn",
          state: "planned",
          line: LINE.spawn,
          argsJson: JSON.stringify({ template: "claude-reviewer", one_shot: true }),
        },
        {
          idx: 2,
          name: "ask.host",
          state: "planned",
          line: LINE.ask,
          argsJson: JSON.stringify({ about: { $ref: "worktree" }, choices: DELIVER_CHOICES.map(({ key }) => key) }),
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

  /** The scene's run, put back as it starts: rebasing. A run a visitor started stays. */
  restartScripted(): void {
    const index = this.#runs.findIndex(({ summary }) => summary.id === SCRIPTED);
    const fresh = scriptedRun();
    if (index < 0) this.#runs.splice(1, 0, fresh);
    else this.#runs[index] = fresh;
    this.#publish([SCRIPTED]);
  }

  /** The scene's run, or undefined once a visitor cancelled it. */
  scripted(): CannedRun | undefined {
    return this.#runs.find(({ summary }) => summary.id === SCRIPTED && LIVE.has(summary.status ?? ""));
  }

  /** Finish the scripted run's open call with `outcome`, then record `next` calls (the last
   * one started unless `done`), and set the run's status and wait. */
  scriptedStep(
    outcome: unknown,
    next: StepCall[],
    status: { status: string; waitingOn?: string; deadlineMs?: bigint; decision?: string; line: number },
  ): boolean {
    const found = this.scripted();
    if (!found) return false;
    const calls: CallInit[] = found.detail.calls ?? [];
    found.detail.calls = calls;
    const now = BigInt(Date.now());
    const open = calls.at(-1);
    if (open?.state === "started")
      Object.assign(open, { state: "finished", finishedMs: now, outcomeJson: JSON.stringify(outcome) });
    for (const call of next) calls.push({ ...call, idx: calls.length, startedMs: now });
    Object.assign(found.summary, {
      waitingOn: "",
      deadlineMs: undefined,
      decision: undefined,
      ...status,
      calls: calls.length,
      updatedMs: now,
      finishedMs: status.status === "done" ? now : undefined,
    });
    this.#publish([SCRIPTED]);
    return true;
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
      throw new DaemonHttpError(409, new Uint8Array(), `live run ${String(live.summary.id)} holds key ${key}`);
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
      line: LINE.rebase,
    };
    this.#runs.unshift({
      summary,
      detail: { calls: [], log: [], inputsJson, sourceHash: HASH, created: [] },
    });
    this.#publish([id]);
    return summary;
  }
}
