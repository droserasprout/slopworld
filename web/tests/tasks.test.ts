import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  batchError,
  compactAge,
  oneLine,
  taskCanCancel,
  taskDirection,
  taskGateLabel,
  taskLabel,
  taskStatus,
  taskSummary,
} from "../src/app/services/tasks";
import { BoardCardSchema, type Task, TaskBatchResultSchema, TaskSchema } from "../src/protocol/gen/slopworld_pb";
import {
  agentNames,
  FilterSelection,
  headerText,
  TaskFilters,
  TaskSelection,
  taskRows,
} from "../src/sidebar/tasks/taskBoard";
import { buildFeed, relativeTime } from "../src/views/tasks/feed";
import { dialogueText } from "../src/views/tasks/TaskDetailView";

type TaskInit = Parameters<typeof create<typeof TaskSchema>>[1];
const task = (init: TaskInit): Task => create(TaskSchema, { from: "host", to: "alice", status: "queued", ...init });

describe("task semantics", () => {
  it("reads unknown statuses as queued and names directions from the host's side", () => {
    expect(taskStatus("WORKING")).toBe("working");
    expect(taskStatus("bogus")).toBe("queued");
    expect(taskDirection(task({ from: "bob", to: "host" }))).toBe("bob -> you");
    expect(taskDirection(task({ from: "host", to: "bob" }))).toBe("you -> bob");
    expect(taskDirection(task({ from: "bob", to: "carol" }))).toBe("bob -> carol");
  });

  it("reads checking as open and says what the finish gate did", () => {
    expect(taskStatus("checking")).toBe("checking");
    expect(taskCanCancel(task({ status: "checking" }))).toBe(true);
    expect(taskGateLabel(task({ status: "working" }))).toBe("");
    expect(taskGateLabel(task({ status: "checking", gate: { runs: ["r1"] } }))).toBe("checks running");
    expect(taskGateLabel(task({ status: "checking", gate: { attempts: 1 } }))).toBe(
      "checks running, after 1 failed round",
    );
    expect(taskGateLabel(task({ status: "working", gate: { attempts: 2 } }))).toBe("checks: 2 failed rounds");
    expect(taskGateLabel(task({ status: "done", gate: { skipped: "docs only" } }))).toBe("checks skipped: docs only");
  });

  it("tells a finish that failed its checks for good from one that passed", () => {
    expect(taskGateLabel(task({ status: "done", gate: { passed: true } }))).toBe("");
    expect(taskGateLabel(task({ status: "done", gate: { attempts: 2, passed: true } }))).toBe(
      "checks passed after 2 failed rounds",
    );
    // The last failed round went back to nobody, so `attempts` leaves it out.
    const reason = "Checks failed after 3 rounds: client exit 1.";
    expect(taskGateLabel(task({ status: "done", gate: { attempts: 2, reason } }))).toBe(
      "checks failed after 3 rounds: client exit 1",
    );
    // Failed by its worker while the checks ran, then revised: no verdict to show.
    expect(taskGateLabel(task({ status: "done", gate: {} }))).toBe("");
    expect(taskGateLabel(task({ status: "done", gate: { attempts: 1 } }))).toBe("checks: 1 failed round");
  });

  it("cancels any unfinished task, worker or not", () => {
    expect(taskCanCancel(task({ status: "queued" }))).toBe(true);
    expect(taskCanCancel(task({ status: "working" }))).toBe(true);
    expect(taskCanCancel(task({ status: "working", worker: { session: "w1" } }))).toBe(true);
    expect(taskCanCancel(task({ status: "done", worker: { session: "w1" } }))).toBe(false);
    expect(taskCanCancel(task({ status: "canceled" }))).toBe(false);
  });

  it("flattens the body and cuts long ones without splitting a surrogate pair", () => {
    expect(taskSummary(task({ body: "  short\n body " }))).toBe("short body");
    expect(oneLine(" a \n\t b ")).toBe("a b");
    const body = `${"x".repeat(159)}😀tail`;
    expect(taskSummary(task({ body }))).toBe(`${"x".repeat(159)}...`);
    expect(taskSummary(task({ body: "y".repeat(160) }))).toBe("y".repeat(160));
  });

  it("formats compact ages and palette labels", () => {
    const now = 1_000_000_000;
    expect(compactAge(now, now)).toBe("now");
    expect(compactAge(now - 42_000, now)).toBe("42s");
    expect(compactAge(now - 3 * 3600_000, now)).toBe("3h");
    expect(compactAge(now - 2 * 86400_000, now)).toBe("2d");
    expect(taskLabel(task({ id: "t1", body: "Fix it", status: "accepted" }))).toBe(
      "Fix it  (accepted, you -> alice)  -  t1",
    );
  });

  it("summarizes partial batches", () => {
    expect(batchError(create(TaskBatchResultSchema, { committed: ["a"] }))).toBeNull();
    expect(
      batchError(
        create(TaskBatchResultSchema, {
          committed: ["a"],
          failed: [{ id: "b", error: "busy" }],
          unattempted: ["c"],
        }),
      ),
    ).toBe("Changed 1 tasks; failed 1; not attempted 1. b: busy");
  });
});

describe("task board filters and selection", () => {
  const tasks = [
    task({ id: "in", from: "bob", to: "host", status: "working" }),
    task({ id: "out", from: "host", to: "alice", status: "queued" }),
    task({ id: "peer", from: "bob", to: "carol", status: "done" }),
  ];

  it("unticks one value from all and keeps the rest", () => {
    const selection = new FilterSelection<string>().toggle("a", ["a", "b"]);
    expect([selection.allSelected, selection.contains("a"), selection.contains("b")]).toEqual([false, false, true]);
  });

  it("matches status, direction and agent, and counts open visible tasks", () => {
    let filters = new TaskFilters();
    let rows = taskRows(tasks, filters);
    expect(rows.visible.map(({ id }) => id)).toEqual(["in", "out", "peer"]);
    // The done peer task is visible but not counted.
    expect([rows.incoming, rows.outgoing, rows.peer]).toEqual([1, 1, 0]);
    expect(headerText(rows, 3, false, 0)).toBe("3 tasks  ·  1 incoming  ·  1 sent");

    filters = filters.with({ direction: filters.direction.toggle("outgoing", ["incoming", "outgoing", "peer"]) });
    rows = taskRows(tasks, filters);
    expect(rows.visible.map(({ id }) => id)).toEqual(["in", "peer"]);
    expect(headerText(rows, 3, filters.filtering, 2)).toBe("2 of 3 tasks  ·  1 incoming  ·  0 sent  ·  2 selected");

    filters = filters.clear();
    filters = filters.with({ agent: filters.agent.toggle("bob", ["alice", "bob", "carol"]) });
    // bob -> carol still matches through carol.
    expect(taskRows(tasks, filters).visible.map(({ id }) => id)).toEqual(["out", "peer"]);

    filters = filters.toggleAll();
    expect(filters.filtering).toBe(false);
    filters = filters.toggleAll();
    expect(taskRows(tasks, filters).visible).toEqual([]);
  });

  it("lists agents from sessions and task parties, never the host", () => {
    expect(agentNames([{ name: "Zed" }, { name: "~", host: true }], tasks)).toEqual(["alice", "bob", "carol", "Zed"]);
  });

  it("selects ranges from the anchor and acts on the selection only when the row is in it", () => {
    let selection = new TaskSelection().only(tasks[0]!).range(tasks[2]!, tasks, false);
    expect([...selection.ids]).toEqual(["in", "out", "peer"]);
    selection = selection.toggle(tasks[1]!);
    expect(selection.for(tasks[0]!, tasks).map(({ id }) => id)).toEqual(["in", "peer"]);
    expect(selection.for(tasks[1]!, tasks).map(({ id }) => id)).toEqual(["out"]);
    expect(selection.prune(tasks)).toBe(selection);
    selection = selection.prune([tasks[0]!]);
    expect([...selection.ids]).toEqual(["in"]);
    expect(selection.anchor).toBeNull();
  });
});

describe("task feed", () => {
  const delegated = task({
    id: "t1",
    from: "host",
    to: "alice",
    body: "Do it",
    status: "done",
    createdMs: 1000n,
    updatedMs: 5000n,
    history: [
      { sender: "alice", status: "accepted", timestampMs: 2000n },
      { sender: "alice", status: "accepted", timestampMs: 2500n },
      { sender: "alice", status: "working", note: "on it", timestampMs: 3000n },
      { sender: "alice", status: "done", note: "shipped", timestampMs: 4000n },
    ],
  });

  it("lists updates newest first, skips repeats, and ends with the body", () => {
    const items = buildFeed(null, [delegated], "All");
    expect(items.map(({ message }) => [message.status, message.body])).toEqual([
      ["Task t1 · done", "shipped"],
      ["Task t1 · working", "on it"],
      ["Task t1 · accepted", ""],
      ["Task t1", "Do it"],
    ]);
    expect(items[0]!.taskEntryKey).toBe("t1/update/4000/3");
    expect(buildFeed(null, [delegated], "Status changes").at(-1)!.message.status).toBe("Task t1 · accepted");
    expect(buildFeed(null, [delegated], "Comments")).toEqual([]);
  });

  it("shows a status entry when there is no history", () => {
    const bare = task({ id: "t2", to: "alice", status: "failed", note: "nope", updatedMs: 9000n });
    expect(buildFeed(null, [bare], "Status changes").map(({ message }) => [message.sender, message.status])).toEqual([
      ["alice", "Task t2 · failed"],
    ]);
  });

  it("merges card comments and moves", () => {
    const card = create(BoardCardSchema, {
      id: "c",
      comments: [{ id: 1n, author: "bob", text: "hi", timestampMs: 1500n }],
      activity: [
        { id: 2n, author: "bob", text: "Added to Todo", timestampMs: 1100n },
        { id: 3n, author: "bob", text: "Moved: Todo → Doing", timestampMs: 1300n },
      ],
    });
    const items = buildFeed(card, [], "All");
    expect(items.map(({ message }) => [message.status, message.body])).toEqual([
      ["", "hi"],
      ["Card moved", "Todo → Doing"],
    ]);
    expect(buildFeed(card, [], "Comments")).toHaveLength(1);
  });

  it("formats relative times and the copied dialogue", () => {
    expect(relativeTime(0, 30_000)).toBe("just now");
    expect(relativeTime(0, 60_000)).toBe("1 minute ago");
    expect(relativeTime(0, 3 * 3600_000)).toBe("3 hours ago");
    const text = dialogueText(
      task({
        id: "t",
        from: "host",
        to: "alice",
        body: "Body",
        createdMs: 1n,
        history: [{ sender: "alice", status: "done", note: "ok", timestampMs: 2n }],
      }),
      (ms) => `@${ms}`,
    );
    expect(text).toBe("Message from you  ·  @1\n\nBody\n\ndone  ·  Message from alice  ·  @2\n\nok");
  });
});
