//! One flow page's state: the saved source it follows, the editor's draft against that source,
//! and which daemon replies may still publish into the page.
//!
//! `FlowsService` owns the saved source and orders the operations that publish into it; this
//! model owns the draft (the editor's text, its baseline and base hash) and the replies about
//! the draft. The page component (`FlowView.tsx`) only mounts the editor and renders `state`.
//!
//! Rules:
//! - The editor takes a saved version whenever there is no draft: on load, when a push or save
//!   brings a newer one, and the moment an edit (or undo) makes the draft clean again. Never
//!   while a save runs, a read of the source is under way, or that read failed.
//! - A draft belongs to the daemon its text came from (`stale` on another): nothing is sent for
//!   it until the user discards it, and a clean editor takes the new daemon's source.
//! - A save's test run checks the texts saved, not whatever the editor holds when it answers.
//! - Every check, test run and save carries a ticket: connection generation, daemon, draft
//!   revision, adoption epoch and a sequence of its kind. Its success and its failure publish
//!   only while the ticket is current and newer than what is shown, so a late reply (from an
//!   old connection, an earlier draft or an overtaken request) never replaces a newer one.
//! - A clean editor shows no diagram but the saved text's: whenever the editor becomes clean (an
//!   undo, a save), a check's diagram of other text goes in the same update.
//! - Approval acts on what the daemon holds: it is offered only for a loaded, current saved
//!   version that the editor shows unchanged.

import type { FlowsService, HeldFlow } from "../../app/services/flows";
import { FlowConflict, FlowExists } from "../../app/services/flows";
import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import type {
  FlowDiagnostic,
  FlowDiagram,
  FlowSource,
  FlowSummary,
  FlowTestResult,
} from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";

export interface FlowTexts {
  readonly text: string;
  readonly testText: string;
}

/** What the page needs of the editor. */
export interface DraftEditor {
  texts(): FlowTexts;
  /** Replace both files with saved text, without reporting an edit. */
  reset(texts: FlowTexts): void;
  /** Check the draft again now. */
  recheck(): void;
  /** Show these diagnostics in the file on screen now, without checking. */
  showDiagnostics(diagnostics: readonly FlowDiagnostic[]): void;
}

interface TestRun {
  readonly results: readonly FlowTestResult[];
  /** The draft revision the run tested. */
  readonly revision: number;
}

export interface FlowPageState {
  /** The daemon's saved version, as `FlowsService` holds it. */
  readonly saved: FlowSource | null;
  readonly loading: boolean;
  /** The last read of the saved version failed; `saved` may be older than the daemon's. */
  readonly loadError: string | null;
  readonly attached: boolean;
  /** The editor's text came from a daemon the client no longer talks to. */
  readonly stale: boolean;
  readonly dirty: boolean;
  /** Bumped by every edit and every adoption: replies name the revision they answer. */
  readonly revision: number;
  /** The saved version the draft started from; a save sends it. */
  readonly baseHash: string;
  /** The saved tests the draft started from (`tests_hash`, empty for none); a save sends it. */
  readonly baseTestsHash: string;
  /** The last save was refused: the flow changed elsewhere, or (creating) exists. */
  readonly conflict: boolean;
  readonly error: string | null;
  readonly checkError: string | null;
  readonly testError: string | null;
  /** The latest check's diagnostics: every stage but `test`. */
  readonly diagnostics: readonly FlowDiagnostic[];
  /** Failing tests' diagnostics (stage `test`), for the draft revision their run tested. */
  readonly testDiagnostics: { readonly list: readonly FlowDiagnostic[]; readonly revision: number } | null;
  readonly tests: TestRun | null;
  /** The latest check's diagram of the draft; null until a check drew one (the saved one shows). */
  readonly diagram: FlowDiagram | null;
  readonly testing: boolean;
  readonly saving: boolean;
  readonly reloading: boolean;
  readonly settingsBusy: boolean;
}

const INITIAL: FlowPageState = {
  saved: null,
  loading: false,
  loadError: null,
  attached: false,
  stale: false,
  dirty: false,
  revision: 0,
  baseHash: "",
  baseTestsHash: "",
  conflict: false,
  error: null,
  checkError: null,
  testError: null,
  diagnostics: [],
  testDiagnostics: null,
  tests: null,
  diagram: null,
  testing: false,
  saving: false,
  reloading: false,
  settingsBusy: false,
};

const isTestStage = (diagnostic: FlowDiagnostic) => diagnostic.stage === "test";
const checkStages = (diagnostics: readonly FlowDiagnostic[]) => diagnostics.filter((each) => !isTestStage(each));
const testStage = (diagnostics: readonly FlowDiagnostic[]) => diagnostics.filter(isTestStage);

/**
 * What the editor and the file tabs show: the latest check's diagnostics with the test run's,
 * while that run tested the draft as it stands. A lint-only check (`run_tests` false) reports
 * no test stage, so it never clears a failing test; an edit does.
 */
export function shownDiagnostics(state: FlowPageState): readonly FlowDiagnostic[] {
  const tests = state.testDiagnostics?.revision === state.revision ? state.testDiagnostics.list : [];
  return tests.length ? [...state.diagnostics, ...tests] : state.diagnostics;
}

/** The diagram to draw: the draft's from its latest check, else the saved version's. */
export function shownDiagram(state: FlowPageState): FlowDiagram | undefined {
  return state.diagram ?? state.saved?.diagram;
}

/**
 * The shown diagram is the unsaved draft's: its lines are not the ones live runs follow (the saved
 * or pinned version), so run markers would land on the wrong nodes.
 */
export function draftDiagramShown(state: FlowPageState): boolean {
  return !!state.diagram && state.dirty;
}

/**
 * The hash of the saved version the shown diagram draws, or null for the unsaved draft's. A clean
 * draft is its baseline, whose hash is `baseHash`, so its check's diagram is that version's.
 */
export function shownDiagramHash(state: FlowPageState): string | null {
  if (draftDiagramShown(state)) return null;
  return (state.diagram ? state.baseHash : state.saved?.summary?.hash) || null;
}

/** A check's diagram, when it drew one (the daemon leaves it empty when it cannot). */
const drawn = (diagram: FlowDiagram | undefined) => (diagram?.nodes.length ? diagram : null);

/** The editor may send requests: it is mounted and its text belongs to this daemon. */
export const operable = (state: FlowPageState) => state.attached && !state.stale;

/** The saved version the draft started from: its source and its tests. */
const isBase = (state: FlowPageState, summary: FlowSummary) =>
  summary.hash === state.baseHash && summary.testsHash === state.baseTestsHash;

/** The saved version (source or tests) moved on under a draft: saving it will be refused. */
export const newerSaved = (state: FlowPageState) =>
  operable(state) && state.dirty && !!state.saved?.summary?.hash && !isBase(state, state.saved.summary);

/** The editor shows exactly the saved version the daemon holds, read without error. */
export const showsSaved = (state: FlowPageState) =>
  operable(state) &&
  !state.dirty &&
  !state.loading &&
  !state.loadError &&
  !!state.saved?.summary &&
  isBase(state, state.saved.summary);

/** Approve only what the user sees: a loaded, current, unchanged pending version. */
export const canApprove = (state: FlowPageState) =>
  showsSaved(state) && !state.settingsBusy && !state.saving && state.saved?.summary?.approval === "pending";

const sameTexts = (a: FlowTexts, b: FlowTexts) => a.text === b.text && a.testText === b.testText;
const textsOf = (value: FlowSource): FlowTexts => ({ text: value.text, testText: value.testText });

/** Request order of one kind: a reply publishes only if no newer one of its kind did. */
class Sequence {
  #issued = 0;
  #published = 0;

  next(): number {
    return ++this.#issued;
  }

  accept(seq: number): boolean {
    if (seq <= this.#published) return false;
    this.#published = seq;
    return true;
  }
}

interface Ticket {
  readonly generation: number;
  readonly endpoint: number | undefined;
  readonly revision: number;
  readonly epoch: number;
  readonly seq: number;
}

export class FlowPage {
  readonly state = new Value<FlowPageState>(INITIAL);

  #held: HeldFlow | null = null;
  #editor: DraftEditor | null = null;
  /** The daemon the editor's text came from. */
  #editorEndpoint: number | undefined;
  /** The daemon the held saved version came from. */
  #savedEndpoint: number | undefined;
  /** The saved texts the draft started from. */
  #baseline: FlowTexts = { text: "", testText: "" };
  /** Bumped by every adoption: replies about an earlier baseline never publish. */
  #epoch = 0;
  /** The source text `state.diagram` was drawn from; set with every diagram a check publishes. */
  #diagramText: string | null = null;
  readonly #checks = new Sequence();
  readonly #tests = new Sequence();
  /** Test runs in flight; `testing` shows while any is. */
  #testRuns = 0;
  #offs: (() => void)[] = [];
  #disposed = false;

  constructor(
    private readonly flows: FlowsService,
    private readonly hub: Hub,
    readonly project: string,
    readonly name: string,
  ) {}

  /** Follow the saved source until `dispose`. */
  start(): void {
    if (this.#held || this.#disposed) return;
    const held = this.flows.watchSource(this.project, this.name);
    this.#held = held;
    this.#offs.push(
      held.value.subscribe(() => this.#sync()),
      held.loading.subscribe(() => this.#sync()),
      held.error.subscribe(() => this.#sync()),
      this.hub.endpointIdentity.subscribe(() => this.#sync()),
      // Replies lost to the old connection are dropped; ask again on this one.
      this.hub.onConnected(() => {
        if (operable(this.state.get())) this.#editor?.recheck();
      }),
    );
    this.#sync();
  }

  dispose(): void {
    this.#disposed = true;
    for (const off of this.#offs.splice(0)) off();
    this.#held?.release();
    this.#held = null;
    this.#editor = null;
  }

  #patch(change: Partial<FlowPageState>): void {
    this.state.set({ ...this.state.get(), ...change });
  }

  /** Take the held source's state, then decide whether the editor takes the saved version. */
  #sync(): void {
    const held = this.#held;
    if (!held) return;
    const saved = held.value.get();
    // A value is recorded with the daemon it arrived from; on a switch the held source
    // drops it, but this may run first.
    if (saved !== this.state.get().saved) this.#savedEndpoint = saved ? this.hub.endpointIdentity.get() : undefined;
    this.#patch({
      saved,
      loading: held.loading.get(),
      loadError: held.error.get(),
      stale: !!this.#editor && this.#editorEndpoint !== this.hub.endpointIdentity.get(),
    });
    this.#reconcile();
  }

  /** The saved version, if the editor may take it now: loaded from this daemon, no read failing. */
  #adoptable(): FlowSource | null {
    const state = this.state.get();
    const saved = state.saved;
    if (!saved || state.loading || state.loadError || state.saving) return null;
    if (this.#savedEndpoint !== this.hub.endpointIdentity.get()) return null;
    return saved;
  }

  /** A clean editor follows the saved version; a draft is left alone (`newerSaved` tells). */
  #reconcile(): void {
    const state = this.state.get();
    if (!this.#editor || state.dirty) return;
    const saved = this.#adoptable();
    if (!saved) return;
    if (!state.stale && saved.summary && isBase(state, saved.summary) && sameTexts(textsOf(saved), this.#baseline))
      return;
    this.#adopt(saved);
  }

  /** Make a saved version the draft's starting point and the editor's text. */
  #adopt(value: FlowSource): void {
    this.#baseline = textsOf(value);
    this.#epoch++;
    this.#editorEndpoint = this.hub.endpointIdentity.get();
    this.#editor?.reset(this.#baseline);
    const state = this.state.get();
    this.#patch({
      stale: false,
      dirty: false,
      revision: state.revision + 1,
      baseHash: value.summary?.hash ?? "",
      baseTestsHash: value.summary?.testsHash ?? "",
      conflict: false,
      diagnostics: checkStages(value.diagnostics),
      testDiagnostics: { list: testStage(value.diagnostics), revision: state.revision + 1 },
      tests: null,
      ...this.#drew(null, null),
      testError: null,
      checkError: null,
    });
    this.#editor?.showDiagnostics(shownDiagnostics(this.state.get()));
  }

  /** A check's diagram of `text` (none when it drew nothing), recording the text it drew. */
  #drew(diagram: FlowDiagram | undefined | null, text: string | null): Pick<FlowPageState, "diagram"> {
    const shown = drawn(diagram ?? undefined);
    this.#diagramText = shown ? text : null;
    return { diagram: shown };
  }

  /**
   * The diagram change for an editor that is now `dirty` or clean: a clean editor is the baseline,
   * so a diagram drawn from other text (a draft since undone or saved over) goes; the saved
   * version's shows until a check of this text draws one.
   */
  #cleanDiagram(dirty: boolean): Partial<FlowPageState> {
    if (dirty || !this.state.get().diagram || this.#diagramText === this.#baseline.text) return {};
    return this.#drew(null, null);
  }

  /** The editor is mounted: it shows the saved version, which must have loaded. */
  attach(editor: DraftEditor): void {
    if (this.#disposed) return;
    this.#editor = editor;
    this.#editorEndpoint = this.hub.endpointIdentity.get();
    this.#patch({ attached: true });
    const saved = this.#adoptable() ?? this.state.get().saved;
    if (saved) this.#adopt(saved);
  }

  /** Either file changed in the editor. */
  edited(): void {
    const editor = this.#editor;
    if (!editor) return;
    const state = this.state.get();
    const dirty = !sameTexts(editor.texts(), this.#baseline);
    // Test failures describe the text as it was: an edit retires them until the next run.
    this.#patch({ dirty, revision: state.revision + 1, testDiagnostics: null, ...this.#cleanDiagram(dirty) });
    // Back to the baseline (an undo): a saved version that arrived meanwhile takes over.
    if (!dirty) this.#reconcile();
  }

  /** Let a stale draft go: the editor takes this daemon's source once it has loaded. */
  discardDraft(): void {
    this.#patch({ dirty: false, ...this.#cleanDiagram(false) });
    this.#reconcile();
  }

  /** A request's ticket, for the draft revision it is about (by default the current one). */
  #ticket(seq: Sequence, revision = this.state.get().revision): Ticket | null {
    const state = this.state.get();
    if (!this.#editor || state.stale || this.#disposed) return null;
    return {
      generation: this.hub.generation,
      endpoint: this.#editorEndpoint,
      revision,
      epoch: this.#epoch,
      seq: seq.next(),
    };
  }

  /** Whether a reply (or failure) for `ticket` may still publish; consumes its place if so. */
  #accept(ticket: Ticket, seq: Sequence, anyRevision = false): boolean {
    if (this.#disposed || ticket.generation !== this.hub.generation) return false;
    if (ticket.endpoint !== this.hub.endpointIdentity.get() || ticket.endpoint !== this.#editorEndpoint) return false;
    if (ticket.epoch !== this.#epoch) return false;
    if (!anyRevision && ticket.revision !== this.state.get().revision) return false;
    return seq.accept(ticket.seq);
  }

  /** The editor's linter: diagnostics for the draft, or null when there are none to show. */
  async check(draft: FlowTexts): Promise<readonly FlowDiagnostic[] | null> {
    const ticket = this.#ticket(this.#checks);
    if (!ticket) return null;
    try {
      const reply = await this.flows.check({ project: this.project, name: this.name, ...draft, runTests: false });
      // An overtaken reply: the linter keeps what is shown.
      if (!this.#accept(ticket, this.#checks)) return shownDiagnostics(this.state.get());
      this.#patch({
        diagnostics: checkStages(reply.diagnostics),
        ...this.#drew(reply.diagram, draft.text),
        checkError: null,
      });
      return shownDiagnostics(this.state.get());
    } catch (failure) {
      if (this.#accept(ticket, this.#checks)) this.#patch({ checkError: describeError(failure) });
      return shownDiagnostics(this.state.get());
    }
  }

  /**
   * Check texts with their tests: `snapshot` (a save's texts, with the draft revision they had)
   * or else the draft as it stands. Runs may overlap; the newest started publishes, and results
   * for an earlier draft still show, marked as such.
   */
  async runTests(snapshot?: { readonly texts: FlowTexts; readonly revision: number }): Promise<void> {
    const editor = this.#editor;
    if (!editor) return;
    const texts = snapshot?.texts ?? editor.texts();
    const revision = snapshot?.revision ?? this.state.get().revision;
    const checked = this.#ticket(this.#checks, revision);
    const tested = this.#ticket(this.#tests, revision);
    if (!checked || !tested) return;
    this.#testRuns++;
    this.#patch({ testing: true });
    try {
      const reply = await this.flows.check({ project: this.project, name: this.name, ...texts, runTests: true });
      if (this.#accept(checked, this.#checks)) {
        this.#patch({
          diagnostics: checkStages(reply.diagnostics),
          ...this.#drew(reply.diagram, texts.text),
          checkError: null,
        });
      }
      if (this.#accept(tested, this.#tests, true)) {
        this.#patch({
          tests: { results: reply.tests, revision: tested.revision },
          testDiagnostics: { list: testStage(reply.diagnostics), revision: tested.revision },
          testError: null,
        });
      }
      // The editor's linter only runs on edits: put the run's diagnostics on screen now.
      this.#editor?.showDiagnostics(shownDiagnostics(this.state.get()));
    } catch (failure) {
      if (this.#accept(tested, this.#tests, true)) this.#patch({ testError: describeError(failure) });
    } finally {
      if (--this.#testRuns === 0) this.#patch({ testing: false });
    }
  }

  /** Save the draft against the version it started from; the daemon refuses a stale base. */
  async save(): Promise<void> {
    const editor = this.#editor;
    const state = this.state.get();
    if (!editor || state.saving || !state.dirty) return;
    if (state.stale) {
      this.#patch({ error: "This draft was written against another daemon; it cannot be saved here." });
      return;
    }
    const draft = editor.texts();
    const ticket = this.#ticket(this.#checks);
    if (!ticket) return;
    let saved = false;
    this.#patch({ saving: true, error: null });
    try {
      const reply = await this.flows.save({
        project: this.project,
        name: this.name,
        ...draft,
        // Always the version the draft started from: without one the daemon only creates.
        baseHash: state.baseHash,
        // The draft carries its tests, so they replace only the tests it started from.
        baseTestsHash: state.baseTestsHash,
      });
      // Nothing adopted while saving (it waits), so the epoch moves only on a daemon switch.
      if (ticket.epoch === this.#epoch && ticket.endpoint === this.hub.endpointIdentity.get()) {
        this.#baseline = draft;
        const dirty = !sameTexts(editor.texts(), draft);
        // One update: the editor turns clean together with the diagram it may show, the save's
        // own (of the text saved) or none drawn from other text.
        const checked = this.#accept(ticket, this.#checks)
          ? { diagnostics: checkStages(reply.diagnostics), ...this.#drew(reply.diagram, draft.text) }
          : this.#cleanDiagram(dirty);
        this.#patch({
          baseHash: reply.summary?.hash ?? "",
          baseTestsHash: reply.summary?.testsHash ?? "",
          conflict: false,
          dirty,
          ...checked,
        });
        saved = true;
      }
    } catch (failure) {
      if (failure instanceof FlowConflict || failure instanceof FlowExists) this.#patch({ conflict: true });
      else this.#patch({ error: describeError(failure) });
      return;
    } finally {
      this.#patch({ saving: false });
      this.#reconcile();
    }
    // Tests run on save, on the texts saved (typing may have gone on): the list shows what the
    // saved version does, marked as an earlier draft once the editor moved on.
    if (saved) void this.runTests({ texts: draft, revision: ticket.revision });
  }

  /**
   * Load the saved version, read afresh. A draft is replaced only after a successful read, and
   * only if it did not change while the read was under way.
   */
  async reload(): Promise<void> {
    const state = this.state.get();
    if (!operable(state) || state.reloading) return;
    const ticket = { revision: state.revision, epoch: this.#epoch, endpoint: this.hub.endpointIdentity.get() };
    this.#patch({ reloading: true, error: null });
    try {
      const value = await this.flows.reload(this.project, this.name);
      if (this.#disposed || ticket.endpoint !== this.hub.endpointIdentity.get()) return;
      // A clean editor already took it.
      if (ticket.epoch !== this.#epoch) return;
      if (ticket.revision !== this.state.get().revision) {
        this.#patch({
          error: "Your draft changed while the saved version loaded, so it was kept. Load it again to discard it.",
        });
        return;
      }
      const now = this.state.get();
      // Nothing to replace: keep the editor's undo history.
      if (!now.dirty && value.summary && isBase(now, value.summary) && sameTexts(textsOf(value), this.#baseline))
        return;
      this.#adopt(value);
    } catch (failure) {
      if (!this.#disposed) this.#patch({ error: `Could not load the saved version: ${describeError(failure)}` });
    } finally {
      if (!this.#disposed) this.#patch({ reloading: false });
    }
  }

  /**
   * Change the saved version's mode, or approve it as shown: an approval names the review hash
   * of the version on screen (its source and every file it loads), and the daemon refuses it
   * (409) when the flow or a file it loads changed since.
   */
  async settings(body: { mode?: string; approved?: boolean }): Promise<void> {
    const state = this.state.get();
    if (state.settingsBusy || !operable(state) || !state.saved) return;
    if (body.approved && !canApprove(state)) return;
    const approvedHash = body.approved ? state.saved.summary?.reviewHash : undefined;
    const endpoint = this.hub.endpointIdentity.get();
    this.#patch({ settingsBusy: true, error: null });
    try {
      await this.flows.settings(this.project, this.name, approvedHash ? { ...body, approvedHash } : body);
    } catch (failure) {
      if (endpoint === this.hub.endpointIdentity.get()) this.#patch({ error: describeError(failure) });
    } finally {
      this.#patch({ settingsBusy: false });
    }
  }
}
