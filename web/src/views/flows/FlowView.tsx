//! One flow's page: its source and tests in the editor (`flowEditor.ts`, lazily loaded) with
//! the daemon's diagnostics, the test results, and the mode and approval switches.
//!
//! The saved source belongs to `FlowsService`; the editor owns the draft. A saved version
//! replaces the editor's text only while there is no draft; with one, a newer saved version is
//! announced and saving is left to the daemon, which refuses a stale `base_hash` (shown as a
//! conflict, with Reload to take the saved version). Mode and approval apply to the saved
//! source, so they follow the daemon's summary, never the draft.

import { createEffect, createMemo, createSignal, For, onCleanup, Show, untrack } from "solid-js";
import { FAILED_PART, isFailedImport, noteFailedImport } from "../../app/bundleUpdates";
import { useApp } from "../../app/context";
import {
  FLOW_MODES,
  FlowConflict,
  FlowExists,
  type FlowMode,
  flowMode,
  MODE_LABELS,
  modeBlocked,
} from "../../app/services/flows";
import type { FlowDiagnostic, FlowSource, FlowTestResult } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import { diagnosticCounts, type FlowFile } from "./diagnostics";
import { ownerLabel, projectLabel } from "./FlowsView";
import type { FlowEditor, FlowTexts } from "./flowEditor";
import "./flows.css";
import { ReplyOrder } from "./replyOrder";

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

function FlowView(props: ViewProps) {
  const app = useApp();
  const { flows, projects } = app.services;
  const catalog = useValue(projects.catalog.value);
  const endpoint = useValue(app.hub.endpointIdentity);
  const project = () => props.pane.props.project ?? "";
  const name = () => props.pane.props.name ?? "";

  const [source, setSource] = createSignal<FlowSource | null>(null);
  const [loadError, setLoadError] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [widget, setWidget] = createSignal<FlowEditor>();
  /** The daemon the editor's text came from; its draft is never sent to another. */
  const [editorEndpoint, setEditorEndpoint] = createSignal<number | undefined>();
  const [file, setFile] = createSignal<FlowFile>("flow");
  const [dirty, setDirty] = createSignal(false);
  /** Bumped by every change of either file and by every reset: replies name the one they answer. */
  const [draftRevision, setDraftRevision] = createSignal(0);
  const [saving, setSaving] = createSignal(false);
  const [reloading, setReloading] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [conflict, setConflict] = createSignal(false);
  const [checkError, setCheckError] = createSignal<string | null>(null);
  const [diagnostics, setDiagnostics] = createSignal<readonly FlowDiagnostic[]>([]);
  const [tests, setTests] = createSignal<{ results: readonly FlowTestResult[]; revision: number } | null>(null);
  const [testing, setTesting] = createSignal(false);
  const [settingsBusy, setSettingsBusy] = createSignal(false);
  /** The saved texts the draft started from. */
  let baseline: FlowTexts = { text: "", testText: "" };
  const [baseHash, setBaseHash] = createSignal("");
  /** Diagnostics from checks, saves and test runs; test results from test runs. */
  const diagnosticsOrder = new ReplyOrder();
  const testsOrder = new ReplyOrder();
  let host!: HTMLDivElement;

  // The saved source of the flow this pane names, held while the pane lives.
  createEffect(
    () => [project(), name()] as const,
    ([projectId, flowName]) => {
      if (!projectId || !flowName) return;
      const flow = flows.watchSource(projectId, flowName);
      const offs = [
        flow.value.subscribe((value) => setSource(value)),
        flow.error.subscribe((value) => setLoadError(value)),
        flow.loading.subscribe((value) => setLoading(value)),
      ];
      setSource(flow.value.get());
      setLoadError(flow.error.get());
      setLoading(flow.loading.get());
      const releaseProjects = projects.catalog.retain();
      const releaseList = flows.watch();
      return () => {
        for (const off of offs) off();
        flow.release();
        releaseProjects();
        releaseList();
      };
    },
  );

  // A draft is never closed or reloaded away without asking.
  createEffect(
    () => dirty() || saving(),
    (guard) => {
      if (!guard) return;
      const id = untrack(() => props.pane.id);
      app.workspace.closeGuards.set(id, () => {
        if (!saving())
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
  onCleanup(() => untrack(widget)?.destroy());

  const texts = (value: FlowSource): FlowTexts => ({ text: value.text, testText: value.testText });

  /** Take a saved version as the new starting point; replies for older drafts no longer publish. */
  function adopt(value: FlowSource, editor?: FlowEditor): void {
    baseline = texts(value);
    setBaseHash(value.summary?.hash ?? "");
    diagnosticsOrder.reset();
    testsOrder.reset();
    setDiagnostics(value.diagnostics);
    setTests(null);
    setCheckError(null);
    setConflict(false);
    setDirty(false);
    setDraftRevision(untrack(draftRevision) + 1);
    editor?.reset(baseline);
  }

  function dropEditor(): void {
    untrack(widget)?.destroy();
    setWidget(undefined);
    setEditorEndpoint(undefined);
    mountedFor = "";
    setDirty(false);
    setConflict(false);
    setCheckError(null);
    setTests(null);
  }

  /** The daemon and flow the editor was mounted for. */
  let mountedFor = "";
  /** Bumped when a discarded draft makes way for the current daemon's source. */
  const [remounts, setRemounts] = createSignal(0);

  function discardDraft(): void {
    dropEditor();
    setRemounts(untrack(remounts) + 1);
  }

  /**
   * Show a saved version: the editor takes it unless it holds a draft. Another flow in the
   * pane, or another daemon without a draft, mounts afresh; a draft written against another
   * daemon stays on screen, inert, until the user discards it (`stale`).
   */
  createEffect(
    () => [source(), endpoint(), project(), name(), remounts()] as const,
    ([value, daemon, projectId, flowName]) => {
      const key = `${daemon ?? ""}\n${projectId}\n${flowName}`;
      if (untrack(widget) && mountedFor !== key) {
        const sameFlow = mountedFor.endsWith(`\n${projectId}\n${flowName}`);
        if (!sameFlow || !untrack(dirty)) dropEditor();
        else return;
      }
      if (!value) return;
      const editor = untrack(widget);
      if (editor) {
        if (untrack(dirty) || value.summary?.hash === untrack(baseHash)) return;
        adopt(value, editor);
        return;
      }
      if (mountedFor === key) return;
      mountedFor = key;
      void import("./flowEditor")
        .then(({ mountFlowEditor }) => {
          // Another flow or daemon took the pane while the editor loaded.
          if (mountedFor !== key) return;
          // A newer saved version may have arrived meanwhile.
          adopt(untrack(source) ?? value);
          setEditorEndpoint(daemon);
          setWidget(
            mountFlowEditor(host, {
              ...baseline,
              name: flowName,
              file: untrack(file),
              editable: true,
              changed: () => {
                setDraftRevision(untrack(draftRevision) + 1);
                const now = untrack(widget)?.texts();
                setDirty(!!now && (now.text !== baseline.text || now.testText !== baseline.testText));
              },
              save: () => void save(),
              check: (draft) => check(draft),
            }),
          );
        })
        .catch((failure: unknown) => {
          if (mountedFor === key) mountedFor = "";
          noteFailedImport(failure);
          setError(isFailedImport(failure) ? FAILED_PART : describeError(failure));
        });
    },
  );

  const summary = () => source()?.summary;
  /** The editor's text belongs to a daemon the client no longer talks to. */
  const stale = () => !!widget() && editorEndpoint() !== endpoint();
  const newerSaved = () => {
    const saved = summary()?.hash;
    return !stale() && dirty() && !!saved && saved !== baseHash();
  };
  /** Requests go out only for the editor's own daemon and flow. */
  const current = (daemon: number | undefined, projectId: string, flowName: string) =>
    daemon === untrack(editorEndpoint) &&
    daemon === app.hub.endpointIdentity.get() &&
    projectId === untrack(project) &&
    flowName === untrack(name);

  async function check(draft: FlowTexts): Promise<readonly FlowDiagnostic[] | null> {
    const [daemon, projectId, flowName] = [app.hub.endpointIdentity.get(), project(), name()];
    if (!current(daemon, projectId, flowName)) return null;
    const ticket = diagnosticsOrder.begin(untrack(draftRevision));
    try {
      const reply = await flows.check({ project: projectId, name: flowName, ...draft, runTests: false });
      if (!current(daemon, projectId, flowName)) return null;
      // A newer reply for this draft already published: the linter keeps showing that one.
      if (!diagnosticsOrder.accept(ticket, untrack(draftRevision))) return untrack(diagnostics);
      setCheckError(null);
      setDiagnostics(reply.diagnostics);
      return reply.diagnostics;
    } catch (failure) {
      if (current(daemon, projectId, flowName)) setCheckError(describeError(failure));
      return null;
    }
  }

  async function runTests(): Promise<void> {
    const editor = widget();
    if (!editor || testing() || stale()) return;
    const [daemon, projectId, flowName] = [app.hub.endpointIdentity.get(), project(), name()];
    const revision = draftRevision();
    const checked = diagnosticsOrder.begin(revision);
    const tested = testsOrder.begin(revision);
    setTesting(true);
    try {
      const reply = await flows.check({ project: projectId, name: flowName, ...editor.texts(), runTests: true });
      if (!current(daemon, projectId, flowName) || editor !== widget()) return;
      setCheckError(null);
      if (diagnosticsOrder.accept(checked, untrack(draftRevision))) setDiagnostics(reply.diagnostics);
      // Results for an earlier draft still show, marked as such, until a newer run lands.
      if (testsOrder.accept(tested, untrack(draftRevision), true)) setTests({ results: reply.tests, revision });
    } catch (failure) {
      if (current(daemon, projectId, flowName)) setCheckError(describeError(failure));
    } finally {
      setTesting(false);
    }
  }

  async function save(): Promise<void> {
    const editor = widget();
    if (!editor || saving() || !dirty()) return;
    if (stale()) {
      setError("This draft was written against another daemon; it cannot be saved here.");
      return;
    }
    const draft = editor.texts();
    const ticket = diagnosticsOrder.begin(draftRevision());
    setSaving(true);
    setError(null);
    try {
      const reply = await flows.save({
        project: project(),
        name: name(),
        text: draft.text,
        testText: draft.testText,
        // Always the version the draft started from: without one the daemon only creates.
        baseHash: baseHash(),
      });
      if (editor !== widget()) return;
      baseline = draft;
      setBaseHash(reply.summary?.hash ?? "");
      setConflict(false);
      if (diagnosticsOrder.accept(ticket, untrack(draftRevision), true)) setDiagnostics(reply.diagnostics);
      const now = editor.texts();
      setDirty(now.text !== draft.text || now.testText !== draft.testText);
      // Tests run on save: the list shows what the saved version does.
      void runTests();
    } catch (failure) {
      if (failure instanceof FlowConflict || failure instanceof FlowExists) setConflict(true);
      else setError(describeError(failure));
    } finally {
      setSaving(false);
    }
  }

  /**
   * Load the saved version, read afresh. A draft is replaced only after a successful read,
   * and only if it did not change while the read was under way.
   */
  function reload(): void {
    const run = async () => {
      const editor = widget();
      const revision = draftRevision();
      const daemon = endpoint();
      setReloading(true);
      setError(null);
      try {
        const value = await flows.reload(project(), name());
        if (editor !== widget() || daemon !== app.hub.endpointIdentity.get()) return;
        if (draftRevision() !== revision) {
          setError("Your draft changed while the saved version loaded, so it was kept. Load it again to discard it.");
          return;
        }
        adopt(value, editor);
      } catch (failure) {
        setError(`Could not load the saved version: ${describeError(failure)}`);
      } finally {
        setReloading(false);
      }
    };
    if (dirty()) confirmDialog("Discard your changes and load the saved flow?", () => void run(), true);
    else void run();
  }

  function show(next: FlowFile): void {
    setFile(next);
    widget()?.show(next);
  }

  async function setMode(mode: FlowMode): Promise<void> {
    await settings({ mode });
  }

  async function settings(body: { mode?: string; approved?: boolean }): Promise<void> {
    if (settingsBusy() || stale()) return;
    setSettingsBusy(true);
    setError(null);
    try {
      await flows.settings(project(), name(), body);
    } catch (failure) {
      setError(describeError(failure));
    } finally {
      setSettingsBusy(false);
    }
  }

  const counts = createMemo(() => diagnosticCounts(diagnostics(), name()));
  const mode = () => flowMode(summary()?.mode);
  const failedTests = () => tests()?.results.filter((test) => !test.passed).length ?? 0;

  return (
    <section class="flow-view">
      <header class="flow-header">
        <div class="flow-title">
          <h1>{summary()?.title || name()}</h1>
          <span class="flows-dim">
            {projectLabel(catalog(), project())} · {name()}.star
            <Show when={summary()}>{(saved) => <> · owner {ownerLabel(saved().owner)}</>}</Show>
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
                  !summary() || settingsBusy() || stale() || (mode() !== each && !!modeBlocked(summary()!, each))
                }
                title={(summary() && mode() !== each && modeBlocked(summary()!, each)) || MODE_LABELS[each]}
                onClick={() => mode() !== each && void setMode(each)}
              >
                {MODE_LABELS[each]}
              </button>
            )}
          </For>
        </div>
        <Button kind="primary" disabled={!widget() || !dirty() || saving() || stale()} onClick={() => void save()}>
          <Icon slot="save" /> Save
        </Button>
      </header>
      <Show when={summary()?.approval === "pending"}>
        <div class="flow-banner pending">
          <span>{ownerLabel(summary()?.owner ?? "")} wrote this flow. It stays off until you approve it.</span>
          <Button disabled={settingsBusy() || dirty() || stale()} onClick={() => void settings({ approved: true })}>
            Approve
          </Button>
        </div>
      </Show>
      <Show when={summary() && !summary()!.valid}>
        <div class="flow-banner invalid">
          The saved version has errors or failing tests: it cannot run until they are fixed.
        </div>
      </Show>
      <Show when={stale()}>
        <div class="flow-banner conflict" role="alert">
          <span>
            The client now talks to another daemon. This draft came from the previous one: copy what you need, then
            discard it to load this daemon's flow.
          </span>
          <Button onClick={() => confirmDialog("Discard this draft?", discardDraft, true)}>Discard draft</Button>
        </div>
      </Show>
      <Show when={conflict() || newerSaved()}>
        <div class="flow-banner conflict" role="alert">
          <span>
            {conflict()
              ? "Not saved: this flow was changed elsewhere since you opened it."
              : "This flow was saved elsewhere while you edit it; saving your draft will be refused."}
          </span>
          <Button disabled={reloading()} onClick={reload}>
            Load the saved version
          </Button>
        </div>
      </Show>
      <Status
        busy={saving() || reloading() || (loading() && !source())}
        error={error() ?? (source() ? null : loadError())}
      >
        {saving() ? "Saving…" : reloading() ? "Loading the saved version…" : undefined}
      </Status>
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
        <Button disabled={!widget() || testing() || stale()} onClick={() => void runTests()}>
          {testing() ? "Testing…" : "Run tests"}
        </Button>
        <Show when={source() && !dirty() && !stale()}>
          <Button disabled={reloading()} onClick={reload}>
            Reload
          </Button>
        </Show>
      </nav>
      <Show when={checkError()}>
        <div class="status-line error">Checking failed: {checkError()}</div>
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
              <Show when={run().revision !== draftRevision()}>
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
    </section>
  );
}
