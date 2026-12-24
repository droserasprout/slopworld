//! Canned Flows and Inbox for the demo: two flows of the demo project with their diagrams (the
//! first is the daemon's Deliver template itself), a check that flags lines marked `TODO`,
//! decisions to answer, and runs (`runs.ts`). Answers and flow deletions apply in memory and
//! push Inbox and Flows updates respectively. The demo refuses flow saves and settings changes.
//! `DeliverScript` is the Deliver scene's run: the scene moves it to your decision, and the
//! answer, the scene's or a visitor's, moves it on.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import DELIVER from "../../../slopd/src/flows/templates/deliver.star?raw";
import DELIVER_TEST from "../../../slopd/src/flows/templates/deliver_test.star?raw";
import {
  type Decision,
  DecisionAnswerSchema,
  DecisionSchema,
  type FlowDiagnosticSchema,
  type FlowSummarySchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import type { DemoDaemon } from "./daemon";
import {
  DELIVER_CHOICES,
  DELIVER_DIAGRAM,
  DemoRuns,
  DOCS,
  DOCS_CARD,
  HASH,
  INTERRUPTED,
  LINE,
  SCRIPTED,
  TEST_CALLS,
  TIDY_DIAGRAM,
} from "./runs";

type DecisionInit = MessageInitShape<typeof DecisionSchema>;
type SummaryInit = MessageInitShape<typeof FlowSummarySchema>;
type DiagnosticInit = MessageInitShape<typeof FlowDiagnosticSchema>;

const PROJECT = "p-slopworld";
const at = (minutes: number) => BigInt(Math.round(Date.now() - minutes * 60_000));
const ahead = (minutes: number) => BigInt(Math.round(Date.now() + minutes * 60_000));

const TIDY = `def tidy(event):
    # TODO: skip worktrees with a live run
    for wt in worktree.list(landed=True):
        wt.remove()

flow(
    name="Tidy landed worktrees",
    on=schedule(every="1h"),
    main=tidy,
)
`;

const flows: { summary: SummaryInit; text: string; testText: string; diagram: typeof DELIVER_DIAGRAM }[] = [
  {
    summary: {
      project: PROJECT,
      name: "deliver",
      title: "Deliver",
      mode: "on",
      approval: "not_required",
      description: "Rebase, check, AI review, then your decision: deploy, request changes or land.",
      triggers: [{ type: "start", summary: "start()" }],
      inputs: [
        { name: "worktree", kind: "worktree" },
        { name: "agent", kind: "agent", defaultJson: '"attached"' },
        {
          name: "demo_vm",
          kind: "bool",
          description: "Offer Deploy to the demo VM (needs vm-live)",
          defaultJson: "true",
        },
      ],
      key: "worktree",
      valid: true,
      hash: HASH,
    },
    text: DELIVER,
    testText: DELIVER_TEST,
    diagram: DELIVER_DIAGRAM,
  },
  {
    summary: {
      project: PROJECT,
      name: "tidy",
      title: "Tidy landed worktrees",
      mode: "off",
      approval: "pending",
      description: "Hourly: remove worktrees that landed.",
      triggers: [{ type: "schedule", summary: 'schedule(every="1h")' }],
      valid: true,
      hash: "9a27d4",
    },
    text: TIDY,
    testText: "",
    diagram: TIDY_DIAGRAM,
  },
];

/** A `TODO` line is a warning, as a lint would report it; nothing else is checked here. */
function check(name: string, text: string, testText: string): DiagnosticInit[] {
  const marked = (body: string, path: string) =>
    body.split("\n").flatMap((line, index) => {
      const column = line.indexOf("TODO");
      return column < 0
        ? []
        : [
            {
              severity: "warning",
              stage: "lint",
              message: "Unfinished: this line says TODO",
              line: index + 1,
              column: column + 1,
              endLine: index + 1,
              endColumn: column + 5,
              code: "todo",
              path,
            },
          ];
    });
  return [...marked(text, `${name}.star`), ...marked(testText, `${name}_test.star`)];
}

function decisions(): DecisionInit[] {
  return [
    {
      id: "d-7",
      project: PROJECT,
      asker: "flow:deliver#r-12",
      run: "r-12",
      title: "preset-path-check is ready for review",
      body: "**SW-42** Fix the preset path check.\n\nChecks passed on `c27f5d3`. AI review: approve, no notes.",
      about: [
        { kind: "worktree", id: "preset-path-check", label: "preset-path-check" },
        { kind: "card", id: "SW-42", label: "SW-42" },
        { kind: "run", id: "r-12", label: "deliver #12" },
      ],
      choices: DELIVER_CHOICES,
      deadlineMs: BigInt(Date.now() + 6 * 3_600_000),
      defaultChoice: "changes",
      state: "open",
      createdMs: at(12),
      earlier: [
        {
          id: "d-5",
          project: PROJECT,
          title: "preset-path-check is ready for review",
          choices: DELIVER_CHOICES,
          state: "answered",
          answer: { choice: "changes", comment: "Cover the hidden-path case.", by: "host", atMs: at(95) },
          createdMs: at(130),
        },
      ],
    },
    {
      id: INTERRUPTED,
      project: PROJECT,
      asker: "flow:deliver#r-11",
      run: "r-11",
      title: "checks.run may or may not have happened",
      body: "Run `r-11` of flow `deliver` stopped while `checks.run` was running, so its effect may or may not have happened.\n\n- **Retry** runs it again.\n- **Skip** goes on as if it failed.\n- **Cancel** ends the run.",
      about: [{ kind: "worktree", id: "w-zones", label: "zone-picker" }],
      choices: [
        { key: "retry", label: "Retry the call", comment: "none" },
        { key: "skip", label: "Skip it", comment: "none" },
        { key: "cancel", label: "Cancel the run", comment: "none" },
      ],
      state: "open",
      createdMs: at(240),
    },
    {
      id: "d-8",
      project: PROJECT,
      asker: "docs",
      title: "Which DNS resolver should the proxy forward to by default?",
      body: "The sandbox has none of its own. Options I see: the host's resolver, or a fixed public one.",
      comment: "required",
      state: "open",
      createdMs: at(3),
    },
  ];
}

const NOTES = "Clear and accurate. The preset table could link each preset to its section.";

/** The canned run that waits for your review (`runs.ts`). */
const REVIEWED = "r-12";

/** The Deliver scene's run (r-13 on sandbox-docs) between the scene's steps and your answer. */
export class DeliverScript {
  /** Asks so far, over every loop: each gets an id of its own, as the client keeps answered ones. */
  #asks = 0;
  #open = "";

  constructor(readonly flows: DemoFlows) {}

  /** The id of the run's latest decision in the Inbox. */
  get decision(): string {
    return this.#open;
  }

  /** Back to rebasing, with no decision of its own in the Inbox. */
  restart(): void {
    this.flows.restore();
    this.flows.withdraw(SCRIPTED);
    this.flows.runs.restartScripted();
  }

  /** The rebase moved the branch: the checks run on the new head. */
  checks(): void {
    this.flows.runs.scriptedStep(
      { $type: "RebaseResult", ok: true, moved: true, error: "", head: "8c1d2e4" },
      [
        {
          name: "checks.run",
          argsJson: JSON.stringify({ worktree: { $ref: "worktree" }, timeout: "2h" }),
          state: "started",
          line: LINE.checks,
          links: [DOCS],
        },
      ],
      { status: "waiting", waitingOn: "checks on 8c1d2e4", deadlineMs: ahead(120), line: LINE.checks },
    );
  }

  /** The checks passed: a one-shot reviewer gets the worktree and a typed result to fill. */
  review(): void {
    const now = BigInt(Date.now());
    this.flows.runs.scriptedStep(
      { $type: "CheckResult", passed: true, summary: "", head: "8c1d2e4" },
      [
        {
          name: "prompt",
          argsJson: JSON.stringify({ name: "review-worktree", vars: { cards: "SW-43" } }),
          state: "finished",
          outcomeJson: JSON.stringify("Review the worktree for SW-43 ..."),
          line: LINE.prompt,
          finishedMs: now,
        },
        {
          name: "worker.spawn",
          argsJson: JSON.stringify({ template: "claude-reviewer", worktree: "w-docs", one_shot: true }),
          state: "finished",
          outcomeJson: JSON.stringify({ $type: "Worker", agent: { name: "review-3" }, task: { id: "t-210" } }),
          line: LINE.spawn,
          finishedMs: now,
          links: [
            { kind: "agent", id: "review-3", label: "review-3" },
            { kind: "task", id: "t-210", label: "t-210" },
          ],
        },
        {
          name: "worker.result",
          argsJson: JSON.stringify({ worker: { $ref: "worker" }, timeout: "1h" }),
          state: "started",
          line: LINE.spawn,
          links: [{ kind: "task", id: "t-210", label: "t-210" }],
        },
      ],
      { status: "waiting", waitingOn: "task t-210 finished", deadlineMs: ahead(60), line: LINE.spawn },
    );
  }

  /** The review approves: the card goes to Review and the run asks you. */
  ask(): void {
    const now = BigInt(Date.now());
    const moved = this.flows.runs.scriptedStep(
      { verdict: "approve", notes: NOTES },
      [
        {
          name: "card.update",
          argsJson: JSON.stringify({ cards: ["SW-43"], column: "review", assignee: "host" }),
          state: "finished",
          line: LINE.toReview,
          finishedMs: now,
          links: [DOCS_CARD],
        },
        this.#asking(),
      ],
      this.#waiting(),
    );
    if (moved) this.#raise([]);
  }

  /** Your answer, from the Inbox or the run page: land, request changes, or deploy and ask again. */
  answered(id: string, choice: string, comment: string): void {
    const now = BigInt(Date.now());
    const answer = { $type: "Answer", decision: id, choice, comment, by: "host", expired: false };
    if (choice === "land") {
      this.flows.runs.scriptedStep(
        answer,
        [
          {
            name: "host.run",
            argsJson: JSON.stringify({ command: "vm-live", args: ["status"] }),
            state: "finished",
            outcomeJson: JSON.stringify({ $type: "CommandResult", ok: true, code: 0, stdout: "main\n" }),
            line: LINE.vmStatus,
            finishedMs: now,
          },
          {
            name: "worktree.land",
            argsJson: JSON.stringify({ worktree: { $ref: "worktree" } }),
            state: "finished",
            outcomeJson: JSON.stringify({ $type: "LandResult", ok: true, head: "8c1d2e4" }),
            line: LINE.land,
            finishedMs: now,
            links: [DOCS],
          },
        ],
        { status: "done", line: LINE.land },
      );
    } else if (choice === "deploy") {
      const moved = this.flows.runs.scriptedStep(
        answer,
        [
          {
            name: "host.run",
            argsJson: JSON.stringify({ command: "vm-live", args: ["sandbox-docs"] }),
            state: "finished",
            outcomeJson: JSON.stringify({ $type: "CommandResult", ok: true, code: 0, stdout: "deployed" }),
            line: LINE.deploy,
            finishedMs: now,
          },
          this.#asking(),
        ],
        this.#waiting(),
      );
      if (moved) this.#raise([{ id, choice, atMs: now }]);
    } else {
      this.flows.runs.scriptedStep(
        answer,
        [
          {
            name: "card.update",
            argsJson: JSON.stringify({ cards: ["SW-43"], column: "in_progress", assignee: { $ref: "agent" } }),
            state: "finished",
            line: LINE.back,
            finishedMs: now,
            links: [DOCS_CARD],
          },
          {
            name: "task.send",
            argsJson: JSON.stringify({ to: { $ref: "agent" }, text: `Changes requested:\n${comment}`, wait: true }),
            state: "started",
            line: LINE.fix,
            links: [
              { kind: "task", id: "t-211", label: "t-211" },
              { kind: "agent", id: "docs", label: "docs" },
            ],
          },
        ],
        { status: "waiting", waitingOn: "task t-211 finished", deadlineMs: ahead(8 * 60), line: LINE.fix },
      );
    }
  }

  #id(): string {
    return `d-9${this.#asks ? `-${this.#asks}` : ""}`;
  }

  #asking() {
    return {
      name: "ask.host",
      argsJson: JSON.stringify({
        about: { $ref: "worktree" },
        title: "Deliver sandbox-docs",
        choices: DELIVER_CHOICES,
      }),
      state: "started",
      line: LINE.ask,
      links: [{ kind: "decision", id: this.#id(), label: "review" }, DOCS_CARD, DOCS],
    };
  }

  #waiting() {
    return { status: "needs_you", waitingOn: "your decision", decision: this.#id(), line: LINE.ask };
  }

  /** The run's decision in the Inbox; a repeated ask carries the run's earlier answers. */
  #raise(earlier: { id: string; choice: string; atMs: bigint }[]): void {
    const id = this.#id();
    this.#open = id;
    this.#asks++;
    this.flows.raise({
      id,
      project: PROJECT,
      asker: `flow:deliver#${SCRIPTED}`,
      run: SCRIPTED,
      title: "Deliver sandbox-docs",
      body: `**SW-43** Rewrite sandbox docs.\n\nChecks passed on \`8c1d2e4\`. AI review: approve. ${NOTES}`,
      about: [
        { kind: "worktree", id: "w-docs", label: "sandbox-docs" },
        { kind: "card", id: "c-SW-43", label: "SW-43" },
        { kind: "run", id: SCRIPTED, label: "deliver #13" },
      ],
      choices: DELIVER_CHOICES,
      state: "open",
      createdMs: BigInt(Date.now()),
      earlier: earlier.map((each) => ({
        id: each.id,
        project: PROJECT,
        title: "Deliver sandbox-docs",
        choices: DELIVER_CHOICES,
        state: "answered",
        answer: { choice: each.choice, comment: "", by: "host", atMs: each.atMs },
        createdMs: each.atMs,
      })),
    });
  }
}

export class DemoFlows {
  /** The flows a visitor has not deleted. */
  #flows = flows;
  #decisions = decisions();
  #revision = 1;
  /** Moves with the runs: their counts are part of each flow's summary. */
  #flowsRevision = 1;
  readonly runs: DemoRuns;
  readonly deliver: DeliverScript;

  constructor(readonly daemon: DemoDaemon) {
    this.runs = new DemoRuns(daemon);
    this.deliver = new DeliverScript(this);
    this.runs.changed = () => this.#flowsRevision++;
    const summary = (each: (typeof flows)[number]) => ({
      ...each.summary,
      ...this.runs.counts(each.summary.name ?? ""),
    });
    daemon.on("flows", ({ query }) => {
      const revision = String(this.#flowsRevision);
      return query.get("since") === revision
        ? { unchanged: true, revision }
        : { flows: this.#flows.map(summary), revision };
    });
    daemon.on("flow", ({ params, query }) => {
      const name = String(params.name);
      const run = query.get("run");
      // A run follows the version it started with, also once the flow is deleted.
      const versions = !run ? this.#flows : this.runs.pins(run, name) ? flows : [];
      const found = versions.find((each) => each.summary.name === name);
      if (!found) throw new DaemonHttpError(404, new Uint8Array(), `No flow \`${name}\`.`);
      return {
        summary: summary(found),
        text: found.text,
        testText: found.testText,
        diagnostics: check(found.summary.name ?? "", found.text, found.testText),
        diagram: found.diagram,
      };
    });
    daemon.change("flow", ({ params }) => this.#delete(String(params.name)));
    daemon.change("flowCheck", ({ request }) => {
      const name = String(request.name ?? "");
      const runTests = !!request.runTests;
      return {
        diagnostics: check(name, String(request.text ?? ""), String(request.testText ?? "")),
        tests: runTests
          ? [...String(request.testText ?? "").matchAll(/^def (test_\w+)/gm)].map((match) => ({
              name: match[1],
              passed: true,
              line: String(request.testText).slice(0, match.index).split("\n").length,
              calls: name === "deliver" ? TEST_CALLS : [],
            }))
          : [],
      };
    });
    daemon.on("inbox", ({ query }) => {
      const revision = String(this.#revision);
      if (query.get("since") === revision) return { unchanged: true, revision };
      return { decisions: this.#decisions, revision };
    });
    daemon.on("decision", ({ params }) => this.#decisions.find((each) => each.id === params.id));
    daemon.change("decisionAnswer", ({ params, request }) => {
      const answered = this.answer(String(params.id), String(request.choice ?? ""), String(request.comment ?? ""));
      // The first answer wins, as the daemon has it.
      if (!answered) throw new DaemonHttpError(409, new Uint8Array(), "This decision was already answered.");
      return answered;
    });
  }

  /** Delete a flow, refused while it has live runs; its ended runs stay. */
  #delete(name: string): { ok: boolean } {
    const found = this.#flows.find((each) => each.summary.name === name);
    if (!found) throw new DaemonHttpError(404, new Uint8Array(), `No flow \`${name}\`.`);
    const run = this.runs.liveRun(name);
    if (run)
      throw new DaemonHttpError(
        409,
        new Uint8Array(),
        `Flow \`${name}\` has live run ${run}; cancel its live runs before deleting it.`,
      );
    this.#flows = this.#flows.filter((each) => each !== found);
    this.#publishFlows();
    return { ok: true };
  }

  /** Every flow again, as the Deliver scene needs its own. */
  restore(): void {
    if (this.#flows === flows) return;
    this.#flows = flows;
    this.#publishFlows();
  }

  #publishFlows(): void {
    this.#flowsRevision++;
    queueMicrotask(() => this.daemon.emit({ case: "flows", value: { projects: [PROJECT] } }));
  }

  /** Answer an open decision as you, from the client or the scene; undefined when it is no longer open. */
  answer(id: string, choice: string, comment = ""): Decision | undefined {
    const found = this.#decisions.find((each) => each.id === id);
    if (!found) return undefined;
    const answered = create(DecisionSchema, found);
    answered.state = "answered";
    answered.answer = create(DecisionAnswerSchema, { choice, comment, by: "host", atMs: BigInt(Date.now()) });
    this.#decisions = this.#decisions.filter((each) => each !== found);
    this.#publish();
    if (found.run === SCRIPTED) this.deliver.answered(id, choice, comment);
    if (id === INTERRUPTED) this.runs.act("r-11", { action: choice });
    if (found.run === REVIEWED) this.#reviewed(found, choice, comment);
    return answered;
  }

  /** The canned run under review goes on from your answer: lands, goes back, or deploys and asks again. */
  #reviewed(asked: DecisionInit, choice: string, comment: string): void {
    const outcome = { $type: "Answer", decision: asked.id, choice, comment, by: "host", expired: false };
    const landed = {
      name: "worktree.land",
      argsJson: JSON.stringify({ worktree: { $ref: "worktree" } }),
      state: "finished",
      outcomeJson: JSON.stringify({ $type: "LandResult", ok: true, head: "c27f5d3" }),
      line: LINE.land,
      finishedMs: BigInt(Date.now()),
    };
    const sent = {
      name: "task.send",
      argsJson: JSON.stringify({ to: { $ref: "agent" }, text: `Changes requested:\n${comment}`, wait: true }),
      state: "started",
      line: LINE.fix,
    };
    if (choice === "land") {
      this.runs.step(REVIEWED, outcome, [landed], { status: "done", line: LINE.land });
    } else if (choice === "changes") {
      const wait = { status: "waiting", waitingOn: "the fix task", deadlineMs: ahead(8 * 60), line: LINE.fix };
      this.runs.step(REVIEWED, outcome, [sent], wait);
    } else {
      const again = create(DecisionSchema, asked);
      again.id = `${asked.id}-again`;
      again.createdMs = BigInt(Date.now());
      const deployed = {
        name: "host.run",
        argsJson: JSON.stringify({ command: "vm-live", args: ["preset-path-check"] }),
        state: "finished",
        outcomeJson: JSON.stringify({ $type: "CommandResult", ok: true, code: 0, stdout: "deployed" }),
        line: LINE.deploy,
        finishedMs: BigInt(Date.now()),
      };
      const asking = {
        name: "ask.host",
        argsJson: JSON.stringify({ title: asked.title, choices: DELIVER_CHOICES }),
        state: "started",
        line: LINE.ask,
        links: [{ kind: "decision", id: again.id, label: "review" }],
      };
      const wait = { waitingOn: "your decision", deadlineMs: ahead(8 * 60), decision: again.id, line: LINE.ask };
      this.runs.step(REVIEWED, outcome, [deployed, asking], { status: "needs_you", ...wait });
      this.raise(again);
    }
  }

  /** A new open decision, as an ask puts it in the Inbox. */
  raise(decision: DecisionInit): void {
    this.#decisions = [decision, ...this.#decisions];
    this.#publish();
  }

  /** Withdraw the open decisions of `run`, as cancelling it does. */
  withdraw(run: string): void {
    const kept = this.#decisions.filter((each) => each.run !== run);
    if (kept.length === this.#decisions.length) return;
    this.#decisions = kept;
    this.#publish();
  }

  #publish(): void {
    this.#revision++;
    queueMicrotask(() => this.daemon.emit({ case: "inbox", value: { openDecisions: this.#decisions.length } }));
  }
}
