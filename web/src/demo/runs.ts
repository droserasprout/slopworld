//! Canned flow runs for the demo: one Deliver run of each status (a live one parked on the
//! Inbox's review decision, one uncertain), a timeline for each, the diagrams of the demo
//! flows, and the replies of Try and Start. Run actions, removals and starts apply in memory and
//! push `runs` like the daemon; a start whose key value has a live run is refused, naming it.
//!
//! Run r-13 is the Deliver scene's (`scenes.ts`): `DeliverScript` moves it through rebase,
//! checks and the AI review to your decision, and on from the answer (`flows.ts` routes it).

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
/** The Deliver source every canned run follows. */
export const HASH = "5e1f0c7d9a2b4c6e8f1a3b5c7d9e0f2a4b6c8d0e1f3a5b7c9d1e3f5a7b9c1d3e";

/** The decision on r-11's interrupted call (`flows.ts`). */
export const INTERRUPTED = "d-6";

/** Lines of the Deliver template (`flows.ts` DELIVER) that runs stop at. */
export const LINE = {
  fix: 27,
  ask: 44,
  deploy: 52,
  rebase: 59,
  checks: 66,
  spawn: 71,
  prompt: 75,
  toReview: 84,
  vmStatus: 32,
  land: 91,
  back: 96,
  gaveUp: 99,
} as const;

/** The choices Deliver's `ask.host` offers. */
export const DELIVER_CHOICES = [
  { key: "land", label: "Land", comment: "none" },
  { key: "changes", label: "Request changes", comment: "required" },
  { key: "deploy", label: "Deploy to demo VM", comment: "none" },
];

const at = (minutes: number) => BigInt(Math.round(Date.now() - minutes * 60_000));
const ahead = (minutes: number) => BigInt(Math.round(Date.now() + minutes * 60_000));

const worktree = (id: string, label: string): LinkInit => ({ kind: "worktree", id, label });

/** The Deliver template's diagram (`flows.ts` DELIVER), as `flows::diagram` draws it. */
export const DELIVER_DIAGRAM: DiagramInit = {
  nodes: [
    { id: "n0", kind: "function", label: "alert", line: 19, function: "alert" },
    { id: "n1", kind: "call", label: "card.update", line: 21, function: "alert" },
    { id: "n2", kind: "call", label: "notify.host", line: 22, function: "alert" },
    { id: "n3", kind: "return", label: "return why", line: 23, function: "alert" },
    { id: "n4", kind: "function", label: "fix", line: 25, function: "fix" },
    { id: "n5", kind: "wait", label: "task.send", line: 27, function: "fix" },
    { id: "n6", kind: "branch", label: "not t.ok", line: 28, function: "fix" },
    { id: "n7", kind: "call", label: "alert", line: 29, function: "fix" },
    { id: "n8", kind: "fail", label: "fail", line: 29, function: "fix" },
    { id: "n9", kind: "return", label: "return", line: 31, function: "fix" },
    { id: "n10", kind: "function", label: "vm", line: 31, function: "vm" },
    { id: "n11", kind: "call", label: "host.run", line: 32, function: "vm" },
    { id: "n12", kind: "branch", label: "not r.ok", line: 33, function: "vm" },
    { id: "n13", kind: "call", label: "alert", line: 34, function: "vm" },
    { id: "n14", kind: "fail", label: "fail", line: 34, function: "vm" },
    { id: "n15", kind: "return", label: "return r", line: 35, function: "vm" },
    { id: "n16", kind: "function", label: "review", line: 37, function: "review" },
    { id: "n17", kind: "loop", label: "for _ in range(20)", line: 43, function: "review" },
    { id: "n18", kind: "ask", label: "ask.host", line: 44, function: "review" },
    { id: "n19", kind: "branch", label: 'you.choice != "deploy"', line: 50, function: "review" },
    { id: "n20", kind: "return", label: "return you", line: 51, function: "review" },
    { id: "n21", kind: "call", label: "host.run", line: 52, function: "review" },
    { id: "n22", kind: "fail", label: "fail: no decision after 20 asks", line: 54, function: "review" },
    { id: "n23", kind: "function", label: "deliver", line: 56, function: "deliver" },
    { id: "n24", kind: "loop", label: "for _ in range(ROUNDS)", line: 58, function: "deliver" },
    { id: "n25", kind: "call", label: "wt.rebase", line: 59, function: "deliver" },
    { id: "n26", kind: "branch", label: "not rebase.ok", line: 60, function: "deliver" },
    { id: "n27", kind: "call", label: "fix", line: 61, function: "deliver" },
    { id: "n28", kind: "branch", label: "rebase.moved", line: 65, function: "deliver" },
    { id: "n29", kind: "call", label: "checks.run", line: 66, function: "deliver" },
    { id: "n30", kind: "branch", label: "not c.passed", line: 67, function: "deliver" },
    { id: "n31", kind: "call", label: "fix", line: 68, function: "deliver" },
    { id: "n32", kind: "call", label: "prompt", line: 75, function: "deliver" },
    { id: "n33", kind: "call", label: "worker.spawn", line: 71, function: "deliver" },
    { id: "n34", kind: "wait", label: "result", line: 71, function: "deliver" },
    { id: "n35", kind: "branch", label: 'verdict == "changes"', line: 80, function: "deliver" },
    { id: "n36", kind: "call", label: "fix", line: 81, function: "deliver" },
    { id: "n37", kind: "call", label: "card.update", line: 84, function: "deliver" },
    { id: "n38", kind: "call", label: "review", line: 85, function: "deliver" },
    { id: "n39", kind: "branch", label: 'you.choice == "land"', line: 86, function: "deliver" },
    { id: "n40", kind: "call", label: "vm", line: 88, function: "deliver" },
    {
      id: "n41",
      kind: "branch",
      label: 'demo_vm and vm(wt, ["status"], "5m").stdout.stri…',
      line: 88,
      function: "deliver",
    },
    { id: "n42", kind: "call", label: "vm", line: 89, function: "deliver" },
    { id: "n43", kind: "call", label: "wt.land", line: 91, function: "deliver" },
    { id: "n44", kind: "branch", label: "not landed.ok", line: 92, function: "deliver" },
    { id: "n45", kind: "call", label: "alert", line: 93, function: "deliver" },
    { id: "n46", kind: "fail", label: "fail", line: 93, function: "deliver" },
    { id: "n47", kind: "return", label: "return landed", line: 94, function: "deliver" },
    { id: "n48", kind: "call", label: "card.update", line: 96, function: "deliver" },
    { id: "n49", kind: "call", label: "fix", line: 97, function: "deliver" },
    { id: "n50", kind: "call", label: "alert", line: 99, function: "deliver" },
    { id: "n51", kind: "fail", label: "fail", line: 99, function: "deliver" },
    { id: "n52", kind: "start", label: "Deliver", line: 101, function: "" },
  ],
  edges: [
    { from: "n0", to: "n1" },
    { from: "n1", to: "n2" },
    { from: "n2", to: "n3" },
    { from: "n4", to: "n5" },
    { from: "n5", to: "n6" },
    { from: "n6", to: "n7", label: "yes" },
    { from: "n7", to: "n8" },
    { from: "n6", to: "n9", label: "no" },
    { from: "n10", to: "n11" },
    { from: "n11", to: "n12" },
    { from: "n12", to: "n13", label: "yes" },
    { from: "n13", to: "n14" },
    { from: "n12", to: "n15", label: "no" },
    { from: "n16", to: "n17" },
    { from: "n17", to: "n18", label: "next" },
    { from: "n18", to: "n19" },
    { from: "n19", to: "n20", label: "yes" },
    { from: "n19", to: "n21", label: "no" },
    { from: "n21", to: "n17", label: "repeat" },
    { from: "n17", to: "n22", label: "exit" },
    { from: "n23", to: "n24" },
    { from: "n24", to: "n25", label: "next" },
    { from: "n25", to: "n26" },
    { from: "n26", to: "n27", label: "yes" },
    { from: "n27", to: "n24", label: "repeat" },
    { from: "n26", to: "n28", label: "no" },
    { from: "n28", to: "n29", label: "yes" },
    { from: "n29", to: "n30" },
    { from: "n30", to: "n31", label: "yes" },
    { from: "n31", to: "n24", label: "repeat" },
    { from: "n30", to: "n32", label: "no" },
    { from: "n28", to: "n32", label: "no" },
    { from: "n32", to: "n33" },
    { from: "n33", to: "n34" },
    { from: "n34", to: "n35" },
    { from: "n35", to: "n36", label: "yes" },
    { from: "n36", to: "n24", label: "repeat" },
    { from: "n35", to: "n37", label: "no" },
    { from: "n37", to: "n38" },
    { from: "n38", to: "n39" },
    { from: "n39", to: "n40", label: "yes" },
    { from: "n40", to: "n41" },
    { from: "n41", to: "n42", label: "yes" },
    { from: "n42", to: "n43" },
    { from: "n41", to: "n43", label: "no" },
    { from: "n43", to: "n44" },
    { from: "n44", to: "n45", label: "yes" },
    { from: "n45", to: "n46" },
    { from: "n44", to: "n47", label: "no" },
    { from: "n39", to: "n48", label: "no" },
    { from: "n48", to: "n49" },
    { from: "n49", to: "n24", label: "repeat" },
    { from: "n24", to: "n50", label: "exit" },
    { from: "n50", to: "n51" },
    { from: "n52", to: "n23" },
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
    choices: DELIVER_CHOICES,
  });

/** The AI review and the move to Review that lead up to an ask. */
function reviewed(first: number, minutes: number, reviewer: string, card: LinkInit): CallInit[] {
  const agent = { kind: "agent", id: reviewer, label: reviewer };
  return [
    {
      idx: first,
      name: "prompt",
      argsJson: JSON.stringify({ name: "review-worktree", vars: { cards: card.label } }),
      state: "finished",
      outcomeJson: JSON.stringify(`Review the worktree for ${String(card.label)} ...`),
      line: LINE.prompt,
      startedMs: at(minutes),
      finishedMs: at(minutes),
    },
    {
      idx: first + 1,
      name: "worker.spawn",
      argsJson: JSON.stringify({ template: "claude-reviewer", one_shot: true }),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "Worker", agent: { name: reviewer }, task: { id: "t-200" } }),
      line: LINE.spawn,
      startedMs: at(minutes),
      finishedMs: at(minutes - 0.1),
      links: [agent],
    },
    {
      idx: first + 2,
      name: "worker.result",
      argsJson: JSON.stringify({ task: "t-200", timeout: "1h" }),
      state: "finished",
      outcomeJson: JSON.stringify({ verdict: "approve", notes: "Looks right." }),
      line: LINE.spawn,
      startedMs: at(minutes - 0.1),
      finishedMs: at(minutes - 3.6),
      links: [agent],
    },
    {
      idx: first + 3,
      name: "card.update",
      argsJson: JSON.stringify({ cards: [{ $ref: "card", key: card.label }], column: "review", assignee: "host" }),
      state: "finished",
      line: LINE.toReview,
      startedMs: at(minutes - 3.6),
      finishedMs: at(minutes - 3.6),
      links: [card],
    },
  ];
}

const PRESET_CARD: LinkInit = { kind: "card", id: "SW-42", label: "SW-42" };

/** A review round: rebase, the AI review, ask, and a fix after "changes". */
function round(first: number, minutes: number, subject: LinkInit, decision: string, task: string): CallInit[] {
  return [
    rebase(first, minutes, false, [subject]),
    ...reviewed(first + 1, minutes - 0.5, "review-1", PRESET_CARD),
    {
      idx: first + 5,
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
      idx: first + 6,
      name: "card.update",
      argsJson: JSON.stringify({
        cards: [{ $ref: "card", key: "SW-42" }],
        column: "in_progress",
        assignee: { $ref: "agent", name: "lead" },
      }),
      state: "finished",
      line: LINE.back,
      startedMs: at(minutes - 30),
      finishedMs: at(minutes - 30),
      links: [PRESET_CARD],
    },
    {
      idx: first + 7,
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
      calls: calls.length,
      sourceHash: HASH,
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
        rebase(8, 70, true, [preset]),
        {
          idx: 9,
          name: "checks.run",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, timeout: "2h" }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "CheckResult", passed: true, summary: "", head: "c27f5d3" }),
          line: LINE.checks,
          startedMs: at(69),
          finishedMs: at(60),
          links: [preset],
        },
        ...reviewed(10, 60, "preset-review", PRESET_CARD),
        {
          idx: 14,
          name: "ask.host",
          argsJson: askArgs("preset-path-check", "approve, no notes."),
          state: "started",
          line: LINE.ask,
          startedMs: at(12),
          links: [{ kind: "decision", id: "d-7", label: "review" }, PRESET_CARD, preset],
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
        waitingOn: "your decision on an uncertain call",
        decision: INTERRUPTED,
        startedMs: at(300),
        updatedMs: at(240),
        line: LINE.checks,
      },
      [
        rebase(0, 300, true, [worktree("w-zones", "zone-picker")]),
        {
          idx: 1,
          name: "checks.run",
          argsJson: JSON.stringify({ worktree: "w-zones", timeout: "2h" }),
          state: "started",
          line: LINE.checks,
          startedMs: at(240),
          links: [worktree("w-zones", "zone-picker")],
        },
      ],
      { log: ["the daemon restarted while checks.run ran"] },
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

/** What a passing test of Deliver scripted. */
export const TEST_CALLS: CallInit[] = [
  { idx: 0, name: "worktree.rebase", state: "finished", line: LINE.rebase, argsJson: '{"onto":"main"}' },
  { idx: 1, name: "checks.run", state: "finished", line: LINE.checks, outcomeJson: '{"passed":true}' },
  {
    idx: 2,
    name: "worker.result",
    state: "finished",
    line: LINE.spawn,
    outcomeJson: '{"verdict":"approve","notes":"Looks right."}',
  },
  {
    idx: 3,
    name: "ask.host",
    state: "finished",
    line: LINE.ask,
    argsJson: askArgs("sandbox-docs", "Looks right."),
    outcomeJson: '{"choice":"land"}',
  },
  { idx: 4, name: "worktree.land", state: "finished", line: LINE.land },
];

/** Runs a list holds and a removal names at most, as the daemon has it. */
const LIST_LIMIT = 500;

const LIVE = new Set(["running", "waiting", "needs_you", "uncertain"]);
/** Live runs that wait on you. */
const PARKED = new Set(["needs_you", "uncertain"]);

/** Where a step leaves its run. */
interface StepStatus {
  status: string;
  waitingOn?: string;
  deadlineMs?: bigint;
  decision?: string;
  line: number;
}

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
        )
        .slice(0, LIST_LIMIT);
      return { runs, revision };
    });
    daemon.on("flowRun", ({ params }) => {
      const found = this.#runs.find((each) => each.summary.id === params.id);
      if (!found) throw new DaemonHttpError(404, new Uint8Array(), `No run \`${String(params.id)}\`.`);
      return { run: found.summary, ...found.detail };
    });
    daemon.change("flowRun", ({ params, request }) => this.act(String(params.id), request));
    daemon.change("flowRunsRemove", ({ request }) => this.#remove((request.ids as string[] | undefined) ?? []));
    daemon.change("flowStart", ({ params, request }) =>
      this.#start(String(params.name), String(request.inputsJson ?? "{}")),
    );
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
    return { liveRuns: runs.length, needsYou: runs.filter(({ summary }) => PARKED.has(summary.status ?? "")).length };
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

  /** Move the scene's run on; see `step`. */
  scriptedStep(outcome: unknown, next: StepCall[], status: StepStatus): boolean {
    return this.step(SCRIPTED, outcome, next, status);
  }

  /** Finish a live run's open call with `outcome`, then record `next` calls (the last one
   * started unless `done`), and set the run's status and wait. */
  step(id: string, outcome: unknown, next: StepCall[], status: StepStatus): boolean {
    const found = this.#runs.find(({ summary }) => summary.id === id && LIVE.has(summary.status ?? ""));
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
    this.#publish([id]);
    return true;
  }

  #publish(ids: string[]): void {
    this.#revision++;
    this.changed();
    queueMicrotask(() => this.daemon.emit({ case: "runs", value: { runs: ids } }));
  }

  act(id: string, request: Record<string, unknown>): RunInit {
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
      if (action === "skip" && last) Object.assign(last, { state: "skipped", finishedMs: now });
      else if (last) Object.assign(last, { startedMs: now });
      Object.assign(run, { status: "running", waitingOn: "", decision: undefined });
    } else if (action !== "reassign") {
      throw new DaemonHttpError(400, new Uint8Array(), `Unknown action ${action}.`);
    } else {
      found.detail.log = [...(found.detail.log ?? []), `fixes now go to ${String(request.agent ?? "")}`];
    }
    run.updatedMs = now;
    this.#publish([id]);
    return run;
  }

  /** Remove ended runs; a live one, and one whose live parent may read its result, is kept. */
  #remove(ids: readonly string[]): { removed: string[]; kept: { id: string; reason: string }[] } {
    if (!ids.length) throw new DaemonHttpError(400, new Uint8Array(), "Name the runs to remove.");
    if (ids.length > LIST_LIMIT)
      throw new DaemonHttpError(400, new Uint8Array(), `At most ${LIST_LIMIT} runs are removed at once.`);
    const removed: string[] = [];
    const detached: string[] = [];
    const kept: { id: string; reason: string }[] = [];
    const live = (id: string | undefined) =>
      this.#runs.some(({ summary }) => summary.id === id && LIVE.has(summary.status ?? ""));
    for (const id of new Set(ids)) {
      const found = this.#runs.find(({ summary }) => summary.id === id);
      if (!found) continue;
      const { parent } = found.summary;
      if (live(id)) kept.push({ id, reason: "is still running" });
      else if (parent && live(parent))
        kept.push({ id, reason: `is still needed: run ${parent} may still read its result` });
      else {
        this.#runs = this.#runs.filter((each) => each !== found);
        for (const { summary } of this.#runs) {
          if (summary.parent !== id) continue;
          summary.parent = undefined;
          detached.push(String(summary.id));
        }
        removed.push(id);
      }
    }
    if (removed.length) this.#publish([...removed, ...detached]);
    return { removed, kept };
  }

  /** Whether run `id` of `flow` is still here, and so the version it follows. */
  pins(id: string, flow: string): boolean {
    return this.#runs.some(({ summary }) => summary.id === id && summary.flow === flow);
  }

  /** A live run of `flow`, which keeps the flow from being deleted. */
  liveRun(flow: string): string | undefined {
    return this.#runs.find(({ summary }) => summary.flow === flow && LIVE.has(summary.status ?? ""))?.summary.id;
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
      subject: worktree(key, label),
      key,
      startedMs: now,
      updatedMs: now,
      calls: 0,
      line: LINE.rebase,
      sourceHash: HASH,
    };
    this.#runs.unshift({
      summary,
      detail: { calls: [], log: [], inputsJson, sourceHash: HASH, created: [] },
    });
    this.#publish([id]);
    return summary;
  }
}
