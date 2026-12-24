import { create, fromBinary, type MessageInitShape } from "@bufbuild/protobuf";
import { forEachDiagnostic } from "@codemirror/lint";
import { EditorState, type TransactionSpec } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { FlowsService } from "../src/app/services/flows";
import {
  FlowCheckReplySchema,
  FlowCheckRequestSchema,
  FlowSaveSchema,
  FlowSettingsSchema,
  FlowSourceSchema,
  FlowSummarySchema,
  type FlowTestResult,
} from "../src/protocol/gen/slopworld_pb";
import { diagnosticCounts, lintDiagnostics } from "../src/views/flows/diagnostics";
import { FlowLint, type LintTimers } from "../src/views/flows/flowLint";
import {
  canApprove,
  type DraftEditor,
  draftDiagramShown,
  FlowPage,
  type FlowTexts,
  newerSaved,
  shownDiagnostics,
  shownDiagram,
  shownDiagramHash,
  showsSaved,
} from "../src/views/flows/flowPage";
import { refusal, reply, routedHub } from "./routed-hub";
import { deferred, tick } from "./support";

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
  /** Messages put on screen without a check, newest last. */
  shown: string[][] = [];
  /** What a recheck does in the real editor (its lint adapter checks now). */
  onRecheck: () => void = () => {};
  constructor(readonly page: FlowPage) {}
  texts(): FlowTexts {
    return this.current;
  }
  reset(texts: FlowTexts): void {
    this.current = texts;
  }
  recheck(): void {
    this.rechecks++;
    this.onRecheck();
  }
  showDiagnostics(diagnostics: readonly { message: string }[]): void {
    this.shown.push(diagnostics.map(({ message }) => message));
  }
  type(text: string): void {
    this.current = { ...this.current, text };
    this.page.edited();
  }
}

/** A flow page on a fake daemon whose saved source is `saved`, read on every GET. */
async function openPage(
  first: { text: string; hash: string; fields?: Record<string, unknown> } = { text: "A", hash: "a" },
) {
  const daemon = await routedHub();
  let saved = first;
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

  it("draws the draft's diagram from a check and falls back to the saved one", async () => {
    const { daemon, page, editor, state } = await openPage();
    expect(shownDiagram(state())).toBeUndefined();
    let nodes: { id: string; kind: string; label: string; line: number }[] = [];
    daemon.route("POST /api/flows/check", () => reply(FlowCheckReplySchema, { diagram: { nodes } }));
    editor.type("A2");
    nodes = [{ id: "n0", kind: "function", label: "main", line: 1 }];
    await page.check(editor.texts());
    expect(shownDiagram(state())?.nodes.map(({ label }) => label)).toEqual(["main"]);
    // Runs follow the saved version: no markers on the dirty draft's diagram.
    expect(draftDiagramShown(state())).toBe(true);
    // A check that draws nothing (the source does not parse) shows the saved version's.
    nodes = [];
    await page.check(editor.texts());
    expect(state().diagram).toBeNull();
    expect(draftDiagramShown(state())).toBe(false);
  });

  it("drops the draft's diagram when an undo makes the draft clean, before any recheck", async () => {
    const { daemon, page, editor, state } = await openPage();
    daemon.route("POST /api/flows/check", () =>
      reply(FlowCheckReplySchema, { diagram: { nodes: [{ id: "d", kind: "call", label: "draft", line: 1 }] } }),
    );
    // Edit, check: the dirty draft's diagram shows, and no run is placed on it.
    editor.type("A2");
    await page.check(editor.texts());
    expect(shownDiagramHash(state())).toBeNull();
    // Undo, before the linter checks again: the draft's diagram is not the saved version's.
    editor.type("A");
    expect(state().dirty).toBe(false);
    expect(state().diagram).toBeNull();
    expect(shownDiagram(state())).toBe(state().saved?.diagram);
    expect(shownDiagramHash(state())).toBe("a");
    // A check of the clean text draws the saved version again.
    await page.check(editor.texts());
    expect(shownDiagram(state())?.nodes.map(({ label }) => label)).toEqual(["draft"]);
    expect(shownDiagramHash(state())).toBe("a");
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
    read.resolve(source("A", "a", { reviewHash: "review-a" }));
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
    // The approval names the review hash of the version on screen (with what it loads), so the
    // daemon refuses it once the flow or a loaded file changed; never the entry's own hash.
    const sent = fromBinary(FlowSettingsSchema, daemon.to("PUT /api/flows/p1/deliver/settings")[0]!.body!);
    expect(sent).toMatchObject({ approved: true, approvedHash: "review-a" });
    await page.settings({ mode: "dry_run" });
    const mode = fromBinary(FlowSettingsSchema, daemon.to("PUT /api/flows/p1/deliver/settings")[1]!.body!);
    expect(mode.approvedHash).toBeUndefined();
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

  it("saves tests against the tests the draft started from, and counts a tests-only save as newer", async () => {
    const { daemon, page, editor, state, saveElsewhere } = await openPage({
      text: "A",
      hash: "a",
      fields: { testsHash: "t1" },
    });
    expect(state().baseTestsHash).toBe("t1");
    daemon.route("POST /api/flows", () => source("A2", "a2", { testsHash: "t2" }));
    daemon.route("POST /api/flows/check", () => checked("ok"));
    editor.type("A2");
    await page.save();
    const sent = fromBinary(FlowSaveSchema, daemon.to("POST /api/flows")[0]!.body!);
    expect(sent.baseHash).toBe("a");
    expect(sent.baseTestsHash).toBe("t1");
    expect(state().baseTestsHash).toBe("t2");

    // Another editor saves only the tests: the draft no longer stands on the saved version.
    editor.type("A3");
    await saveElsewhere("A2", "a2", { testsHash: "t3" });
    expect(newerSaved(state())).toBe(true);
  });
});

/** Timers the test fires by hand. */
class Timers implements LintTimers {
  #id = 0;
  readonly pending = new Map<number, () => void>();
  setTimeout(run: () => void): unknown {
    this.pending.set(++this.#id, run);
    return this.#id;
  }
  clearTimeout(timer: unknown): void {
    this.pending.delete(timer as number);
  }
  fire(): void {
    const runs = [...this.pending.values()];
    this.pending.clear();
    for (const run of runs) run();
  }
}

/** An editor's state and dispatch, as the lint adapter sees an `EditorView`. */
function lintTarget(doc: string) {
  return {
    state: EditorState.create({ doc }),
    dispatch(spec: TransactionSpec) {
      this.state = this.state.update(spec).state;
    },
    type(text: string) {
      this.dispatch({ changes: { from: 0, to: this.state.doc.length, insert: text } });
    },
    messages(): string[] {
      const found: string[] = [];
      forEachDiagnostic(this.state, (diagnostic) => found.push(diagnostic.message));
      return found;
    },
  };
}

describe("flow editor linting", () => {
  it("waits for typing to stop, and shows only the newest check for the document it checked", async () => {
    const target = lintTarget("a");
    const timers = new Timers();
    const answers: ((message: string) => void)[] = [];
    const lint = new FlowLint(
      target,
      () =>
        new Promise((resolve) =>
          answers.push((message) => resolve([{ from: 0, to: 1, severity: "warning", message }])),
        ),
      600,
      timers,
    );
    lint.changed();
    lint.changed();
    expect(timers.pending.size).toBe(1);
    timers.fire();
    expect(answers).toHaveLength(1);
    // The document changed while it was checked: the answer is for another text.
    target.type("b");
    answers[0]!("for a");
    await tick();
    expect(target.messages()).toEqual([]);
    lint.now();
    answers[1]!("for b");
    await tick();
    expect(target.messages()).toEqual(["for b"]);
    lint.destroy();
    lint.changed();
    expect(timers.pending.size).toBe(0);
  });

  it("checks the draft again after a reconnect drops a check already under way", async () => {
    const { daemon, page, editor } = await openPage();
    const answers: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("POST /api/flows/check", () => {
      const answer = deferred<Uint8Array>();
      answers.push(answer);
      return answer.promise;
    });
    const target = lintTarget(editor.current.text);
    const timers = new Timers();
    const lint = new FlowLint(
      target,
      async (state) => {
        const found = await page.check({ text: state.doc.toString(), testText: "" });
        return found && lintDiagnostics(state.doc, found, "deliver", "flow");
      },
      600,
      timers,
    );
    editor.onRecheck = () => lint.now();
    lint.changed();
    timers.fire();
    await tick();
    expect(answers).toHaveLength(1);

    // The connection drops with the check in flight; nothing is edited afterwards.
    await daemon.reconnect();
    expect(answers).toHaveLength(2);
    answers[0]!.resolve(checked("from the old connection"));
    await tick();
    expect(target.messages()).toEqual([]);
    answers[1]!.resolve(checked("fresh"));
    await tick();
    expect(target.messages()).toEqual(["fresh"]);
  });
});

describe("flow page tests on save", () => {
  const requests = (daemon: Awaited<ReturnType<typeof openPage>>["daemon"]) =>
    daemon.to("POST /api/flows/check").map(({ body }) => fromBinary(FlowCheckRequestSchema, body!));

  it("tests the texts saved, not what was typed while the save was under way", async () => {
    const { daemon, page, editor, state } = await openPage();
    const save = deferred<Uint8Array>();
    daemon.route("POST /api/flows", () => save.promise);
    daemon.route("POST /api/flows/check", () => checked("ok", [{ name: "test_b", passed: true }]));
    editor.type("B");
    const saving = page.save();
    await tick();
    const savedRevision = state().revision;
    editor.type("C");
    save.resolve(source("B", "b"));
    await saving;
    await tick();
    expect(requests(daemon).map(({ text, runTests }) => [text, runTests])).toEqual([["B", true]]);
    expect(state().tests?.revision).toBe(savedRevision);
    // The results are for B: with C in the editor they read as an earlier draft's.
    expect(state().tests?.revision).not.toBe(state().revision);
  });

  it("drops a draft's diagram when a slow tests-only save makes the editor clean after an undo", async () => {
    const { daemon, page, editor, state } = await openPage();
    const save = deferred<Uint8Array>();
    daemon.route("POST /api/flows", () => save.promise);
    daemon.route("POST /api/flows/check", () =>
      reply(FlowCheckReplySchema, { diagram: { nodes: [{ id: "m", kind: "call", label: "moved", line: 1 }] } }),
    );
    // Save new tests only; the source stays A.
    editor.current = { text: "A", testText: "T2" };
    page.edited();
    const saving = page.save();
    await tick();
    // While it saves: edit the source, lint draws the moved calls, undo the source.
    editor.type("A2");
    await page.check(editor.texts());
    editor.type("A");
    // The tests still differ from the old baseline: still a draft, its diagram shown unmarked.
    expect(state().dirty).toBe(true);
    expect(shownDiagramHash(state())).toBeNull();
    // The save lands for {A, T2}: the editor is clean, and the moved calls are not its diagram.
    save.resolve(
      reply(FlowSourceSchema, {
        summary: summary("b"),
        text: "A",
        testText: "T2",
        diagram: { nodes: [{ id: "s", kind: "call", label: "saved", line: 1 }] },
      }),
    );
    await saving;
    expect(state().dirty).toBe(false);
    expect(shownDiagram(state())?.nodes.map(({ label }) => label)).toEqual(["saved"]);
    expect(shownDiagramHash(state())).toBe("b");
  });

  it("runs the save's tests even with a run in flight, and shows the newer run's results", async () => {
    const { daemon, page, editor, state } = await openPage();
    daemon.route("POST /api/flows", () => source("B", "b"));
    const answers: ReturnType<typeof deferred<Uint8Array>>[] = [];
    daemon.route("POST /api/flows/check", () => {
      const answer = deferred<Uint8Array>();
      answers.push(answer);
      return answer.promise;
    });
    const manual = page.runTests();
    await tick();
    editor.type("B");
    await page.save();
    await tick();
    expect(requests(daemon).map(({ text }) => text)).toEqual(["A", "B"]);
    expect(state().testing).toBe(true);
    answers[1]!.resolve(checked("B", [{ name: "test_saved", passed: true }]));
    await tick();
    answers[0]!.resolve(checked("A", [{ name: "test_before", passed: false }]));
    await manual;
    expect(state().tests?.results.map(({ name }) => name)).toEqual(["test_saved"]);
    expect(state().testing).toBe(false);
  });
});

describe("test diagnostics", () => {
  it("keeps a failing test's diagnostic through the lint-only check a tab switch makes, until an edit", async () => {
    const { daemon, page, editor, state } = await openPage();
    const lint = { severity: "warning", stage: "lint", message: "todo left", line: 1, path: "deliver.star" };
    const failed = {
      severity: "error",
      stage: "test",
      message: "test_lands failed",
      line: 1,
      path: "deliver_test.star",
    };
    daemon.route("POST /api/flows/check", ({ body }) =>
      fromBinary(FlowCheckRequestSchema, body!).runTests
        ? reply(FlowCheckReplySchema, { diagnostics: [lint, failed], tests: [{ name: "test_lands", passed: false }] })
        : reply(FlowCheckReplySchema, { diagnostics: [lint] }),
    );
    editor.current = { text: "A", testText: "def test_lands(): fail()" };
    await page.runTests();
    // The run's diagnostics reach the editor at once, not at the next edit.
    expect(editor.shown.at(-1)).toEqual(["todo left", "test_lands failed"]);
    expect(diagnosticCounts(shownDiagnostics(state()), "deliver").test.errors).toBe(1);

    // Switching to the test file checks without tests; the failure stays beside the tests.
    const target = lintTarget(editor.current.testText);
    const timers = new Timers();
    const linting = new FlowLint(
      target,
      async (doc) => {
        const found = await page.check(editor.texts());
        return found && lintDiagnostics(doc.doc, found, "deliver", "test");
      },
      600,
      timers,
    );
    linting.now();
    await tick();
    expect(target.messages()).toEqual(["test_lands failed"]);
    expect(diagnosticCounts(shownDiagnostics(state()), "deliver").test.errors).toBe(1);

    // An edit retires it: it described other text.
    editor.type("A2");
    expect(shownDiagnostics(state()).map(({ message }) => message)).toEqual(["todo left"]);
  });
});
