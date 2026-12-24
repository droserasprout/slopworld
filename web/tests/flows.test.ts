import { create, fromBinary, type MessageInitShape } from "@bufbuild/protobuf";
import { Text } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import {
  FlowConflict,
  FlowExists,
  FlowsService,
  flowMode,
  flowNameError,
  flowsByProject,
  modeBlocked,
  newFlowSave,
} from "../src/app/services/flows";
import {
  AckSchema,
  FlowCheckReplySchema,
  FlowCheckRequestSchema,
  FlowDiagnosticSchema,
  FlowSaveSchema,
  FlowSourceSchema,
  FlowSummarySchema,
  FlowsReplySchema,
} from "../src/protocol/gen/slopworld_pb";
import { diagnosticCounts, lintDiagnostics, toLintDiagnostic } from "../src/views/flows/diagnostics";
import { refusal, reply, routedHub } from "./routed-hub";
import { deferred, tick } from "./support";

const summary = (name: string, fields: Record<string, unknown> = {}) =>
  create(FlowSummarySchema, {
    project: "p1",
    name,
    mode: "off",
    valid: true,
    hash: `h-${name}`,
    ...fields,
  } as MessageInitShape<typeof FlowSummarySchema>);

describe("flows service", () => {
  it("reads the list conditionally and keeps the held list when the daemon says unchanged", async () => {
    const daemon = await routedHub();
    let revision = "1";
    daemon.route("GET /api/flows", ({ query }) =>
      query.get("since") === revision
        ? reply(FlowsReplySchema, { unchanged: true, revision })
        : reply(FlowsReplySchema, { flows: [summary("deliver")], revision }),
    );
    const flows = new FlowsService(daemon.hub);
    flows.watch();
    await tick();
    const first = flows.list.value.get();
    expect(first?.flows.map(({ name }) => name)).toEqual(["deliver"]);
    expect(daemon.to("GET /api/flows")[0]!.query.get("since")).toBeNull();
    expect(daemon.to("GET /api/flows")[0]!.caller).toBe("host");

    // A push only invalidates: the read sends the held revision and keeps the same value.
    daemon.push({ case: "flows", value: { projects: ["p1"] } });
    await tick();
    expect(daemon.to("GET /api/flows")[1]!.query.get("since")).toBe("1");
    expect(flows.list.value.get()).toBe(first);

    // Run changes move counts in the summaries.
    revision = "2";
    daemon.push({ case: "runs", value: { runs: ["r1"] } });
    await tick();
    expect(daemon.to("GET /api/flows")).toHaveLength(3);
    expect(flows.list.value.get()?.revision).toBe("2");
  });

  it("surfaces a failed list read as an error and recovers on the next push", async () => {
    const daemon = await routedHub();
    let failing = true;
    daemon.route("GET /api/flows", () => {
      if (failing) throw refusal(501, "Listing flows is not implemented yet");
      return reply(FlowsReplySchema, { flows: [summary("deliver")], revision: "1" });
    });
    const flows = new FlowsService(daemon.hub);
    flows.watch();
    await tick();
    expect(flows.list.error.get()).toBe("Listing flows is not implemented yet");
    expect(flows.list.value.get()).toBeNull();
    failing = false;
    daemon.push({ case: "flows", value: { projects: [] } });
    await tick();
    expect(flows.list.error.get()).toBeNull();
    expect(flows.list.value.get()?.flows).toHaveLength(1);
  });

  it("drops a list read from a replaced connection and reads again without the old revision", async () => {
    const daemon = await routedHub();
    const reads: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("GET /api/flows", () => {
      const read = deferred<Uint8Array>();
      reads.push(read);
      return read.promise;
    });
    const flows = new FlowsService(daemon.hub);
    flows.watch();
    await tick();
    await daemon.reconnect();
    expect(reads).toHaveLength(2);
    reads[0]!.resolve(reply(FlowsReplySchema, { flows: [summary("stale")], revision: "1" }));
    await tick();
    expect(flows.list.value.get()).toBeNull();
    reads[1]!.resolve(reply(FlowsReplySchema, { flows: [summary("fresh")], revision: "1" }));
    await tick();
    expect(flows.list.value.get()?.flows.map(({ name }) => name)).toEqual(["fresh"]);
  });

  it("reads a held source again only when a push names its project", async () => {
    const daemon = await routedHub();
    let text = "one";
    daemon.route("GET /api/flows/p1/deliver", () => reply(FlowSourceSchema, { summary: summary("deliver"), text }));
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    expect(held.value.get()?.text).toBe("one");
    text = "two";
    daemon.push({ case: "flows", value: { projects: ["p2"] } });
    await tick();
    expect(daemon.to("GET /api/flows/p1/deliver")).toHaveLength(1);
    daemon.push({ case: "flows", value: { projects: ["p1"] } });
    await tick();
    expect(held.value.get()?.text).toBe("two");

    // Released twice: the second release is a no-op, and pushes stop reading.
    held.release();
    held.release();
    daemon.push({ case: "flows", value: { projects: [] } });
    await tick();
    expect(daemon.to("GET /api/flows/p1/deliver")).toHaveLength(2);
  });

  it("saves with the base hash, publishes the reply and turns a 409 into a conflict", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/flows", () => reply(FlowsReplySchema, { revision: "1" }));
    daemon.route("GET /api/flows/p1/deliver", () =>
      reply(FlowSourceSchema, { summary: summary("deliver", { hash: "a" }), text: "old" }),
    );
    let stale = false;
    daemon.route("POST /api/flows", ({ body }) => {
      if (stale) throw refusal(409, "flow changed since a");
      const save = fromBinary(FlowSaveSchema, body!);
      return reply(FlowSourceSchema, { summary: summary(save.name, { hash: "b" }), text: save.text });
    });
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    const saved = await flows.save({ project: "p1", name: "deliver", text: "new", baseHash: "a" });
    expect(saved.summary?.hash).toBe("b");
    expect(fromBinary(FlowSaveSchema, daemon.to("POST /api/flows")[0]!.body!).baseHash).toBe("a");
    expect(held.value.get()?.text).toBe("new");
    // The list reads again: run counts and validity may have moved.
    expect(daemon.to("GET /api/flows")).toHaveLength(1);

    stale = true;
    await expect(flows.save({ project: "p1", name: "deliver", text: "x", baseHash: "a" })).rejects.toBeInstanceOf(
      FlowConflict,
    );
    expect(held.value.get()?.text).toBe("new");
  });

  it("refuses to save offline and keeps a reply from a replaced connection out of the held source", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/flows/p1/deliver", () =>
      reply(FlowSourceSchema, { summary: summary("deliver"), text: "held" }),
    );
    const answer = deferred<Uint8Array>();
    daemon.route("POST /api/flows", () => answer.promise);
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    const saving = flows.save({ project: "p1", name: "deliver", text: "late" });
    await tick();
    await daemon.reconnect();
    answer.resolve(reply(FlowSourceSchema, { summary: summary("deliver"), text: "late" }));
    await expect(saving).rejects.toThrow();
    expect(held.value.get()?.text).toBe("held");
  });

  it("never pairs a settings reply with another version's text: an external save reads the source again", async () => {
    const daemon = await routedHub();
    let saved = { text: "A", hash: "a", mode: "off" };
    daemon.route("GET /api/flows/p1/deliver", () =>
      reply(FlowSourceSchema, {
        summary: summary("deliver", { hash: saved.hash, mode: saved.mode }),
        text: saved.text,
      }),
    );
    daemon.route("PUT /api/flows/p1/deliver/settings", () => {
      saved.mode = "on";
      return reply(FlowSummarySchema, summary("deliver", { mode: "on", hash: saved.hash }));
    });
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    expect(held.value.get()?.summary?.hash).toBe("a");

    // Another writer saves B; the settings reply describes B before any push arrives.
    saved = { text: "B", hash: "b", mode: "off" };
    await flows.settings("p1", "deliver", { mode: "on" });
    expect(held.value.get()?.summary?.hash).toBe("a");
    expect(held.value.get()?.text).toBe("A");
    await tick();
    expect(held.value.get()?.text).toBe("B");
    expect(held.value.get()?.summary?.hash).toBe("b");
    expect(held.value.get()?.summary?.mode).toBe("on");
  });

  it("leaves a source read in flight alone when settings answer", async () => {
    const daemon = await routedHub();
    const reads: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("GET /api/flows/p1/deliver", () => {
      const read = deferred<Uint8Array>();
      reads.push(read);
      return read.promise;
    });
    daemon.route("PUT /api/flows/p1/deliver/settings", () =>
      reply(FlowSummarySchema, summary("deliver", { mode: "on", hash: "a" })),
    );
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    reads[0]!.resolve(reply(FlowSourceSchema, { summary: summary("deliver", { hash: "a" }), text: "A" }));
    await tick();
    // A push starts a read that will bring C.
    daemon.push({ case: "flows", value: { projects: ["p1"] } });
    await tick();
    await flows.settings("p1", "deliver", { mode: "on" });
    reads[1]!.resolve(reply(FlowSourceSchema, { summary: summary("deliver", { hash: "c" }), text: "C" }));
    await tick();
    expect(held.value.get()?.text).toBe("C");
  });

  it("creates only: a save without a base hash for an existing flow is refused, never a replace", async () => {
    const daemon = await routedHub();
    daemon.route("POST /api/flows", ({ body }) => {
      if (!fromBinary(FlowSaveSchema, body!).baseHash) throw refusal(409, "flow deliver exists");
      return reply(FlowSourceSchema);
    });
    const flows = new FlowsService(daemon.hub);
    const refused = await flows.save({ project: "p1", name: "deliver", text: "x" }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(FlowExists);
    expect((refused as Error).message).toBe("A flow named deliver already exists in this project.");
    expect(daemon.to("POST /api/flows")).toHaveLength(1);
  });

  it("reloads a source: publishes a fresh read, and throws when the read fails", async () => {
    const daemon = await routedHub();
    let text = "one";
    let failing = false;
    daemon.route("GET /api/flows/p1/deliver", () => {
      if (failing) throw refusal(500, "disk gone");
      return reply(FlowSourceSchema, { summary: summary("deliver"), text });
    });
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    text = "two";
    expect((await flows.reload("p1", "deliver")).text).toBe("two");
    expect(held.value.get()?.text).toBe("two");
    failing = true;
    await expect(flows.reload("p1", "deliver")).rejects.toThrow("disk gone");
    expect(held.value.get()?.text).toBe("two");
  });

  it("publishes changed settings into a held source", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/flows/p1/deliver", () =>
      reply(FlowSourceSchema, { summary: summary("deliver"), text: "t" }),
    );
    daemon.route("PUT /api/flows/p1/deliver/settings", () =>
      reply(FlowSummarySchema, summary("deliver", { mode: "on" })),
    );
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    await flows.settings("p1", "deliver", { mode: "on" });
    expect(held.value.get()?.summary?.mode).toBe("on");
    expect(held.value.get()?.text).toBe("t");
  });

  it("deletes a flow, then reads the list and a source still held again", async () => {
    const daemon = await routedHub();
    let gone = false;
    daemon.route("GET /api/flows", () => reply(FlowsReplySchema, { flows: gone ? [] : [summary("deliver")] }));
    daemon.route("GET /api/flows/p1/deliver", () =>
      gone
        ? Promise.reject(refusal(404, "No flow `deliver`."))
        : reply(FlowSourceSchema, { summary: summary("deliver"), text: "t" }),
    );
    daemon.route("DELETE /api/flows/p1/deliver", () => {
      gone = true;
      return reply(AckSchema, { ok: true });
    });
    const flows = new FlowsService(daemon.hub);
    flows.watch();
    const held = flows.watchSource("p1", "deliver");
    await tick();
    await flows.remove("p1", "deliver");
    await tick();
    expect(daemon.to("DELETE /api/flows/p1/deliver")[0]!.caller).toBe("host");
    expect(flows.list.value.get()?.flows).toEqual([]);
    expect(held.error.get()).toContain("No flow");
    expect(held.value.get()?.text).toBe("t");
  });

  it("passes a refused delete on and keeps the held source", async () => {
    const daemon = await routedHub();
    daemon.route("GET /api/flows/p1/deliver", () =>
      reply(FlowSourceSchema, { summary: summary("deliver"), text: "t" }),
    );
    daemon.route("DELETE /api/flows/p1/deliver", () => Promise.reject(refusal(409, "Flow `deliver` has live run r1")));
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    await expect(flows.remove("p1", "deliver")).rejects.toThrow("live run r1");
    expect(held.value.get()?.text).toBe("t");
    expect(held.error.get()).toBeNull();
  });

  it("checks unsaved text without touching held state", async () => {
    const daemon = await routedHub();
    daemon.route("POST /api/flows/check", ({ body }) => {
      const request = fromBinary(FlowCheckRequestSchema, body!);
      return reply(FlowCheckReplySchema, {
        diagnostics: [{ severity: "error", stage: "syntax", message: request.text, line: 1, column: 1 }],
      });
    });
    const flows = new FlowsService(daemon.hub);
    const result = await flows.check({ project: "p1", name: "deliver", text: "oops", runTests: true });
    expect(result.diagnostics[0]!.message).toBe("oops");
    expect(fromBinary(FlowCheckRequestSchema, daemon.to("POST /api/flows/check")[0]!.body!).runTests).toBe(true);
  });
});

describe("flow rules", () => {
  it("copies a template's text and tests into a new flow, else starts a minimal one", () => {
    const template = {
      name: "deliver",
      description: "d",
      text: "flow(name='Deliver')",
      testText: "def test_x(): pass",
    };
    expect(newFlowSave("p1", "ship", template as never)).toEqual({
      project: "p1",
      name: "ship",
      text: "flow(name='Deliver')",
      testText: "def test_x(): pass",
    });
    expect(newFlowSave("p1", "ship", { ...template, testText: "" } as never).testText).toBeUndefined();
    const empty = newFlowSave("p1", "ship", undefined);
    expect(empty.testText).toBeUndefined();
    expect(empty.text).toContain('name="ship"');
  });

  it("says why a mode is out of reach", () => {
    expect(modeBlocked(summary("a"), "off")).toBeNull();
    expect(modeBlocked(summary("a", { valid: false }), "off")).toBeNull();
    expect(modeBlocked(summary("a", { valid: false }), "dry_run")).toMatch(/invalid/);
    expect(modeBlocked(summary("a", { approval: "pending" }), "dry_run")).toBeNull();
    expect(modeBlocked(summary("a", { approval: "pending" }), "on")).toMatch(/Approve/);
    expect(modeBlocked(summary("a", { approval: "approved" }), "on")).toBeNull();
    expect(flowMode("dry_run")).toBe("dry_run");
    expect(flowMode("bogus")).toBe("off");
  });

  it("validates new flow names", () => {
    expect(flowNameError("deliver")).toBeNull();
    expect(flowNameError("")).toMatch(/Name/);
    expect(flowNameError("Deliver")).toMatch(/lowercase/);
    expect(flowNameError("-x")).toMatch(/lowercase/);
    expect(flowNameError("deliver_test")).toMatch(/test/);
    expect(flowNameError("deliver", ["deliver"])).toMatch(/already/);
  });

  it("groups flows by project in listed order, names sorted", () => {
    const groups = flowsByProject([summary("b"), summary("x", { project: "p2" }), summary("a")]);
    expect(groups.map(({ project, flows }) => [project, flows.map(({ name }) => name)])).toEqual([
      ["p1", ["a", "b"]],
      ["p2", ["x"]],
    ]);
  });
});

describe("flow diagnostics in the editor", () => {
  const doc = Text.of(["def main():", "    x = 1", "    return y"]);
  const diagnostic = (fields: Parameters<typeof create<typeof FlowDiagnosticSchema>>[1]) =>
    create(FlowDiagnosticSchema, { severity: "error", stage: "types", message: "m", ...fields });

  it("maps 1-based lines and columns with an exclusive end onto document offsets", () => {
    // `y` on line 3: columns 12..13.
    expect(toLintDiagnostic(doc, diagnostic({ line: 3, column: 12, endLine: 3, endColumn: 13 }))).toMatchObject({
      from: 22 + 11,
      to: 22 + 12,
      severity: "error",
      source: "types",
    });
    // Across lines.
    expect(toLintDiagnostic(doc, diagnostic({ line: 1, column: 5, endLine: 2, endColumn: 6 }))).toMatchObject({
      from: 4,
      to: 12 + 5,
    });
  });

  it("marks a whole line without a column, one character without an end, the start without a line", () => {
    expect(toLintDiagnostic(doc, diagnostic({ line: 2 }))).toMatchObject({ from: 12, to: 21 });
    expect(toLintDiagnostic(doc, diagnostic({ line: 2, column: 5 }))).toMatchObject({ from: 16, to: 17 });
    expect(toLintDiagnostic(doc, diagnostic({}))).toMatchObject({ from: 0, to: 0 });
  });

  it("clamps positions past the text instead of throwing", () => {
    expect(toLintDiagnostic(doc, diagnostic({ line: 9, column: 40, endLine: 12, endColumn: 2 }))).toMatchObject({
      from: doc.length,
      to: doc.length,
    });
    expect(toLintDiagnostic(doc, diagnostic({ line: 1, column: 99 }))).toMatchObject({ from: 11, to: 11 });
  });

  it("names severities and codes, and keeps each file's diagnostics apart", () => {
    const mixed = [
      diagnostic({ line: 1, code: "unused-variable", severity: "warning", path: "deliver.star" }),
      diagnostic({ line: 1, stage: "test", path: "deliver_test.star" }),
      diagnostic({ line: 1, severity: "note" }),
    ];
    expect(lintDiagnostics(doc, mixed, "deliver", "flow").map(({ severity, message }) => [severity, message])).toEqual([
      ["warning", "m (unused-variable)"],
      ["info", "m"],
    ]);
    expect(lintDiagnostics(doc, mixed, "deliver", "test").map(({ source }) => source)).toEqual(["test"]);
    expect(diagnosticCounts(mixed, "deliver")).toEqual({
      flow: { errors: 0, warnings: 1 },
      test: { errors: 1, warnings: 0 },
    });
  });
});

describe("flow source operation order", () => {
  /** A held source whose reads answer in the order the test resolves them. */
  async function heldSource() {
    const daemon = await routedHub();
    const reads: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("GET /api/flows/p1/deliver", () => {
      const read = deferred<Uint8Array>();
      reads.push(read);
      return read.promise;
    });
    const flows = new FlowsService(daemon.hub);
    const held = flows.watchSource("p1", "deliver");
    await tick();
    reads[0]!.resolve(source("A", "a"));
    await tick();
    return { daemon, flows, held, reads };
  }
  const source = (text: string, hash: string, fields: Record<string, unknown> = {}) =>
    reply(FlowSourceSchema, { summary: summary("deliver", { hash, ...fields }), text });

  it("never lets a delayed reload publish over a later save, nor return the older text", async () => {
    const { daemon, flows, held, reads } = await heldSource();
    const save = deferred<Uint8Array>();
    daemon.route("POST /api/flows", () => save.promise);
    const reloading = flows.reload("p1", "deliver");
    await tick();
    const saving = flows.save({ project: "p1", name: "deliver", text: "B", baseHash: "a" });
    await tick();
    save.resolve(source("B", "b"));
    await saving;
    expect(held.value.get()?.text).toBe("B");
    // The reload's read was served before the save: it lands last and loses.
    reads[1]!.resolve(source("A", "a"));
    expect((await reloading).text).toBe("B");
    expect(held.value.get()?.text).toBe("B");
  });

  it("reads again instead of publishing a save that a push overtook", async () => {
    const { daemon, flows, held, reads } = await heldSource();
    const save = deferred<Uint8Array>();
    daemon.route("POST /api/flows", () => save.promise);
    const saving = flows.save({ project: "p1", name: "deliver", text: "B", baseHash: "a" });
    await tick();
    // Someone saved C after B; its push arrives before the save's reply.
    daemon.push({ case: "flows", value: { projects: ["p1"] } });
    await tick();
    reads[1]!.resolve(source("C", "c"));
    await tick();
    save.resolve(source("B", "b"));
    expect((await saving).summary?.hash).toBe("b");
    expect(held.value.get()?.text).toBe("C");
    await tick();
    expect(reads).toHaveLength(3);
    reads[2]!.resolve(source("C", "c"));
    await tick();
    expect(held.value.get()?.text).toBe("C");
  });

  it("orders settings changes of the same text by when they started, not by hash", async () => {
    const { daemon, flows, held, reads } = await heldSource();
    const answers: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("PUT /api/flows/p1/deliver/settings", () => {
      const answer = deferred<Uint8Array>();
      answers.push(answer);
      return answer.promise;
    });
    const first = flows.settings("p1", "deliver", { mode: "on" });
    await tick();
    const second = flows.settings("p1", "deliver", { mode: "dry_run" });
    await tick();
    // The later change answers first and publishes; the earlier one, landing last, reads again.
    answers[1]!.resolve(reply(FlowSummarySchema, summary("deliver", { hash: "a", mode: "dry_run" })));
    await second;
    expect(held.value.get()?.summary?.mode).toBe("dry_run");
    answers[0]!.resolve(reply(FlowSummarySchema, summary("deliver", { hash: "a", mode: "on" })));
    await first;
    expect(held.value.get()?.summary?.mode).toBe("dry_run");
    expect(reads).toHaveLength(2);
    reads[1]!.resolve(source("A", "a", { mode: "dry_run" }));
    await tick();
    expect(held.value.get()?.summary?.mode).toBe("dry_run");
  });

  it("keeps a reply from a replaced connection out, even with nothing else started", async () => {
    const { daemon, flows, held } = await heldSource();
    const answer = deferred<Uint8Array>();
    daemon.route("PUT /api/flows/p1/deliver/settings", () => answer.promise);
    const changing = flows.settings("p1", "deliver", { mode: "on" });
    await tick();
    await daemon.reconnect();
    answer.resolve(reply(FlowSummarySchema, summary("deliver", { hash: "a", mode: "on" })));
    await expect(changing).rejects.toThrow();
    expect(held.value.get()?.summary?.mode).toBe("off");
  });
});
