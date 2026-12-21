//! Canned Flows and Inbox for the demo: two flows of the demo project with their diagrams, a
//! check that flags lines marked `TODO`, decisions to answer, and runs (`runs.ts`). Answers
//! apply in memory and the Inbox is pushed like the daemon's; flow saves and settings are
//! refused like every other demo write.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import {
  DecisionAnswerSchema,
  DecisionSchema,
  type FlowDiagnosticSchema,
  type FlowSummarySchema,
} from "../protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../transport/types";
import type { DemoDaemon } from "./daemon";
import { DELIVER_DIAGRAM, DemoRuns, TIDY_DIAGRAM } from "./runs";

type DecisionInit = MessageInitShape<typeof DecisionSchema>;
type SummaryInit = MessageInitShape<typeof FlowSummarySchema>;
type DiagnosticInit = MessageInitShape<typeof FlowDiagnosticSchema>;

const PROJECT = "p-slopworld";
const at = (minutes: number) => BigInt(Math.round(Date.now() - minutes * 60_000));

const DELIVER = `def fix(agent: Agent, wt: Worktree, text: str):
    # Done only on a head that passed the checks; the gate sends failures back itself.
    task.send(to=agent, link=wt, text=text, wait=True, timeout="8h")

def deliver(worktree: Worktree, agent: Agent):
    wt = worktree
    for round in range(6):
        rebase = wt.rebase(onto="main")
        if not rebase.ok:
            fix(agent, wt, "%s: rebase on main conflicts\\n%s" % (wt.name, rebase.error))
            continue
        you = ask.host(
            about=wt,
            text="%s is ready for review" % wt.name,
            choices={
                "land": "Land",
                "changes": choice("Request changes", comment="required"),
            },
            timeout="7d",
        )
        if you.choice == "land":
            return wt.land()
        fix(agent, wt, "Changes requested:\\n" + you.comment)
    fail("gave up after 6 rounds")

flow(
    name="Deliver",
    on=start(),
    inputs={"worktree": param.worktree(), "agent": param.agent(default="attached")},
    key="worktree",
    main=deliver,
)
`;

const DELIVER_TEST = `def test_lands_when_approved():
    wt = fake.worktree(name="w", cards=[fake.card(key="SW-44")])
    r = run_flow(
        inputs={"worktree": wt, "agent": fake.agent(name="claude")},
        script=[expect("worktree.rebase", ok=True, moved=False), answer("land"), expect("worktree.land", ok=True)],
    )
    assert_eq(r.status, "done")
`;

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
      owner: "host",
      approval: "not_required",
      description: "Rebase, review with you, land.",
      triggers: [{ type: "start", summary: "start()" }],
      inputs: [
        { name: "worktree", kind: "worktree" },
        { name: "agent", kind: "agent", defaultJson: '"attached"' },
      ],
      key: "worktree",
      valid: true,
      hash: "5e1f0c",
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
      owner: "claude",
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
      choices: [
        { key: "land", label: "Land", comment: "none" },
        { key: "changes", label: "Request changes", comment: "required" },
      ],
      deadlineMs: BigInt(Date.now() + 6 * 3_600_000),
      defaultChoice: "changes",
      state: "open",
      createdMs: at(12),
      earlier: [
        {
          id: "d-5",
          project: PROJECT,
          title: "preset-path-check is ready for review",
          choices: [
            { key: "land", label: "Land", comment: "none" },
            { key: "changes", label: "Request changes", comment: "required" },
          ],
          state: "answered",
          answer: { choice: "changes", comment: "Cover the hidden-path case.", by: "host", atMs: at(95) },
          createdMs: at(130),
        },
      ],
    },
    {
      id: "d-8",
      project: PROJECT,
      asker: "claude",
      title: "Which DNS resolver should the proxy forward to by default?",
      body: "The sandbox has none of its own. Options I see: the host's resolver, or a fixed public one.",
      comment: "required",
      state: "open",
      createdMs: at(3),
    },
  ];
}

export class DemoFlows {
  #decisions = decisions();
  #revision = 1;
  /** Moves with the runs: their counts are part of each flow's summary. */
  #flowsRevision = 1;
  readonly runs: DemoRuns;

  constructor(readonly daemon: DemoDaemon) {
    this.runs = new DemoRuns(daemon);
    this.runs.changed = () => this.#flowsRevision++;
    const summary = (each: (typeof flows)[number]) => ({
      ...each.summary,
      ...this.runs.counts(each.summary.name ?? ""),
    });
    daemon.on("flows", ({ query }) => {
      const revision = String(this.#flowsRevision);
      return query.get("since") === revision ? { unchanged: true, revision } : { flows: flows.map(summary), revision };
    });
    daemon.on("flow", ({ params }) => {
      const found = flows.find((each) => each.summary.name === params.name);
      if (!found) return undefined;
      return {
        summary: summary(found),
        text: found.text,
        testText: found.testText,
        diagnostics: check(found.summary.name ?? "", found.text, found.testText),
        diagram: found.diagram,
      };
    });
    daemon.change("flowCheck", ({ request }) => {
      const name = String(request.name ?? "");
      const runTests = !!request.runTests;
      return {
        diagnostics: check(name, String(request.text ?? ""), String(request.testText ?? "")),
        tests: runTests
          ? [...String(request.testText ?? "").matchAll(/^def (test_\w+)/gm)].map((match) => ({
              name: match[1],
              passed: true,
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
      const found = this.#decisions.find((each) => each.id === params.id);
      // The first answer wins, as the daemon has it.
      if (!found) throw new DaemonHttpError(409, new Uint8Array(), "This decision was already answered.");
      const answered = create(DecisionSchema, found);
      answered.state = "answered";
      answered.answer = create(DecisionAnswerSchema, {
        choice: String(request.choice ?? ""),
        comment: String(request.comment ?? ""),
        by: "host",
        atMs: BigInt(Date.now()),
      });
      this.#decisions = this.#decisions.filter((each) => each !== found);
      this.#revision++;
      queueMicrotask(() => daemon.emit({ case: "inbox", value: { openDecisions: this.#decisions.length } }));
      return answered;
    });
  }
}
