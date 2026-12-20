import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { FlowsService } from "../src/app/services/flows";
import {
  FlowCheckReplySchema,
  FlowSourceSchema,
  FlowSummarySchema,
  type FlowTestResult,
} from "../src/protocol/gen/slopworld_pb";
import {
  canApprove,
  type DraftEditor,
  FlowPage,
  type FlowTexts,
  newerSaved,
  showsSaved,
} from "../src/views/flows/flowPage";
import { deferred, refusal, reply, routedHub, tick } from "./routed-hub";

const summary = (hash: string, fields: Record<string, unknown> = {}) =>
  create(FlowSummarySchema, {
    project: "p1",
    name: "deliver",
    mode: "off",
    valid: true,
    approval: "pending",
    hash,
    ...fields,
  } as MessageInitShape<typeof FlowSummarySchema>);

const source = (text: string, hash: string, fields: Record<string, unknown> = {}) =>
  reply(FlowSourceSchema, { summary: summary(hash, fields), text, testText: "" });

const checked = (message: string, tests: Partial<FlowTestResult>[] = []) =>
  reply(FlowCheckReplySchema, {
    diagnostics: [{ severity: "warning", stage: "lint", message, line: 1 }],
    tests: tests as MessageInitShape<typeof FlowCheckReplySchema>["tests"],
  });

/** The editor as the page sees it: typing reports an edit, a reset does not. */
class FakeEditor implements DraftEditor {
  current: FlowTexts = { text: "", testText: "" };
  rechecks = 0;
  constructor(readonly page: FlowPage) {}
  texts(): FlowTexts {
    return this.current;
  }
  reset(texts: FlowTexts): void {
    this.current = texts;
  }
  recheck(): void {
    this.rechecks++;
  }
  type(text: string): void {
    this.current = { ...this.current, text };
    this.page.edited();
  }
}

/** A flow page on a fake daemon whose saved source is `saved`, read on every GET. */
async function openPage(first = { text: "A", hash: "a" }) {
  const daemon = await routedHub();
  let saved: { text: string; hash: string; fields?: Record<string, unknown> } = first;
  let readFailure: string | null = null;
  daemon.route("GET /api/flows/p1/deliver", () => {
    if (readFailure) throw refusal(500, readFailure);
    return source(saved.text, saved.hash, saved.fields);
  });
  const flows = new FlowsService(daemon.hub);
  const page = new FlowPage(flows, daemon.hub, "p1", "deliver");
  page.start();
  await tick();
  const editor = new FakeEditor(page);
  page.attach(editor);
  return {
    daemon,
    page,
    editor,
    state: () => page.state.get(),
    /** Another writer saves: the daemon holds `text` and pushes. */
    async saveElsewhere(text: string, hash: string, fields?: Record<string, unknown>) {
      saved = { text, hash, fields };
      daemon.push({ case: "flows", value: { projects: ["p1"] } });
      await tick();
    },
    /** The daemon holds `text`, without a push (as another daemon would). */
    holds(text: string, hash: string) {
      saved = { text, hash };
    },
    failReads(message: string | null) {
      readFailure = message;
    },
  };
}

describe("flow page draft", () => {
  it("takes a saved version that arrived under a draft once an undo makes the draft clean", async () => {
    const { editor, state, saveElsewhere } = await openPage();
    expect(editor.current.text).toBe("A");
    editor.type("A2");
    await saveElsewhere("B", "b");
    // The draft stays; the newer saved version is announced, and approval is off.
    expect(editor.current.text).toBe("A2");
    expect(newerSaved(state())).toBe(true);
    expect(canApprove(state())).toBe(false);
    // Undo back to A: the draft is clean, so the editor takes B at once.
    editor.type("A");
    expect(editor.current.text).toBe("B");
    expect(state().baseHash).toBe("b");
    expect(newerSaved(state())).toBe(false);
    expect(canApprove(state())).toBe(true);
  });

  it("follows saved versions while clean, and never adopts while a read is failing", async () => {
    const { editor, state, saveElsewhere, failReads } = await openPage();
    await saveElsewhere("B", "b");
    expect(editor.current.text).toBe("B");
    failReads("disk gone");
    await saveElsewhere("C", "c");
    expect(state().loadError).toBe("disk gone");
    expect(editor.current.text).toBe("B");
    expect(showsSaved(state())).toBe(false);
    failReads(null);
    await saveElsewhere("C", "c");
    expect(state().loadError).toBeNull();
    expect(editor.current.text).toBe("C");
  });

  it("offers approval only for a loaded, current, unchanged pending version", async () => {
    const daemon = await routedHub();
    const read = deferred<Uint8Array>();
    daemon.route("GET /api/flows/p1/deliver", () => read.promise);
    daemon.route("PUT /api/flows/p1/deliver/settings", () => reply(FlowSummarySchema, summary("a")));
    const page = new FlowPage(new FlowsService(daemon.hub), daemon.hub, "p1", "deliver");
    page.start();
    await tick();
    // Nothing loaded, no editor: nothing to approve.
    expect(canApprove(page.state.get())).toBe(false);
    await page.settings({ approved: true });
    read.resolve(source("A", "a"));
    await tick();
    expect(canApprove(page.state.get())).toBe(false);
    const editor = new FakeEditor(page);
    page.attach(editor);
    expect(canApprove(page.state.get())).toBe(true);
    editor.type("A2");
    expect(canApprove(page.state.get())).toBe(false);
    await page.settings({ approved: true });
    expect(daemon.to("PUT /api/flows/p1/deliver/settings")).toHaveLength(0);
    editor.type("A");
    await page.settings({ approved: true });
    expect(daemon.to("PUT /api/flows/p1/deliver/settings")).toHaveLength(1);
  });

  it("keeps a clean editor on the new daemon's source and a draft inert after a switch", async () => {
    const { daemon, page, editor, state, holds } = await openPage();
    holds("D", "d");
    await daemon.switchDaemon(2);
    expect(editor.current.text).toBe("D");
    expect(state().stale).toBe(false);
    expect(state().baseHash).toBe("d");

    editor.type("mine");
    holds("E", "e");
    await daemon.switchDaemon(3);
    expect(state().stale).toBe(true);
    expect(editor.current.text).toBe("mine");
    expect(await page.check(editor.texts())).toBeNull();
    await page.save();
    expect(daemon.to("POST /api/flows/check")).toHaveLength(0);
    expect(daemon.to("POST /api/flows")).toHaveLength(0);
    page.discardDraft();
    expect(state().stale).toBe(false);
    expect(editor.current.text).toBe("E");
  });

  it("keeps the draft when a reload fails, and when the draft changed while it loaded", async () => {
    const { daemon, page, editor, state, failReads } = await openPage();
    editor.type("mine");
    failReads("disk gone");
    await page.reload();
    expect(editor.current.text).toBe("mine");
    expect(state().error).toBe("Could not load the saved version: disk gone");

    failReads(null);
    const read = deferred<Uint8Array>();
    daemon.route("GET /api/flows/p1/deliver", () => read.promise);
    const reloading = page.reload();
    await tick();
    editor.type("mine, more");
    read.resolve(source("A", "a"));
    await reloading;
    expect(editor.current.text).toBe("mine, more");
    expect(state().error).toMatch(/draft changed/);
  });
});

describe("flow page replies", () => {
  it("never lets a late failure replace a newer success, nor an older success a newer one", async () => {
    const { daemon, page, editor, state } = await openPage();
    const answers: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("POST /api/flows/check", () => {
      const answer = deferred<Uint8Array>();
      answers.push(answer);
      return answer.promise;
    });
    const older = page.check(editor.texts());
    const newer = page.check(editor.texts());
    await tick();
    answers[1]!.resolve(checked("newer"));
    await newer;
    answers[0]!.reject(refusal(500, "older failed"));
    await older;
    expect(state().checkError).toBeNull();
    expect(state().diagnostics.map(({ message }) => message)).toEqual(["newer"]);

    const third = page.check(editor.texts());
    const fourth = page.check(editor.texts());
    await tick();
    answers[3]!.reject(refusal(500, "newest failed"));
    await fourth;
    answers[2]!.resolve(checked("older success"));
    await third;
    expect(state().checkError).toBe("newest failed");
    expect(state().diagnostics.map(({ message }) => message)).toEqual(["newer"]);
  });

  it("drops a reply from before a same-daemon reconnect and checks the draft again", async () => {
    const { daemon, page, editor, state } = await openPage();
    const answer = deferred<Uint8Array>();
    daemon.route("POST /api/flows/check", () => answer.promise);
    const checking = page.check(editor.texts());
    await tick();
    await daemon.reconnect();
    expect(editor.rechecks).toBe(1);
    answer.resolve(checked("from the old connection"));
    await checking;
    expect(state().diagnostics).toEqual([]);
  });

  it("drops a check for an earlier draft, and marks test results for one", async () => {
    const { daemon, page, editor, state } = await openPage();
    const answers: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("POST /api/flows/check", () => {
      const answer = deferred<Uint8Array>();
      answers.push(answer);
      return answer.promise;
    });
    const testing = page.runTests();
    await tick();
    const revision = state().revision;
    editor.type("A2");
    answers[0]!.resolve(checked("for A", [{ name: "test_a", passed: true }]));
    await testing;
    expect(state().diagnostics).toEqual([]);
    expect(state().tests?.results.map(({ name }) => name)).toEqual(["test_a"]);
    expect(state().tests?.revision).toBe(revision);
    expect(state().tests?.revision).not.toBe(state().revision);

    // A failed run is shown, but never over a newer run's results.
    const failing = page.runTests();
    await tick();
    answers[1]!.reject(refusal(500, "runner crashed"));
    await failing;
    expect(state().testError).toBe("runner crashed");
  });

  it("saves against the version the draft started from and follows its reply", async () => {
    const { daemon, page, editor, state } = await openPage();
    daemon.route("POST /api/flows", () => source("A2", "a2"));
    daemon.route("POST /api/flows/check", () => checked("ok"));
    editor.type("A2");
    await page.save();
    expect(state().dirty).toBe(false);
    expect(state().baseHash).toBe("a2");
    expect(state().saved?.text).toBe("A2");
    expect(editor.current.text).toBe("A2");
  });
});
