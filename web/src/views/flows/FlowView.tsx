//! One flow's page in three tabs. Overview: the diagram with the live runs pinned to its version
//! on it (runs on another version are listed beside it), and the flow's runs. Source and Tests:
//! the two files in the editor (`flowEditor.ts`, lazily loaded) with the daemon's diagnostics,
//! Save, and the tests' results. The header holds what acts on the saved flow: its mode, Try (a
//! dry run) and Start (a dialog built from the inputs).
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
import type { FlowSummary } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import { openRun } from "../inbox/links";
import type { ViewDefinition, ViewProps } from "../registry";
import { CallRow } from "./CallRow";
import { diagnosticCounts } from "./diagnostics";
import { placeRuns } from "./diagramLayout";
import { FlowDiagramView } from "./FlowDiagramView";
import { openFlow, projectLabel } from "./FlowsView";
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

/** What a file's tab adds to its name: its problems, errors first; nothing when it has none. */
function problemsLabel(counts: { errors: number; warnings: number }): string {
  if (counts.errors) return plural(counts.errors, "error", "errors");
  return counts.warnings ? plural(counts.warnings, "warning", "warnings") : "";
}

const TABS = ["overview", "source", "tests"] as const;
export type FlowTab = (typeof TABS)[number];

/** The tab a pane's `tab` prop opens on: Overview unless it names another. */
export function openingTab(tab: string | undefined): FlowTab {
  return TABS.find((each) => each === tab) ?? "overview";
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
        return (
          <FlowPageView
            project={project}
            name={name}
            paneId={props.pane.id}
            tab={openingTab(untrack(() => props.pane.props.tab))}
          />
        );
      }}
    </Show>
  );
}

function FlowPageView(props: { project: string; name: string; paneId: string; tab: FlowTab }) {
  const app = useApp();
  const { flows, projects, runs } = app.services;
  const catalog = useValue(projects.catalog.value);
  const heldRuns = runs.watchRuns({ project: untrack(() => props.project), flow: untrack(() => props.name) });
  const runList = useValue(heldRuns.value);
  const runsError = useValue(heldRuns.error);
  const page = new FlowPage(
    flows,
    app.hub,
    untrack(() => props.project),
    untrack(() => props.name),
  );
  const state = useValue(page.state);
  const [tab, setTab] = createSignal<FlowTab>(untrack(() => props.tab));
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
            file: untrack(tab) === "tests" ? "test" : "flow",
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

  function show(next: FlowTab): void {
    setTab(next);
    if (next !== "overview") widget()?.show(next === "tests" ? "test" : "flow");
  }

  /** Show a line of either file: the editor scrolls once its tab is on screen. */
  function jump(to: "source" | "tests", line: number): void {
    if (!line) return;
    show(to);
    requestAnimationFrame(() => widget()?.jump(line));
  }

  const liveRuns = createMemo(() => (runList()?.runs ?? []).filter(isLive));
  // Live runs are marked only on a diagram of the version they are pinned to.
  const placement = createMemo(() => placeRuns(liveRuns(), shownDiagramHash(state()), state().saved?.loaded));

  const summary = () => state().saved?.summary;
  const name = () => page.name;
  const project = () => page.project;
  const counts = createMemo(() => diagnosticCounts(shownDiagnostics(state()), page.name));
  const mode = () => flowMode(summary()?.mode);
  const tests = () => state().tests;
  const failedTests = () => tests()?.results.filter((test) => !test.passed).length ?? 0;
  const setMode = (next: FlowMode) => void page.settings({ mode: next });

  const tabButton = (each: FlowTab, title: string, note: () => string, bad: () => boolean) => (
    <button
      type="button"
      class={["flow-tab", { active: tab() === each }]}
      aria-pressed={tab() === each ? "true" : "false"}
      onClick={() => show(each)}
    >
      {title}
      <Show when={note()}>
        <span class={["flow-tab-note", { bad: bad() }]}>{note()}</span>
      </Show>
    </button>
  );
  const testsNote = () => {
    if (failedTests()) return `${failedTests()} failing`;
    if (problemsLabel(counts().test)) return problemsLabel(counts().test);
    return tests()?.results.length ? `${tests()!.results.length} passed` : "";
  };

  return (
    <section class="flow-view">
      <header class="flow-header">
        <div class="flow-title">
          <h1>{summary()?.title || name()}</h1>
          <span class="flow-subline">
            <span>
              {projectLabel(catalog(), project())} · {name()}.star
            </span>
            <Show when={summary()?.approval === "pending" || summary()?.approval === "approved"}>
              <span>{approvalLabel(summary()!.approval)}</span>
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
            An agent changed this flow or a file it loads. Read it and approve it to switch it On: its runs act with
            full permissions in the project, within its limits(). A dry run needs no approval.
          </span>
          {/* Approval covers what you read, so it is given beside the source. */}
          <Show
            when={tab() !== "overview"}
            fallback={
              <Button kind="primary" onClick={() => show("source")}>
                Read the source
              </Button>
            }
          >
            <Button
              kind="primary"
              disabled={!canApprove(state())}
              title={approveBlocked(state()) ?? "Approve the saved version shown here"}
              onClick={() => void page.settings({ approved: true })}
            >
              Approve
            </Button>
          </Show>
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
      <nav class="flow-tabs" aria-label="Flow">
        {tabButton(
          "overview",
          "Overview",
          () => "",
          () => false,
        )}
        {tabButton(
          "source",
          "Source",
          () => problemsLabel(counts().flow),
          () => !!counts().flow.errors,
        )}
        {tabButton("tests", "Tests", testsNote, () => !!failedTests() || !!counts().test.errors)}
        <span class="flow-tabs-gap" />
        <Show when={tab() === "tests"}>
          <Button
            disabled={!operable(state()) || state().testing}
            title="Run the test_* functions against the source as it is in the editor"
            onClick={() => void page.runTests()}
          >
            <Icon slot="beaker" /> {state().testing ? "Testing…" : "Run tests"}
          </Button>
        </Show>
        <Show when={state().dirty || state().saving}>
          <span class="flows-dim">unsaved</span>
          <Button kind="primary" disabled={!operable(state()) || state().saving} onClick={() => void page.save()}>
            <Icon slot="save" /> Save
          </Button>
        </Show>
        <Show when={tab() !== "overview" && state().saved && !state().dirty && operable(state())}>
          <Button disabled={state().reloading} title="Read the saved flow again" onClick={reload}>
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
      {/* One editor holds both files for the page's life; Overview only hides it. */}
      <div class={["flow-editor", { hidden: tab() === "overview" }]} ref={host} />
      <Show when={tab() === "tests"}>
        <section class="flow-tests" aria-label="Test results">
          <Show
            when={tests()}
            fallback={<p class="flows-dim">Tests run on every save, or now with Run tests. They touch nothing.</p>}
          >
            {(run) => (
              <>
                <h2>
                  {run().results.length
                    ? failedTests()
                      ? `${failedTests()} of ${run().results.length} failed`
                      : `All ${run().results.length} passed`
                    : "No tests found: write test_* functions above"}
                  <Show when={run().revision !== state().revision}>
                    <span class="flows-dim"> for an earlier draft</span>
                  </Show>
                </h2>
                <ul>
                  <For each={run().results} keyed={(test) => test.name}>
                    {(test) => (
                      <li class={["flow-test", { failed: !test().passed }]}>
                        <details open={!test().passed}>
                          <summary>
                            <Icon slot={test().passed ? "check" : "cross"} />
                            <span class="flow-test-name">{test().name}</span>
                            <Show when={test().message}>
                              <span class="flow-test-message">{test().message}</span>
                            </Show>
                          </summary>
                          <Show when={test().line}>
                            <button type="button" class="run-link" onClick={() => jump("tests", test().line)}>
                              Go to line {test().line}
                            </button>
                          </Show>
                          <Show when={test().calls.length}>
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
              </>
            )}
          </Show>
        </section>
      </Show>
      <Show when={tab() === "overview"}>
        <div class="flow-overview">
          <section class="flow-diagram-section" aria-label="Diagram">
            <h2>
              Steps
              <Show when={draftDiagramShown(state())}>
                <span class="flows-dim"> of your draft</span>
              </Show>
            </h2>
            <Show when={shownDiagram(state())} fallback={<p class="flows-dim">No diagram yet.</p>}>
              {(diagram) => (
                <>
                  <Show when={draftDiagramShown(state()) && liveRuns().length}>
                    <p class="flows-dim">Live runs follow the saved version, so they are not marked here.</p>
                  </Show>
                  <Show when={placement().older.length}>
                    <div class="flows-dim run-links">
                      <span>
                        {plural(placement().older.length, "live run follows", "live runs follow")} an earlier version,
                        not this diagram:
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
                    onJump={(line, path) =>
                      path ? openFlow(app, project(), path.replace(/\.star$/, ""), "source") : jump("source", line)
                    }
                    onRun={(run) => openRun(app, run.id)}
                  />
                </>
              )}
            </Show>
          </section>
          <section class="flow-runs" aria-label="Runs">
            <Show when={runsError()}>
              <div class="status-line error">{runsError()}</div>
            </Show>
            <RunsList runs={runList()?.runs ?? []} empty="No runs of this flow yet." />
          </section>
        </div>
      </Show>
    </section>
  );
}
