import { create, fromBinary, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { notifiedDecision } from "../src/app/services/inbox";
import {
  clearable,
  LiveKeyRefusal,
  needsYou,
  parseRunLabel,
  RunsService,
  runsByAttention,
  statedLiveRun,
} from "../src/app/services/runs";
import { agoText } from "../src/app/services/tasks";
import {
  DecisionSchema,
  FlowDiagramSchema,
  FlowDryRunReplySchema,
  FlowDryRunSchema,
  FlowInputSchema,
  FlowSourceSchema,
  FlowStartSchema,
  FlowSummarySchema,
  FlowsReplySchema,
  NotificationSchema,
  RunActionSchema,
  RunDetailSchema,
  RunSummarySchema,
  RunsRemovedSchema,
  RunsRemoveSchema,
  RunsReplySchema,
  SessionViewSchema,
} from "../src/protocol/gen/slopworld_pb";
import { DaemonHttpError } from "../src/transport/types";
import { runsNeedingYou } from "../src/ui/shell/screenNav";
import { layoutDiagram, NODE_HEIGHT, NODE_WIDTH, nodeForLine, placeRuns } from "../src/views/flows/diagramLayout";
import { DryRuns, dryRunRequest, parseEvent } from "../src/views/flows/dryRun";
import { decisionsAbout, linkMatches, runsAbout } from "../src/views/flows/FlowActivity";
import { runMenuItems } from "../src/views/flows/FlowDiagramView";
import { openingTab } from "../src/views/flows/FlowView";
import { startBlocked } from "../src/views/flows/flowActions";
import { type FlowPageState, shownDiagramHash } from "../src/views/flows/flowPage";
import { runMarks } from "../src/views/flows/flowSteps";
import { runState } from "../src/views/flows/RunsList";
import { askedDecisions, parentLink } from "../src/views/flows/RunView";
import { reassignAgents } from "../src/views/flows/runActions";
import { callDuration, deadlineText, prettyJson, waitText } from "../src/views/flows/runText";
import {
  attachedAgents,
  chosenCheckout,
  initialDraft,
  inputHint,
  NEW_WORKTREE,
  newWorktreeInputs,
  prefillAttached,
  startInputs,
} from "../src/views/flows/startInputs";
import { refusal, reply, routedHub } from "./routed-hub";
import { deferred, tick } from "./support";

type RunInit = MessageInitShape<typeof RunSummarySchema>;

const run = (id: string, fields: Partial<RunInit> = {}) =>
  create(RunSummarySchema, { id, project: "p1", flow: "deliver", status: "running", ...fields } as RunInit);

const runs = (list: ReturnType<typeof run>[], revision = "1") => reply(RunsReplySchema, { runs: list, revision });

describe("runs service", () => {
  it("reads lists conditionally, per filter, and again on every runs push", async () => {
    const daemon = await routedHub();
    let revision = "1";
    daemon.route("GET /api/runs", ({ query }) =>
      query.get("since") === revision
        ? reply(RunsReplySchema, { unchanged: true, revision })
        : runs([run("r1"), run("r2", { status: "done" })], revision),
    );
    const service = new RunsService(daemon.hub);
    const all = service.watchRuns();
    const live = service.watchRuns({ project: "p1", flow: "deliver", live: true });
    await tick();
    const reads = daemon.to("GET /api/runs");
    expect(reads).toHaveLength(2);
    expect(reads[0]!.caller).toBe("host");
    expect(reads[0]!.query.get("since")).toBeNull();
    expect(reads[0]!.query.get("project")).toBeNull();
    expect(Object.fromEntries(reads[1]!.query)).toEqual({ project: "p1", flow: "deliver", live: "true" });
    const first = all.value.get();
    expect(first?.runs.map(({ id }) => id)).toEqual(["r1", "r2"]);

    // A push only invalidates: unchanged keeps the very same value.
    daemon.push({ case: "runs", value: { runs: ["r1"] } });
    await tick();
    expect(
      daemon
        .to("GET /api/runs")
        .slice(2)
        .map(({ query }) => query.get("since")),
    ).toEqual(["1", "1"]);
    expect(all.value.get()).toBe(first);

    revision = "2";
    daemon.push({ case: "runs", value: { runs: [] } });
    await tick();
    expect(all.value.get()?.revision).toBe("2");
    expect(live.value.get()?.revision).toBe("2");

    // The same filter shares one list; the last release stops following it.
    const again = service.watchRuns();
    expect(again.value).toBe(all.value);
    all.release();
    again.release();
    all.release();
    live.release();
    daemon.push({ case: "runs", value: { runs: [] } });
    await tick();
    expect(daemon.to("GET /api/runs")).toHaveLength(6);
  });

  it("reads a held run again only when a push names it", async () => {
    const daemon = await routedHub();
    let status = "running";
    daemon.route("GET /api/runs/r1", () => reply(RunDetailSchema, { run: run("r1", { status }) }));
    const service = new RunsService(daemon.hub);
    const held = service.watchRun("r1");
    await tick();
    expect(held.value.get()?.run?.status).toBe("running");
    status = "waiting";
    daemon.push({ case: "runs", value: { runs: ["r2"] } });
    await tick();
    expect(daemon.to("GET /api/runs/r1")).toHaveLength(1);
    daemon.push({ case: "runs", value: { runs: ["r1"] } });
    await tick();
    expect(held.value.get()?.run?.status).toBe("waiting");
    // An empty list names every run.
    status = "done";
    daemon.push({ case: "runs", value: { runs: [] } });
    await tick();
    expect(held.value.get()?.run?.status).toBe("done");
    held.release();
    held.release();
    daemon.push({ case: "runs", value: { runs: ["r1"] } });
    await tick();
    expect(daemon.to("GET /api/runs/r1")).toHaveLength(3);
  });

  it("reads a held child again when its parent is removed, so it stops linking to it", async () => {
    const daemon = await routedHub();
    let parent: string | undefined = "r1";
    daemon.route("GET /api/runs/r2", () => reply(RunDetailSchema, { run: run("r2", { status: "done", parent }) }));
    const service = new RunsService(daemon.hub);
    const held = service.watchRun("r2");
    await tick();
    expect(held.value.get()?.run?.parent).toBe("r1");
    // The daemon names the removed run and the children that lost it.
    parent = undefined;
    daemon.push({ case: "runs", value: { runs: ["r1", "r2"] } });
    await tick();
    expect(held.value.get()?.run?.parent).toBeFalsy();
    held.release();
  });

  it("drops a detail read from a replaced connection and keeps a failed read's error", async () => {
    const daemon = await routedHub();
    const reads: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("GET /api/runs/r1", () => {
      const read = deferred<Uint8Array>();
      reads.push(read);
      return read.promise;
    });
    const service = new RunsService(daemon.hub);
    const held = service.watchRun("r1");
    await tick();
    await daemon.reconnect();
    expect(reads).toHaveLength(2);
    reads[0]!.resolve(reply(RunDetailSchema, { run: run("r1", { status: "stale" }) }));
    await tick();
    expect(held.value.get()).toBeNull();
    reads[1]!.reject(refusal(501, "Runs are not implemented yet"));
    await tick();
    expect(held.error.get()).toBe("Runs are not implemented yet");
    daemon.push({ case: "runs", value: { runs: ["r1"] } });
    await tick();
    reads[2]!.resolve(reply(RunDetailSchema, { run: run("r1", { status: "waiting" }) }));
    await tick();
    expect(held.error.get()).toBeNull();
    expect(held.value.get()?.run?.status).toBe("waiting");
  });

  it("posts actions and reads the run and lists again on the same connection", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/runs", () => runs([run("r1")]));
    daemon.route("GET /api/runs/r1", () => reply(RunDetailSchema, { run: run("r1") }));
    daemon.route("POST /api/runs/r1", () => reply(RunSummarySchema, run("r1", { status: "cancelled" })));
    const service = new RunsService(daemon.hub);
    service.watchRuns();
    service.watchRun("r1");
    await tick();
    const summary = await service.act("r1", "cancel", "ignored");
    expect(summary.status).toBe("cancelled");
    await tick();
    const posted = daemon.to("POST /api/runs/r1").map(({ body }) => fromBinary(RunActionSchema, body!));
    expect(posted[0]).toMatchObject({ action: "cancel" });
    expect(posted[0]!.agent).toBeUndefined();
    expect(daemon.to("GET /api/runs/r1")).toHaveLength(2);
    expect(daemon.to("GET /api/runs")).toHaveLength(2);
    await service.act("r1", "reassign", "tests");
    expect(fromBinary(RunActionSchema, daemon.to("POST /api/runs/r1")[1]!.body!)).toMatchObject({
      action: "reassign",
      agent: "tests",
    });
  });

  it("fails an action whose reply came on a replaced connection, and reads nothing for it", async () => {
    const daemon = await routedHub();
    const answer = deferred<Uint8Array>();
    daemon.route("GET /api/runs/r1", () => reply(RunDetailSchema, { run: run("r1") }));
    daemon.route("POST /api/runs/r1", () => answer.promise);
    const service = new RunsService(daemon.hub);
    service.watchRun("r1");
    await tick();
    const acting = service.act("r1", "retry");
    await tick();
    await daemon.reconnect();
    const reads = daemon.to("GET /api/runs/r1").length;
    answer.resolve(reply(RunSummarySchema, run("r1")));
    await expect(acting).rejects.toThrow();
    await tick();
    expect(daemon.to("GET /api/runs/r1")).toHaveLength(reads);
  });

  it("removes the runs it is given and reads the lists again, also after a failure", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/runs", () => runs([run("r1")]));
    daemon.route("POST /api/runs/remove", () =>
      reply(RunsRemovedSchema, { removed: ["r2"], kept: [{ id: "r3", reason: "is still running" }] }),
    );
    const service = new RunsService(daemon.hub);
    service.watchRuns();
    await tick();
    const removal = await service.remove(["r2", "r3"]);
    expect(removal.removed).toEqual(["r2"]);
    expect(removal.kept).toMatchObject([{ id: "r3", reason: "is still running" }]);
    const [posted] = daemon.to("POST /api/runs/remove");
    expect(fromBinary(RunsRemoveSchema, posted!.body!).ids).toEqual(["r2", "r3"]);
    await tick();
    expect(daemon.to("GET /api/runs")).toHaveLength(2);

    daemon.route("POST /api/runs/remove", () => Promise.reject(refusal(503, "busy")));
    await expect(service.remove(["r2"])).rejects.toThrow("busy");
    await tick();
    expect(daemon.to("GET /api/runs")).toHaveLength(3);
  });

  it("reads one flow's runs once, without holding a list", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/runs", () => runs([run("r1", { status: "done" })]));
    const service = new RunsService(daemon.hub);
    expect((await service.read({ project: "p1", flow: "deliver" })).map(({ id }) => id)).toEqual(["r1"]);
    expect(Object.fromEntries(daemon.to("GET /api/runs")[0]!.query)).toEqual({ project: "p1", flow: "deliver" });
    daemon.push({ case: "runs", value: { runs: [] } });
    await tick();
    expect(daemon.to("GET /api/runs")).toHaveLength(1);
  });

  it("starts with the inputs as JSON and names the live run a key refusal is about", async () => {
    const daemon = await routedHub();
    let refuse: string | null = null;
    daemon.route("POST /api/flows/p1/deliver/start", () => {
      if (refuse !== null) throw refusal(409, refuse);
      return reply(RunSummarySchema, run("r9"));
    });
    daemon.route("GET /api/runs", () =>
      runs([run("r1", { key: "wt-a" }), run("r2", { key: "wt-b" }), run("r10", { key: "wt-c" })]),
    );
    const service = new RunsService(daemon.hub);
    const started = await service.start("p1", "deliver", { worktree: "wt-z", rounds: 3, quick: true }, "worktree");
    expect(started.id).toBe("r9");
    const body = fromBinary(FlowStartSchema, daemon.to("POST /api/flows/p1/deliver/start")[0]!.body!);
    expect(JSON.parse(body.inputsJson)).toEqual({ worktree: "wt-z", rounds: 3, quick: true });
    expect(body.dryRun).toBe(false);

    // The daemon's wording names the run: no extra read.
    const reads = daemon.to("GET /api/runs").length;
    refuse = "live run r2 holds key wt-b";
    const stated = await service.start("p1", "deliver", { worktree: "wt-b" }, "worktree").catch((e: unknown) => e);
    expect(stated).toBeInstanceOf(LiveKeyRefusal);
    expect((stated as LiveKeyRefusal).run.id).toBe("r2");
    expect(daemon.to("GET /api/runs")).toHaveLength(reads);

    // Other wording: the one live run holding the key's value.
    refuse = "a run with this key is live";
    const byKey = (await service
      .start("p1", "deliver", { worktree: "wt-a" }, "worktree")
      .catch((e) => e)) as LiveKeyRefusal;
    expect(byKey).toBeInstanceOf(LiveKeyRefusal);
    expect(byKey.run.id).toBe("r1");
    expect(byKey.message).toBe("a run with this key is live");
    expect(Object.fromEntries(daemon.to("GET /api/runs").at(-1)!.query)).toEqual({
      project: "p1",
      flow: "deliver",
      live: "true",
    });

    // Any other conflict is no key refusal: it passes through as it came.
    refuse = "too many live runs of deliver";
    const capped = await service.start("p1", "deliver", { worktree: "elsewhere" }, "worktree").catch((e) => e);
    expect(capped).not.toBeInstanceOf(LiveKeyRefusal);
    expect(capped).toBeInstanceOf(DaemonHttpError);
    const noKey = await service.start("p1", "deliver", {}, "worktree").catch((e) => e);
    expect(noKey).not.toBeInstanceOf(LiveKeyRefusal);
  });

  it("passes other start failures through and reads the run the daemon names", async () => {
    const daemon = await routedHub();
    daemon.route("POST /api/flows/p1/deliver/start", () => {
      throw refusal(400, "Flow deliver needs --worktree");
    });
    const service = new RunsService(daemon.hub);
    await expect(service.start("p1", "deliver", {})).rejects.toThrow("Flow deliver needs --worktree");
    expect(statedLiveRun("live run r10 holds key wt")).toBe("r10");
    expect(statedLiveRun("live run r1 holds key a b")).toBe("r1");
    expect(statedLiveRun("a live run r1 exists")).toBeUndefined();
  });

  it("reads a pinned source by hash and reports a dropped version as null", async () => {
    const daemon = await routedHub();
    let gone = false;
    daemon.route("GET /api/flows/p1/deliver", () => {
      if (gone) throw refusal(404, "no such version");
      return reply(FlowSourceSchema, { text: "old text" });
    });
    const service = new RunsService(daemon.hub);
    expect((await service.source("p1", "deliver", "abc", "r1"))?.text).toBe("old text");
    expect(daemon.to("GET /api/flows/p1/deliver")[0]!.query.get("hash")).toBe("abc");
    gone = true;
    expect(await service.source("p1", "deliver", "abc", "r1")).toBeNull();
  });

  it("dry-runs on a recorded event or on inputs", async () => {
    const daemon = await routedHub();
    daemon.route("POST /api/flows/p1/deliver/dry-run", () => new Uint8Array());
    const service = new RunsService(daemon.hub);
    await service.dryRun("p1", "deliver", { outbox: "board", seq: 42n });
    await service.dryRun("p1", "deliver", { inputs: { worktree: "w" } });
    const [event, inputs] = daemon
      .to("POST /api/flows/p1/deliver/dry-run")
      .map(({ body }) => fromBinary(FlowDryRunSchema, body ?? new Uint8Array()));
    expect(event).toMatchObject({ outbox: "board", seq: 42n, inputsJson: "{}" });
    expect(inputs).toMatchObject({ outbox: "", seq: 0n, inputsJson: '{"worktree":"w"}' });
    expect(parseEvent(" board:42 ")).toEqual({ outbox: "board", seq: 42n });
    expect(parseEvent("workspace:7")).toEqual({ outbox: "workspace", seq: 7n });
    expect(parseEvent("tasks:1")).toBeNull();
    expect(parseEvent("board:")).toBeNull();
  });
});

describe("run helpers", () => {
  it("clears done and cancelled runs, never failed or live ones", () => {
    const statuses = ["done", "failed", "cancelled", "running", "waiting", "needs_you", "uncertain"];
    expect(clearable(statuses.map((status) => run(status, { status }))).map(({ id }) => id)).toEqual([
      "done",
      "cancelled",
    ]);
  });

  it("groups runs by what they ask of you, newest change first", () => {
    const groups = runsByAttention([
      run("old", { status: "done", updatedMs: 5n }),
      run("new", { status: "failed", updatedMs: 9n }),
      run("task", { status: "waiting", updatedMs: 1n }),
      run("acting", { status: "running", updatedMs: 2n }),
      run("asks", { status: "needs_you", updatedMs: 1n }),
      run("cut", { status: "uncertain", updatedMs: 3n }),
    ]);
    const ids = (list: readonly { id: string }[]) => list.map(({ id }) => id);
    expect(ids(groups.needsYou)).toEqual(["cut", "asks"]);
    expect(ids(groups.running)).toEqual(["acting", "task"]);
    expect(ids(groups.ended)).toEqual(["new", "old"]);
    // An interrupted call waits on you as a decision does.
    expect(["needs_you", "uncertain", "waiting", "done"].map((status) => needsYou({ status }))).toEqual([
      true,
      true,
      false,
      false,
    ]);
  });

  it("says where a run stands", () => {
    const hour = 3_600_000;
    expect(runState(run("a", { status: "needs_you", deadlineMs: BigInt(5 * hour) }), 0)).toBe(
      "waits for your decision, times out in 5h",
    );
    expect(runState(run("b", { status: "waiting", waitingOn: "task t-2 finished" }), 0)).toBe("waiting for task t-2");
    expect(runState(run("c", { status: "uncertain", waitingOn: "your decision on an uncertain call" }), 0)).toMatch(
      /retry or skip/,
    );
    expect(runState(run("d", { status: "failed", error: "gave up" }), 0)).toBe("failed: gave up");
    // An ended run's old deadline means nothing.
    expect(runState(run("e", { status: "done", deadlineMs: 1n }), 0)).toBe("done");
    expect(waitText("2 check runs")).toBe("2 check runs");
  });

  it("finds the decisions a run asked and the tab a page opens on", () => {
    const calls = [
      {
        idx: 0,
        links: [
          { kind: "decision", id: "d1" },
          { kind: "card", id: "c1" },
        ],
      },
      { idx: 1, links: [{ kind: "decision", id: "d2" }] },
    ];
    expect([...askedDecisions(create(RunDetailSchema, { calls }))]).toEqual(["d1", "d2"]);
    expect(askedDecisions(null).size).toBe(0);
    expect(openingTab("source")).toBe("source");
    expect(openingTab(undefined)).toBe("overview");
    expect(openingTab("elsewhere")).toBe("overview");
  });

  it("reads run identities", () => {
    expect(parseRunLabel("flow:deliver#r-12")).toEqual({ flow: "deliver", run: "r-12" });
    expect(parseRunLabel("lead")).toBeNull();
    expect(parseRunLabel("flow:deliver")).toBeNull();
  });

  it("formats calls, deadlines and JSON", () => {
    expect(callDuration({ startedMs: 1_000n, finishedMs: 66_000n })).toBe("1m 5s");
    expect(callDuration({ startedMs: 0n, finishedMs: undefined })).toBe("");
    expect(callDuration({ startedMs: 1_000n, finishedMs: undefined }, 4_000)).toBe("3s");
    expect(deadlineText(undefined)).toBeNull();
    expect(deadlineText(500n, 1_000)).toBe("deadline passed");
    expect(deadlineText(BigInt(1_000 + 2 * 3_600_000), 1_000)).toMatch(/^times out in /);
    expect(deadlineText(1_500n, 1_000)).toBe("times out now");
    expect(agoText(1_000n, 1_000)).toBe("just now");
    expect(agoText(1_000n, 301_000)).toBe("5m ago");
    expect(prettyJson('{"a":1}')).toBe('{\n  "a": 1\n}');
    expect(prettyJson("not json")).toBe("not json");
    expect(callDuration({ startedMs: 1_000n, finishedMs: 121_000n })).toBe("2m");
    expect(callDuration({ startedMs: 1n, finishedMs: 7_200_001n })).toBe("2h");
  });

  it("reads the decision a notification is about", () => {
    const notice = (fields: Record<string, unknown>) =>
      create(NotificationSchema, { kind: "decision", ...fields } as MessageInitShape<typeof NotificationSchema>);
    expect(notifiedDecision(notice({ decision: "d2", taskId: "t9" }))).toBe("d2");
    // The decision ID comes only from its own field, never from task_id.
    expect(notifiedDecision(notice({ taskId: "d1" }))).toBeUndefined();
    expect(notifiedDecision(create(NotificationSchema, { kind: "task_failed", taskId: "t1" }))).toBeUndefined();
  });

  it("lists every run on a diagram node, each opening its own run", () => {
    const opened: string[] = [];
    const items = runMenuItems(
      [run("r1", { status: "running" }), run("r2", { status: "needs_you", waitingOn: "you" })],
      (r) => opened.push(r.id),
    );
    expect(items.map((item) => item.label)).toEqual(["#r1", "#r2"]);
    expect(items[1]!.tip).toBe("waiting on you");
    items[1]!.run!();
    items[0]!.run!();
    expect(opened).toEqual(["r2", "r1"]);
  });

  it("counts runs needing you and says why Start is off", () => {
    const flow = (fields: Record<string, unknown>) =>
      create(FlowSummarySchema, {
        name: "f",
        valid: true,
        mode: "on",
        triggers: [{ type: "start" }],
        ...fields,
      } as MessageInitShape<typeof FlowSummarySchema>);
    expect(runsNeedingYou(null)).toBe(0);
    expect(runsNeedingYou(create(FlowsReplySchema, { flows: [flow({ needsYou: 2 }), flow({ needsYou: 1 })] }))).toBe(3);
    expect(startBlocked(flow({}))).toBeNull();
    expect(startBlocked(flow({ mode: "dry_run" }))).toBeNull();
    expect(startBlocked(undefined)).toBe("Loading…");
    expect(startBlocked(flow({ triggers: [{ type: "schedule" }] }))).toMatch(/on=start\(\)/);
    expect(startBlocked(flow({ valid: false }))).toMatch(/invalid/);
    expect(startBlocked(flow({ mode: "off" }))).toMatch(/On or to Dry run/);
  });
});

describe("start inputs", () => {
  const input = (name: string, kind: string, fields: Record<string, unknown> = {}) =>
    create(FlowInputSchema, { name, kind, ...fields } as MessageInitShape<typeof FlowInputSchema>);
  const declared = [
    input("worktree", "worktree"),
    input("agent", "agent", { defaultJson: '"attached"' }),
    input("rounds", "int", { defaultJson: "6" }),
    input("quick", "bool"),
    input("mode", "choice", { choices: ["fast", "slow"] }),
    input("note", "str", { defaultJson: '""' }),
    input("card", "card"),
  ];

  it("seeds fields from defaults, leaving the attached agent to the worktree", () => {
    expect(initialDraft(declared)).toEqual({
      worktree: "",
      agent: "",
      rounds: "6",
      quick: false,
      mode: "",
      note: "",
      card: "",
    });
    expect(initialDraft([input("on", "bool", { defaultJson: "true" })])).toEqual({ on: true });
  });

  it("maps typed fields to raw values and names the problems", () => {
    const missing = startInputs(declared, initialDraft(declared));
    expect(missing.problems).toEqual({ worktree: "Pick a worktree.", mode: "Pick one.", card: "Pick a card." });
    const mapped = startInputs(declared, {
      worktree: " w1 ",
      agent: "",
      rounds: "3",
      quick: true,
      mode: "slow",
      note: "",
      card: "SW-1",
    });
    expect(mapped.problems).toEqual({});
    // Empty fields with defaults are left to the daemon.
    expect(mapped.inputs).toEqual({ worktree: "w1", rounds: 3, quick: true, mode: "slow", card: "SW-1" });
    const bad = startInputs(declared, { worktree: "w", rounds: "2.5", quick: false, mode: "medium", card: "SW-1" });
    expect(bad.problems).toEqual({ rounds: 'A whole number, not "2.5".', mode: "One of fast, slow." });
    expect(startInputs([input("n", "int")], { n: "99999999999999999999" }).problems.n).toMatch(/whole number/);
    // An unknown kind is text.
    expect(startInputs([input("x", "mystery")], { x: "v" }).inputs).toEqual({ x: "v" });
    // A bool goes as the checkbox shows it, set or not.
    const flags = [input("quick", "bool"), input("dry", "bool")];
    expect(startInputs(flags, initialDraft(flags)).inputs).toEqual({ quick: false, dry: false });
  });

  it("names the inputs that need a new worktree, which has no attached agent", () => {
    const draft = { ...initialDraft(declared), worktree: NEW_WORKTREE, mode: "fast", card: "SW-1" };
    expect(newWorktreeInputs(declared, draft)).toEqual(["worktree"]);
    expect(newWorktreeInputs(declared, { ...draft, worktree: "w1", note: NEW_WORKTREE })).toEqual([]);
    expect(startInputs(declared, draft).problems).toEqual({
      agent: "Pick an agent: a new worktree has none attached.",
    });
    expect(startInputs(declared, { ...draft, agent: "bob" }).problems).toEqual({});
  });

  it("describes a field in whole sentences", () => {
    const hint = (kind: string, fields: Record<string, unknown>, key = false) =>
      inputHint(input("x", kind, fields), key);
    expect(hint("int", { description: "1 to 4 hunters", defaultJson: "3" })).toBe("1 to 4 hunters. Left empty: 3.");
    expect(hint("str", { description: "Optional scope.", defaultJson: '""' })).toBe("Optional scope.");
    expect(hint("agent", { defaultJson: '"attached"' })).toBe("Left empty: the agent attached to the worktree.");
    expect(hint("worktree", {}, true)).toBe("The key: one live run per value.");
  });

  it("maps a dry run's inputs as for Start, on a recorded event too", () => {
    // The engine resolves inputs before it loads the event: an untouched bool is sent as shown
    // and a required input left empty stops the Try.
    const flags = [input("quick", "bool"), input("worktree", "worktree")];
    const empty = dryRunRequest(flags, initialDraft(flags), "board:42");
    expect(empty).toEqual({ body: null, eventProblem: null, problems: { worktree: "Pick a worktree." } });
    const filled = dryRunRequest(flags, { ...initialDraft(flags), worktree: "w1" }, " board:42 ");
    expect(filled.body).toEqual({ outbox: "board", seq: 42n, inputs: { quick: false, worktree: "w1" } });
    expect(dryRunRequest(flags, { quick: true, worktree: "w1" }, "").body).toEqual({
      inputs: { quick: true, worktree: "w1" },
    });
    // A malformed event and the input problems are reported together.
    const bad = dryRunRequest(declared, { ...initialDraft(declared), rounds: "abc" }, "tasks:1");
    expect(bad.body).toBeNull();
    expect(bad.eventProblem).toMatch(/board:SEQ/);
    expect(bad.problems).toEqual({
      worktree: "Pick a worktree.",
      rounds: 'A whole number, not "abc".',
      mode: "Pick one.",
      card: "Pick a card.",
    });
  });

  it("shows a dry run's transcript only for the inputs and connection it answered", async () => {
    const connection = { generation: 1, endpoint: 1 as number | undefined };
    const hub = {
      get generation() {
        return connection.generation;
      },
      endpointIdentity: { get: () => connection.endpoint },
    };
    const tries = new DryRuns(hub);
    const transcript = (outcome: string) => create(FlowDryRunReplySchema, { outcome });
    // A successful Try shows its transcript.
    tries.run(async () => transcript("done"));
    await tick();
    expect(tries.transcript.get()?.outcome).toBe("done");
    expect(tries.busy.get()).toBe(false);
    // Editing the inputs hides it.
    tries.edited();
    expect(tries.transcript.get()).toBeNull();
    // Trying again hides the earlier one at once; a failure leaves none under the new inputs.
    tries.run(async () => transcript("done"));
    await tick();
    tries.run(async () => {
      throw new Error("refused");
    });
    expect(tries.transcript.get()).toBeNull();
    await tick();
    expect(tries.transcript.get()).toBeNull();
    expect(tries.error.get()).toBe("refused");
    // An edit while a Try runs drops its reply, and its failure.
    const late = deferred<ReturnType<typeof transcript>>();
    tries.run(() => late.promise);
    expect(tries.error.get()).toBeNull();
    tries.edited();
    late.resolve(transcript("waiting"));
    await tick();
    expect(tries.transcript.get()).toBeNull();
    expect(tries.busy.get()).toBe(false);
    const failing = deferred<ReturnType<typeof transcript>>();
    tries.run(() => failing.promise);
    tries.edited();
    failing.reject(new Error("old"));
    await tick();
    expect(tries.error.get()).toBeNull();
    // An overtaken Try never shows over the newer one.
    const first = deferred<ReturnType<typeof transcript>>();
    const second = deferred<ReturnType<typeof transcript>>();
    tries.run(() => first.promise);
    tries.run(() => second.promise);
    second.resolve(transcript("second"));
    await tick();
    first.resolve(transcript("first"));
    await tick();
    expect(tries.transcript.get()?.outcome).toBe("second");
    // A reply from a replaced connection or another daemon is dropped.
    const reconnected = deferred<ReturnType<typeof transcript>>();
    tries.run(() => reconnected.promise);
    connection.generation = 2;
    reconnected.resolve(transcript("old connection"));
    await tick();
    expect(tries.transcript.get()).toBeNull();
    const switched = deferred<ReturnType<typeof transcript>>();
    tries.run(() => switched.promise);
    connection.endpoint = 2;
    switched.resolve(transcript("old daemon"));
    await tick();
    expect(tries.transcript.get()).toBeNull();
    // A closed dialog publishes nothing.
    const closing = deferred<ReturnType<typeof transcript>>();
    tries.run(() => closing.promise);
    tries.dispose();
    closing.resolve(transcript("closed"));
    await tick();
    expect(tries.transcript.get()).toBeNull();
  });

  it("offers configured agents for fixes and links a run's parent", () => {
    const sessions = [
      create(SessionViewSchema, { name: "lead", launch: { agent: "claude" } }),
      create(SessionViewSchema, { name: "shell", host: true }),
      create(SessionViewSchema, { name: "w", launch: { agent: "claude" }, worker: { enabled: true } }),
      create(SessionViewSchema, { name: "tmp", launch: { agent: "claude" }, ephemeral: true }),
    ];
    expect(reassignAgents(sessions).map(({ name }) => name)).toEqual(["lead"]);
    expect(parentLink("r-3")).toMatchObject({ kind: "run", id: "r-3", label: "run r-3" });
  });

  it("prefills an attached-agent input from the chosen worktree", () => {
    const session = (name: string, worktree: string, fields: Record<string, unknown> = {}) =>
      create(SessionViewSchema, {
        name,
        project: "alpha",
        worktree,
        launch: { agent: "claude" },
        ...fields,
      } as MessageInitShape<typeof SessionViewSchema>);
    const sessions = [
      session("shell", "w1", { host: true, launch: {} }),
      session("worker", "w1", { launch: {}, worker: { enabled: true } }),
      session("zed", "w1"),
      session("amy", "w1"),
      session("other", "w2"),
    ];
    const at = (worktree: string) => ({ project: "alpha", worktree });
    expect(attachedAgents(sessions, at("w1")).map(({ name }) => name)).toEqual(["amy", "zed", "worker"]);
    const none = new Set<string>();
    const filled = prefillAttached(declared, { worktree: "w1", agent: "" }, sessions, none, "alpha");
    expect(filled.agent).toBe("amy");
    // Switching worktrees refills a prefilled agent, or clears it where none is attached.
    expect(prefillAttached(declared, { ...filled, worktree: "w2" }, sessions, none, "alpha").agent).toBe("other");
    expect(prefillAttached(declared, { ...filled, worktree: "w3" }, sessions, none, "alpha").agent).toBe("");
    // A choice the user made stays, whatever the worktree.
    const picked = new Set(["agent"]);
    expect(prefillAttached(declared, { worktree: "w1", agent: "other" }, sessions, picked, "alpha").agent).toBe(
      "other",
    );
    expect(prefillAttached(declared, { worktree: "w3", agent: "amy" }, sessions, picked, "alpha").agent).toBe("amy");
    expect(prefillAttached(declared, { worktree: "", agent: "" }, sessions, none, "alpha").agent).toBe("");
    // An unknown project (its scope not loaded) attaches nothing.
    expect(prefillAttached(declared, { worktree: "w1", agent: "" }, sessions, none, "").agent).toBe("");
  });

  it("finds the attached agent in the flow's project when projects share a worktree ID", () => {
    const session = (name: string, project: string) =>
      create(SessionViewSchema, { name, project, worktree: "main", launch: { agent: "claude" } });
    // Every project has a main checkout: "able" (alpha) sorts before "zoe" (beta).
    const sessions = [session("able", "alpha"), session("zoe", "beta")];
    expect(attachedAgents(sessions, { project: "beta", worktree: "main" }).map(({ name }) => name)).toEqual(["zoe"]);
    expect(attachedAgents(sessions, { project: "alpha", worktree: "main" }).map(({ name }) => name)).toEqual(["able"]);
    const none = new Set<string>();
    expect(prefillAttached(declared, { worktree: "main", agent: "" }, sessions, none, "beta").agent).toBe("zoe");
    expect(prefillAttached(declared, { worktree: "main", agent: "" }, sessions, none, "gamma").agent).toBe("");
    expect(chosenCheckout(declared, { worktree: "main" }, "beta")).toEqual({ project: "beta", worktree: "main" });
  });
});

describe("diagram layout", () => {
  const diagram = create(FlowDiagramSchema, {
    nodes: [
      { id: "f", kind: "function", label: "helper", line: 1, function: "helper" },
      { id: "h", kind: "call", label: "notify.host", line: 2, function: "helper" },
      { id: "m", kind: "function", label: "main", line: 4, function: "main" },
      { id: "l", kind: "loop", label: "for i in range(3)", line: 5, function: "main" },
      { id: "c", kind: "call", label: "wt.rebase", line: 6, function: "main" },
      { id: "b", kind: "branch", label: "ok", line: 7, function: "main" },
      { id: "y", kind: "call", label: "helper", line: 8, function: "main" },
      { id: "r", kind: "return", label: "return", line: 9, function: "main" },
      { id: "x", kind: "fail", label: "fail", line: 10, function: "main" },
      { id: "s", kind: "start", label: "Main", line: 12, function: "" },
    ],
    edges: [
      { from: "f", to: "h" },
      { from: "s", to: "m" },
      { from: "m", to: "l" },
      { from: "l", to: "c", label: "next" },
      { from: "c", to: "b" },
      { from: "b", to: "y", label: "yes" },
      { from: "y", to: "l", label: "repeat" },
      { from: "b", to: "r", label: "no" },
      { from: "l", to: "x", label: "exit" },
    ],
  });

  it("puts the main function first with its start, in layers top-down", () => {
    const layout = layoutDiagram(diagram);
    expect(layout.groups.map(({ name }) => name)).toEqual(["main", "helper"]);
    const at = (id: string) => layout.nodes.find((placed) => placed.node.id === id)!;
    expect(["s", "m", "l", "c", "b"].map((id) => at(id).layer)).toEqual([0, 1, 2, 3, 4]);
    // The repeat edge does not push the loop down; exit and the branch arms sit below.
    expect(at("y").layer).toBe(5);
    expect(at("r").layer).toBe(5);
    expect(at("x").layer).toBe(3);
    expect(at("f").layer).toBe(0);
    expect(layout.edges.find(({ edge }) => edge.label === "repeat")?.back).toBe(true);
    expect(layout.edges.filter(({ back }) => back)).toHaveLength(1);
  });

  it("keeps nodes apart and inside their groups", () => {
    const layout = layoutDiagram(diagram);
    for (const a of layout.nodes) {
      const group = layout.groups.find(({ name }) => name === (a.node.kind === "start" ? "main" : a.node.function))!;
      expect(a.x).toBeGreaterThanOrEqual(group.x);
      expect(a.x + NODE_WIDTH).toBeLessThanOrEqual(group.x + group.width);
      expect(a.y + NODE_HEIGHT).toBeLessThanOrEqual(group.y + group.height);
      for (const b of layout.nodes) {
        if (a === b) continue;
        const apart =
          a.x + NODE_WIDTH <= b.x || b.x + NODE_WIDTH <= a.x || a.y + NODE_HEIGHT <= b.y || b.y + NODE_HEIGHT <= a.y;
        expect(apart, `${a.node.id} and ${b.node.id}`).toBe(true);
      }
    }
    const [main, helper] = layout.groups;
    expect(main!.x + main!.width).toBeLessThan(helper!.x);
    expect(layout.width).toBe(helper!.x + helper!.width);
  });

  it("places live runs on the node of their current call", () => {
    const layout = layoutDiagram(
      diagram,
      runMarks(diagram, "main", [run("r1", { line: 6 }), run("r2", { line: 6 }), run("r3", { line: 99 })]),
    );
    const placed = layout.nodes.find((each) => each.node.id === "c")!;
    expect(placed.runs.map(({ id }) => id)).toEqual(["r1", "r2"]);
    expect(layout.nodes.filter((each) => each.runs.length)).toHaveLength(1);
    // On a line with a call and a return, the call holds the run.
    const shared = create(FlowDiagramSchema, {
      nodes: [
        { id: "ret", kind: "return", line: 3 },
        { id: "land", kind: "call", line: 3 },
      ],
    });
    expect(nodeForLine(shared.nodes, 3)?.id).toBe("land");
    expect(nodeForLine(shared.nodes, 0)).toBeUndefined();
  });

  it("marks a live run only on a diagram of the version it is pinned to", () => {
    // A save moved the calls: line 6 is now `wt.rebase`, but r-old runs the previous source,
    // where line 6 was something else.
    const live = [
      run("r-old", { line: 6, sourceHash: "h1" }),
      run("r-new", { line: 6, sourceHash: "h2" }),
      run("r-unknown", { line: 6 }),
    ];
    const split = placeRuns(live, "h2");
    expect(split.placed.map(({ id }) => id)).toEqual(["r-new"]);
    expect(split.older.map(({ id }) => id)).toEqual(["r-old"]);
    const placed = layoutDiagram(diagram, runMarks(diagram, "main", split.placed)).nodes.find(
      (each) => each.node.id === "c",
    )!;
    expect(placed.runs.map(({ id }) => id)).toEqual(["r-new"]);
    // On the old version's diagram the old run is the one placed.
    expect(placeRuns(live, "h1").placed.map(({ id }) => id)).toEqual(["r-old"]);
    // Inside a loaded file, that file's version counts too.
    const inside = [
      run("r-lib", { line: 3, sourceHash: "h2", path: "lib.star", pathHash: "l1" }),
      run("r-lib-new", { line: 3, sourceHash: "h2", path: "lib.star", pathHash: "l2" }),
    ];
    const lib = placeRuns(inside, "h2", [{ path: "lib.star", hash: "l2" }]);
    expect(lib.placed.map(({ id }) => id)).toEqual(["r-lib-new"]);
    expect(lib.older.map(({ id }) => id)).toEqual(["r-lib"]);
    // The draft's diagram marks and flags nothing.
    expect(placeRuns(live, null)).toEqual({ placed: [], older: [] });
  });

  it("names the version the shown diagram draws", () => {
    const savedDiagram = create(FlowDiagramSchema, { nodes: [{ id: "a", kind: "call", line: 1 }] });
    const checked = create(FlowDiagramSchema, { nodes: [{ id: "b", kind: "call", line: 2 }] });
    const saved = create(FlowSourceSchema, { summary: { hash: "h1" }, diagram: savedDiagram });
    const base = { saved, baseHash: "h1", diagram: null, dirty: false } as unknown as FlowPageState;
    expect(shownDiagramHash(base)).toBe("h1");
    // Just saved: the save's diagram is the new version's, before the push brings it.
    expect(shownDiagramHash({ ...base, baseHash: "h2", diagram: checked })).toBe("h2");
    expect(shownDiagramHash({ ...base, diagram: checked, dirty: true })).toBeNull();
    // A draft without its own diagram yet shows the saved one.
    expect(shownDiagramHash({ ...base, dirty: true })).toBe("h1");
    expect(shownDiagramHash({ ...base, saved: null })).toBeNull();
  });

  it("lays out an empty diagram and a cycle without a head", () => {
    expect(layoutDiagram(create(FlowDiagramSchema, {}))).toMatchObject({ nodes: [], width: 0, height: 0 });
    const cycle = layoutDiagram(
      create(FlowDiagramSchema, {
        nodes: [
          { id: "a", kind: "call", function: "f" },
          { id: "b", kind: "call", function: "f" },
        ],
        edges: [
          { from: "a", to: "b" },
          { from: "b", to: "a" },
        ],
      }),
    );
    expect(cycle.nodes.map(({ layer }) => layer)).toEqual([0, 1]);
  });
});

describe("runs and decisions about a subject", () => {
  const refs = { projects: ["p1", "slopworld"], worktrees: ["w1", "preset"], cards: ["c1", "SW-1"] };
  const decision = (id: string, fields: Record<string, unknown>) =>
    create(DecisionSchema, { id, project: "p1", state: "open", ...fields } as MessageInitShape<typeof DecisionSchema>);

  it("matches worktree and card links by ID, name or key", () => {
    expect(linkMatches({ kind: "worktree", id: "preset", label: "" }, refs)).toBe(true);
    expect(linkMatches({ kind: "card", id: "c9", label: "SW-1" }, refs)).toBe(true);
    expect(linkMatches({ kind: "task", id: "w1", label: "" }, refs)).toBe(false);
    expect(linkMatches(undefined, refs)).toBe(false);
  });

  it("lists runs about it, live first, in its project only", () => {
    const about = runsAbout(
      [
        run("ended", { status: "done", subject: { kind: "worktree", id: "w1" }, updatedMs: 9n }),
        run("live", { status: "waiting", subject: { kind: "worktree", id: "w1" }, updatedMs: 1n }),
        run("elsewhere", { project: "p2", subject: { kind: "worktree", id: "w1" } }),
        run("other", { subject: { kind: "worktree", id: "w2" } }),
      ],
      refs,
    );
    expect(about.map(({ id }) => id)).toEqual(["live", "ended"]);
  });

  it("lists open decisions about it or asked by its runs", () => {
    const list = [
      decision("about", { about: [{ kind: "card", id: "SW-1" }] }),
      decision("by-run", { run: "r1" }),
      decision("answered", { about: [{ kind: "card", id: "SW-1" }], state: "answered" }),
      decision("unrelated", { about: [{ kind: "card", id: "SW-2" }] }),
    ];
    const subjectRuns = [run("r1", { subject: { kind: "worktree", id: "w1" } })];
    expect(decisionsAbout(list, refs, subjectRuns).map(({ id }) => id)).toEqual(["about", "by-run"]);
    expect(decisionsAbout(list, refs).map(({ id }) => id)).toEqual(["about"]);
  });
});
