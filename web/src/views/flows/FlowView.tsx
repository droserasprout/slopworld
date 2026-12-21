//! One flow's page: its source and tests in the editor (`flowEditor.ts`, lazily loaded) with
//! the daemon's diagnostics, the test results, the mode and approval switches, the generated
//! diagram with the live runs pinned to its version on it (runs on another version are listed
//! beside it), the flow's runs, and Test (the saved tests), Try (a dry run)
//! and Start (a dialog built from the inputs).
//!
//! `FlowPage` (`flowPage.ts`) owns the page's state: the saved source it follows, the draft
//! against it and which replies still publish. This component mounts the editor once the
//! saved source has loaded, hands it to the page, and renders the page's state. Mode and
//! approval apply to the saved source, so they follow the daemon's summary, never the draft.

import { createEffect, createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { FAILED_PART, isFailedImport, noteFailedImport } from "../../app/bundleUpdates";
import { useApp } from "../../app/context";
import { approvalLabel, FLOW_MODES, type FlowMode, flowMode, MODE_LABELS, modeBlocked } from "../../app/services/flows";
import { isLive } from "../../app/services/runs";
import type { FlowCheckReply, FlowSummary } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import { openRun } from "../inbox/links";
import type { ViewDefinition, ViewProps } from "../registry";
import { diagnosticCounts, type FlowFile } from "./diagnostics";
import { placeRuns } from "./diagramLayout";
import { FlowDiagramView } from "./FlowDiagramView";
import { ownerLabel, projectLabel } from "./FlowsView";
import type { FlowEditor } from "./flowEditor";
import {
  canApprove,
  draftDiagramShown,
  FlowPage,
  type FlowPageState,
  newerSaved,
  operable,
  shownDiagnostics,
  shownDiagram,
  shownDiagramHash,
} from "./flowPage";
import { RunsList } from "./RunsList";
import { CallRow } from "./RunView";
import { startFlowDialog, tryFlowDialog } from "./StartDialog";
import "./flows.css";

export const flowView: ViewDefinition = {
  id: "flow",
  icon: "flows",
  title: (props) => props.name || "Flow",
  tooltip: (props) => `Flow ${props.name ?? ""}`,
  component: FlowView,
};

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

function countsLabel(counts: { errors: number; warnings: number }): string {
  if (!counts.errors && !counts.warnings) return "no problems";
  const parts = [];
  if (counts.errors) parts.push(plural(counts.errors, "error", "errors"));
  if (counts.warnings) parts.push(plural(counts.warnings, "warning", "warnings"));
  return parts.join(", ");
}

/** Why Approve is off, or null when it is on. */
function approveBlocked(state: FlowPageState): string | null {
  if (canApprove(state)) return null;
  if (state.dirty) return "Save or discard your draft first: approval applies to the saved version.";
  if (state.loadError) return "The saved version could not be read again; reload it first.";
  if (state.loading || !state.attached) return "Loading the saved version…";
  if (state.stale) return "This draft came from another daemon.";
  return "Approval applies to the saved version as the daemon holds it.";
}

/** Why Start is off for a saved flow, or null when it can start. */
export function startBlocked(summary: FlowSummary | undefined): string | null {
  if (!summary) return "Loading…";
  if (!summary.triggers.some((trigger) => trigger.type === "start"))
    return "This flow starts only on its triggers: declare on=start() to start it by hand.";
  if (!summary.valid) return "Fix the errors and failing tests first: an invalid flow cannot run.";
  if (summary.mode === "off") return "Switch the flow On or to Dry run first.";
  return null;
}

/** The pane's flow: a page per (project, name), built afresh when the pane shows another. */
function FlowView(props: ViewProps) {
  const flow = createMemo(() => {
    const project = props.pane.props.project ?? "";
    const name = props.pane.props.name ?? "";
    return project && name ? `${project}\n${name}` : "";
  });
  return (
    <Show when={flow()} keyed>
      {(key) => {
        const [project = "", name = ""] = key.split("\n");
        return <FlowPageView project={project} name={name} paneId={props.pane.id} />;
      }}
    </Show>
  );
}

function FlowPageView(props: { project: string; name: string; paneId: string }) {
  const app = useApp();
  const { flows, projects, runs } = app.services;
  const catalog = useValue(projects.catalog.value);
  const heldRuns = runs.watchRuns({ project: untrack(() => props.project), flow: untrack(() => props.name) });
  const runList = useValue(heldRuns.value);
  const runsError = useValue(heldRuns.error);
  // Both carry the saved source and tests hashes they are about; a new saved version of either hides them.
  const [savedTests, setSavedTests] = createSignal<ForVersion<FlowCheckReply> | null>(null);
  const [savedTesting, setSavedTesting] = createSignal(false);
  const [savedTestError, setSavedTestError] = createSignal<ForVersion<string> | null>(null);
  const page = new FlowPage(
    flows,
    app.hub,
    untrack(() => props.project),
    untrack(() => props.name),
  );
  const state = useValue(page.state);
  const [file, setFile] = createSignal<FlowFile>("flow");
  const [widget, setWidget] = createSignal<FlowEditor>();
  const [mountError, setMountError] = createSignal<string | null>(null);
  let host!: HTMLDivElement;
  /** The page is gone: a pending editor import must not mount. */
  let disposed = false;
  let mounting = false;
  let editor: FlowEditor | undefined;

  onSettled(() => {
    page.start();
    const releaseProjects = projects.catalog.retain();
    const releaseList = flows.watch();
    return () => {
      disposed = true;
      editor?.destroy();
      editor = undefined;
      page.dispose();
      heldRuns.release();
      releaseProjects();
      releaseList();
    };
  });

  // The editor mounts once, when the saved source first loads; the page gives it its text.
  createEffect(
    () => !!state().saved,
    (ready) => {
      if (!ready || mounting || disposed) return;
      mounting = true;
      void import("./flowEditor")
        .then(({ mountFlowEditor }) => {
          if (disposed) return;
          editor = mountFlowEditor(host, {
            text: "",
            testText: "",
            name: page.name,
            file: untrack(file),
            editable: true,
            changed: () => page.edited(),
            save: () => void page.save(),
            diagnostics: () => shownDiagnostics(page.state.get()),
            check: (draft) => page.check(draft),
          });
          page.attach(editor);
          setWidget(editor);
        })
        .catch((failure: unknown) => {
          if (disposed) return;
          mounting = false;
          noteFailedImport(failure);
          setMountError(isFailedImport(failure) ? FAILED_PART : describeError(failure));
        });
    },
  );

  // A draft is never closed or reloaded away without asking.
  createEffect(
    () => state().dirty || state().saving,
    (guard) => {
      if (!guard) return;
      const id = untrack(() => props.paneId);
      app.workspace.closeGuards.set(id, () => {
        if (!page.state.get().saving)
          confirmDialog(
            "Close this flow and discard unsaved changes?",
            () => {
              app.workspace.closeGuards.delete(id);
              app.workspace.close(id);
            },
            true,
          );
        return false;
      });
      const beforeUnload = (event: BeforeUnloadEvent) => event.preventDefault();
      window.addEventListener("beforeunload", beforeUnload);
      return () => {
        app.workspace.closeGuards.delete(id);
        window.removeEventListener("beforeunload", beforeUnload);
      };
    },
  );

  function reload(): void {
    if (state().dirty) confirmDialog("Discard your changes and load the saved flow?", () => void page.reload(), true);
    else void page.reload();
  }

  function show(next: FlowFile): void {
    setFile(next);
    widget()?.show(next);
  }

  /** Run the saved version's tests (`flow_test`); `testSavedVersion` drops a stale outcome. */
  function testSaved(): void {
    if (savedTesting()) return;
    setSavedTesting(true);
    setSavedTestError(null);
    void testSavedVersion(() => runs.test(page.project, page.name), app.hub, summary)
      .then((outcome) => {
        if (disposed || !outcome) return;
        if ("tests" in outcome) setSavedTests(outcome.tests);
        else setSavedTestError(outcome.error);
      })
      .finally(() => {
        if (!disposed) setSavedTesting(false);
      });
  }

  const liveRuns = createMemo(() => (runList()?.runs ?? []).filter(isLive));
  // Live runs are marked only on a diagram of the version they are pinned to.
  const placement = createMemo(() => placeRuns(liveRuns(), shownDiagramHash(state())));

  const summary = () => state().saved?.summary;
  const name = () => page.name;
  const project = () => page.project;
  const counts = createMemo(() => diagnosticCounts(shownDiagnostics(state()), page.name));
  const mode = () => flowMode(summary()?.mode);
  const tests = () => state().tests;
  const failedTests = () => tests()?.results.filter((test) => !test.passed).length ?? 0;
  const setMode = (next: FlowMode) => void page.settings({ mode: next });

  return (
    <section class="flow-view">
      <header class="flow-header">
        <div class="flow-title">
          <h1>{summary()?.title || name()}</h1>
          <span class="flows-dim">
            {projectLabel(catalog(), project())} · {name()}.star
            <Show when={summary()}>
              {(saved) => (
                <>
                  {" "}
                  · owner {ownerLabel(saved().owner)} · {approvalLabel(saved().approval)}
                </>
              )}
            </Show>
          </span>
        </div>
        <div class="flow-modes" role="group" aria-label="Mode">
          <For each={FLOW_MODES}>
            {(each) => (
              <button
                type="button"
                class={["flow-mode", `mode-${each}`, { active: mode() === each }]}
                aria-pressed={mode() === each ? "true" : "false"}
                disabled={
                  !summary() ||
                  state().settingsBusy ||
                  !operable(state()) ||
                  (mode() !== each && !!modeBlocked(summary()!, each))
                }
                title={(summary() && mode() !== each && modeBlocked(summary()!, each)) || MODE_LABELS[each]}
                onClick={() => mode() !== each && setMode(each)}
              >
                {MODE_LABELS[each]}
              </button>
            )}
          </For>
        </div>
        <Button
          kind="primary"
          disabled={!operable(state()) || !state().dirty || state().saving}
          onClick={() => void page.save()}
        >
          <Icon slot="save" /> Save
        </Button>
        <Button
          disabled={!summary() || savedTesting()}
          title="Run the saved version's test_* functions"
          onClick={testSaved}
        >
          {savedTesting() ? "Testing…" : "Test"}
        </Button>
        <Button
          disabled={!summary()?.valid}
          title={
            summary()?.valid
              ? "Dry-run the saved version on a recorded event or on inputs: nothing acts"
              : "Fix the errors and failing tests first: an invalid flow cannot dry-run."
          }
          onClick={() => summary() && tryFlowDialog(summary()!)}
        >
          Try
        </Button>
        <Button
          kind="primary"
          disabled={!!startBlocked(summary())}
          title={startBlocked(summary()) ?? "Start a run with inputs you choose"}
          onClick={() => summary() && startFlowDialog(summary()!)}
        >
          <Icon slot="play" /> Start
        </Button>
      </header>
      <Show when={summary()?.approval === "pending"}>
        <div class="flow-banner pending">
          <span>
            {ownerLabel(summary()?.owner ?? "")} wrote this flow. Approve it to switch it On; a dry run needs no
            approval.
          </span>
          <Button
            disabled={!canApprove(state())}
            title={approveBlocked(state()) ?? "Approve the saved version shown here"}
            onClick={() => void page.settings({ approved: true })}
          >
            Approve
          </Button>
        </div>
      </Show>
      <Show when={summary() && !summary()!.valid}>
        <div class="flow-banner invalid">
          The saved version has errors or failing tests: it cannot run until they are fixed.
        </div>
      </Show>
      <Show when={state().stale && state().dirty}>
        <div class="flow-banner conflict" role="alert">
          <span>
            The client now talks to another daemon. This draft came from the previous one: copy what you need, then
            discard it to load this daemon's flow.
          </span>
          <Button onClick={() => confirmDialog("Discard this draft?", () => page.discardDraft(), true)}>
            Discard draft
          </Button>
        </div>
      </Show>
      <Show when={state().conflict || newerSaved(state())}>
        <div class="flow-banner conflict" role="alert">
          <span>
            {state().conflict
              ? "Not saved: this flow was changed elsewhere since you opened it."
              : "This flow was saved elsewhere while you edit it; saving your draft will be refused."}
          </span>
          <Button disabled={state().reloading} onClick={reload}>
            Load the saved version
          </Button>
        </div>
      </Show>
      <Status
        busy={state().saving || state().reloading || (state().loading && (!state().saved || state().stale))}
        error={state().error ?? mountError() ?? (state().saved ? null : state().loadError)}
      >
        {state().saving
          ? "Saving…"
          : state().reloading
            ? "Loading the saved version…"
            : state().stale && !state().dirty
              ? "Loading this daemon's flow…"
              : undefined}
      </Status>
      <Show when={state().saved && state().loadError}>
        <div class="status-line error">Could not read the saved version again: {state().loadError}</div>
      </Show>
      <nav class="flow-tabs" aria-label="Files">
        <button
          type="button"
          class={["flow-tab", { active: file() === "flow" }]}
          aria-pressed={file() === "flow" ? "true" : "false"}
          onClick={() => show("flow")}
        >
          {name()}.star <span class="flows-dim">{countsLabel(counts().flow)}</span>
        </button>
        <button
          type="button"
          class={["flow-tab", { active: file() === "test" }]}
          aria-pressed={file() === "test" ? "true" : "false"}
          onClick={() => show("test")}
        >
          <Icon slot="beaker" /> {name()}_test.star <span class="flows-dim">{countsLabel(counts().test)}</span>
        </button>
        <span class="flow-tabs-gap" />
        <Button disabled={!operable(state()) || state().testing} onClick={() => void page.runTests()}>
          {state().testing ? "Testing…" : "Run tests"}
        </Button>
        <Show when={state().saved && !state().dirty && operable(state())}>
          <Button disabled={state().reloading} onClick={reload}>
            Reload
          </Button>
        </Show>
      </nav>
      <Show when={state().checkError}>
        <div class="status-line error">Checking failed: {state().checkError}</div>
      </Show>
      <Show when={state().testError}>
        <div class="status-line error">Running the tests failed: {state().testError}</div>
      </Show>
      <div class="flow-editor" ref={host} />
      <Show when={tests()}>
        {(run) => (
          <section class="flow-tests" aria-label="Test results">
            <h2>
              Tests:{" "}
              {run().results.length
                ? failedTests()
                  ? `${plural(failedTests(), "failure", "failures")} of ${run().results.length}`
                  : `all ${run().results.length} passed`
                : "none found (write test_* functions in the test file)"}
              <Show when={run().revision !== state().revision}>
                <span class="flows-dim"> (for an earlier draft)</span>
              </Show>
            </h2>
            <ul>
              <For each={run().results} keyed={(test) => test.name}>
                {(test) => (
                  <li class={["flow-test", { failed: !test().passed }]}>
                    <button
                      type="button"
                      disabled={!test().line}
                      onClick={() => {
                        show("test");
                        widget()?.jump(test().line);
                      }}
                    >
                      <Icon slot={test().passed ? "check" : "cross"} />
                      <span class="flow-test-name">{test().name}</span>
                      <Show when={test().message}>
                        <span class="flow-test-message">{test().message}</span>
                      </Show>
                    </button>
                  </li>
                )}
              </For>
            </ul>
          </section>
        )}
      </Show>
      <Show when={forVersion(savedTestError(), summary())}>
        {(message) => <div class="status-line error">Testing the saved version failed: {message()}</div>}
      </Show>
      <Show when={forVersion(savedTests(), summary())}>
        {(reply) => (
          <section class="flow-tests" aria-label="Saved version's tests">
            <h2>
              Saved version's tests:{" "}
              {reply().tests.length
                ? reply().tests.every((test) => test.passed)
                  ? `all ${reply().tests.length} passed`
                  : `${plural(reply().tests.filter((test) => !test.passed).length, "failure", "failures")} of ${reply().tests.length}`
                : "none found"}
            </h2>
            <ul>
              <For each={reply().tests} keyed={(test) => test.name}>
                {(test) => (
                  <li class={["flow-test", { failed: !test().passed }]}>
                    <details>
                      <summary>
                        <Icon slot={test().passed ? "check" : "cross"} />
                        <span class="flow-test-name">{test().name}</span>
                        <Show when={test().message}>
                          <span class="flow-test-message">{test().message}</span>
                        </Show>
                      </summary>
                      <Show when={test().calls.length} fallback={<p class="flows-dim">No calls.</p>}>
                        <ol class="run-timeline">
                          <For each={test().calls} keyed={(call) => call.idx}>
                            {(call) => <CallRow call={call()} project={project()} />}
                          </For>
                        </ol>
                      </Show>
                    </details>
                  </li>
                )}
              </For>
            </ul>
          </section>
        )}
      </Show>
      <section class="flow-diagram-section" aria-label="Diagram">
        <h2>
          Diagram
          <Show when={state().dirty && state().diagram}>
            <span class="flows-dim"> (of your draft)</span>
          </Show>
        </h2>
        <Show when={shownDiagram(state())} fallback={<p class="flows-dim">No diagram yet.</p>}>
          {(diagram) => (
            <>
              <Show when={draftDiagramShown(state()) && liveRuns().length}>
                <p class="flows-dim">This is the unsaved draft's diagram: run markers show on the saved version's.</p>
              </Show>
              <Show when={placement().older.length}>
                <div class="flows-dim run-links">
                  <span>
                    {plural(placement().older.length, "live run follows", "live runs follow")} an earlier version, not
                    this diagram:
                  </span>
                  <For each={placement().older} keyed={(run) => run.id}>
                    {(run) => (
                      <button
                        type="button"
                        class="run-link"
                        title="Open the run: its page shows the version it follows"
                        onClick={() => openRun(app, run().id)}
                      >
                        #{run().id}
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              <FlowDiagramView
                diagram={diagram()}
                runs={placement().placed}
                onJump={(line) => {
                  if (!line) return;
                  show("flow");
                  widget()?.jump(line);
                }}
                onRun={(run) => openRun(app, run.id)}
              />
            </>
          )}
        </Show>
      </section>
      <section class="flow-runs" aria-label="Runs">
        <h2>Runs</h2>
        <Show when={runsError()}>
          <div class="status-line error">{runsError()}</div>
        </Show>
        <RunsList runs={runList()?.runs ?? []} empty="No runs of this flow yet." />
      </section>
    </section>
  );
}

/** A saved-version test run's outcome, tagged with the version it ran against. */
export type SavedTestOutcome = { readonly tests: ForVersion<FlowCheckReply> } | { readonly error: ForVersion<string> };

/**
 * Run the saved version's tests and tag the outcome with the saved source and tests it ran
 * against. Null when the client moved to another daemon, or the source or the tests were saved
 * over while it ran (a tests-only save included): that outcome is about a version no longer shown.
 * A reply names the version the daemon tested (`summary`); one without it, or naming another
 * version than the page asked about (saved elsewhere before the daemon read it), is dropped too.
 */
export async function testSavedVersion(
  test: () => Promise<FlowCheckReply>,
  hub: { readonly endpointIdentity: { get(): number | undefined } },
  summary: () => Pick<FlowSummary, "hash" | "testsHash"> | undefined,
): Promise<SavedTestOutcome | null> {
  const endpoint = hub.endpointIdentity.get();
  const version = versionOf(summary());
  const current = () => endpoint === hub.endpointIdentity.get() && sameVersion(version, versionOf(summary()));
  try {
    const reply = await test();
    const tested = reply.summary && sameVersion(versionOf(reply.summary), version);
    return tested && current() ? { tests: { ...version, value: reply } } : null;
  } catch (failure) {
    return current() ? { error: { ...version, value: describeError(failure) } } : null;
  }
}

/** One saved version of a flow: its source's hash and its tests file's (empty without one). */
interface SavedVersion {
  readonly hash: string;
  readonly testsHash: string;
}

/** The saved version a summary describes; empty hashes before it has loaded. */
const versionOf = (summary: Pick<FlowSummary, "hash" | "testsHash"> | undefined): SavedVersion => ({
  hash: summary?.hash ?? "",
  testsHash: summary?.testsHash ?? "",
});

/** The same source and the same tests: a test outcome for one holds for the other. */
const sameVersion = (a: SavedVersion, b: SavedVersion) => a.hash === b.hash && a.testsHash === b.testsHash;

/** An outcome about one saved version of a flow, by its source and tests hashes. */
interface ForVersion<T> extends SavedVersion {
  readonly value: T;
}

/** The outcome while the version it is about (source and tests) is still the saved one, else null. */
export function forVersion<T>(
  outcome: ForVersion<T> | null,
  summary: Pick<FlowSummary, "hash" | "testsHash"> | undefined,
): T | null {
  return outcome && summary && sameVersion(outcome, versionOf(summary)) ? outcome.value : null;
}
