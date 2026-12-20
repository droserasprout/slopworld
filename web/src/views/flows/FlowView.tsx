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
  type FlowMode,
  flowMode,
  type HeldFlow,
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
  const project = () => props.pane.props.project ?? "";
  const name = () => props.pane.props.name ?? "";

  const [held, setHeld] = createSignal<HeldFlow>();
  const [source, setSource] = createSignal<FlowSource | null>(null);
  const [loadError, setLoadError] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [widget, setWidget] = createSignal<FlowEditor>();
  const [file, setFile] = createSignal<FlowFile>("flow");
  const [dirty, setDirty] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [conflict, setConflict] = createSignal(false);
  const [checkError, setCheckError] = createSignal<string | null>(null);
  const [diagnostics, setDiagnostics] = createSignal<readonly FlowDiagnostic[]>([]);
  const [tests, setTests] = createSignal<readonly FlowTestResult[] | null>(null);
  const [testing, setTesting] = createSignal(false);
  const [settingsBusy, setSettingsBusy] = createSignal(false);
  /** The saved texts and hash the draft started from. */
  let baseline: FlowTexts = { text: "", testText: "" };
  const [baseHash, setBaseHash] = createSignal("");
  let host!: HTMLDivElement;

  // The saved source of the flow this pane names, held while the pane lives.
  createEffect(
    () => [project(), name()] as const,
    ([projectId, flowName]) => {
      if (!projectId || !flowName) return;
      const flow = flows.watchSource(projectId, flowName);
      setHeld(flow);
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

  /** The flow the editor was mounted for; a pane reused for another flow mounts afresh. */
  let mountedFor = "";

  /** Show a saved version: the editor takes it unless it holds a draft. */
  createEffect(
    () => [source(), project(), name()] as const,
    ([value, projectId, flowName]) => {
      const key = `${projectId}\n${flowName}`;
      let editor = untrack(widget);
      if (editor && mountedFor !== key) {
        editor.destroy();
        editor = undefined;
        setWidget(undefined);
        setDirty(false);
        setConflict(false);
        setCheckError(null);
        setTests(null);
      }
      if (!value) return;
      if (editor) {
        if (untrack(dirty)) return;
        if (value.summary?.hash === untrack(baseHash)) return;
        baseline = texts(value);
        setBaseHash(value.summary?.hash ?? "");
        setDiagnostics(value.diagnostics);
        setTests(null);
        editor.reset(baseline);
        return;
      }
      if (mountedFor === key) return;
      mountedFor = key;
      baseline = texts(value);
      setBaseHash(value.summary?.hash ?? "");
      setDiagnostics(value.diagnostics);
      void import("./flowEditor")
        .then(({ mountFlowEditor }) => {
          // Another flow took the pane while the editor loaded.
          if (mountedFor !== key) return;
          // A newer saved version may have arrived meanwhile.
          const latest = untrack(source);
          if (latest) {
            baseline = texts(latest);
            setBaseHash(latest.summary?.hash ?? "");
            setDiagnostics(latest.diagnostics);
          }
          setWidget(
            mountFlowEditor(host, {
              ...baseline,
              name: flowName,
              file: untrack(file),
              editable: true,
              changed: () => {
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
  const newerSaved = () => {
    const saved = summary()?.hash;
    return dirty() && !!saved && saved !== baseHash();
  };

  async function check(draft: FlowTexts): Promise<readonly FlowDiagnostic[] | null> {
    const [projectId, flowName] = [project(), name()];
    try {
      const reply = await flows.check({ project: projectId, name: flowName, ...draft, runTests: false });
      if (projectId !== project() || flowName !== name()) return null;
      setCheckError(null);
      setDiagnostics(reply.diagnostics);
      return reply.diagnostics;
    } catch (failure) {
      if (projectId === project() && flowName === name()) setCheckError(describeError(failure));
      return null;
    }
  }

  async function runTests(): Promise<void> {
    const editor = widget();
    if (!editor || testing()) return;
    const [projectId, flowName] = [project(), name()];
    setTesting(true);
    try {
      const reply = await flows.check({ project: projectId, name: flowName, ...editor.texts(), runTests: true });
      if (projectId !== project() || flowName !== name()) return;
      setCheckError(null);
      setDiagnostics(reply.diagnostics);
      setTests(reply.tests);
    } catch (failure) {
      if (projectId === project() && flowName === name()) setCheckError(describeError(failure));
    } finally {
      setTesting(false);
    }
  }

  async function save(): Promise<void> {
    const editor = widget();
    if (!editor || saving() || !dirty()) return;
    const draft = editor.texts();
    setSaving(true);
    setError(null);
    try {
      const reply = await flows.save({
        project: project(),
        name: name(),
        text: draft.text,
        testText: draft.testText,
        baseHash: baseHash() || undefined,
      });
      if (editor !== widget()) return;
      baseline = draft;
      setBaseHash(reply.summary?.hash ?? "");
      setConflict(false);
      setDiagnostics(reply.diagnostics);
      const now = editor.texts();
      setDirty(now.text !== draft.text || now.testText !== draft.testText);
      // Tests run on save: the list shows what the saved version does.
      void runTests();
    } catch (failure) {
      if (failure instanceof FlowConflict) setConflict(true);
      else setError(describeError(failure));
    } finally {
      setSaving(false);
    }
  }

  /** Take the saved version, read again, dropping the draft. */
  function reload(): void {
    const editor = widget();
    const flow = held();
    const take = async () => {
      await flow?.refresh();
      const value = flow?.value.get();
      if (!editor || !value || editor !== widget()) return;
      baseline = texts(value);
      setBaseHash(value.summary?.hash ?? "");
      setDiagnostics(value.diagnostics);
      setTests(null);
      setConflict(false);
      setDirty(false);
      editor.reset(baseline);
    };
    if (dirty()) confirmDialog("Discard your changes and load the saved flow?", () => void take(), true);
    else void flow?.refresh();
  }

  function show(next: FlowFile): void {
    setFile(next);
    widget()?.show(next);
  }

  async function setMode(mode: FlowMode): Promise<void> {
    await settings({ mode });
  }

  async function settings(body: { mode?: string; approved?: boolean }): Promise<void> {
    if (settingsBusy()) return;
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
  const failedTests = () => tests()?.filter((test) => !test.passed).length ?? 0;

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
                disabled={!summary() || settingsBusy() || (mode() !== each && !!modeBlocked(summary()!, each))}
                title={(summary() && mode() !== each && modeBlocked(summary()!, each)) || MODE_LABELS[each]}
                onClick={() => mode() !== each && void setMode(each)}
              >
                {MODE_LABELS[each]}
              </button>
            )}
          </For>
        </div>
        <Button kind="primary" disabled={!widget() || !dirty() || saving()} onClick={() => void save()}>
          <Icon slot="save" /> Save
        </Button>
      </header>
      <Show when={summary()?.approval === "pending"}>
        <div class="flow-banner pending">
          <span>{ownerLabel(summary()?.owner ?? "")} wrote this flow. It stays off until you approve it.</span>
          <Button disabled={settingsBusy() || dirty()} onClick={() => void settings({ approved: true })}>
            Approve
          </Button>
        </div>
      </Show>
      <Show when={summary() && !summary()!.valid}>
        <div class="flow-banner invalid">
          The saved version has errors or failing tests: it cannot run until they are fixed.
        </div>
      </Show>
      <Show when={conflict() || newerSaved()}>
        <div class="flow-banner conflict" role="alert">
          <span>
            {conflict()
              ? "Not saved: this flow was changed elsewhere since you opened it."
              : "This flow was saved elsewhere while you edit it; saving your draft will be refused."}
          </span>
          <Button onClick={reload}>Load the saved version</Button>
        </div>
      </Show>
      <Status busy={saving() || (loading() && !source())} error={error() ?? (source() ? null : loadError())}>
        {saving() ? "Saving…" : undefined}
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
        <Button disabled={!widget() || testing()} onClick={() => void runTests()}>
          {testing() ? "Testing…" : "Run tests"}
        </Button>
        <Show when={source() && !dirty()}>
          <Button onClick={reload}>Reload</Button>
        </Show>
      </nav>
      <Show when={checkError()}>
        <div class="status-line error">Checking failed: {checkError()}</div>
      </Show>
      <div class="flow-editor" ref={host} />
      <Show when={tests()}>
        {(results) => (
          <section class="flow-tests" aria-label="Test results">
            <h2>
              Tests:{" "}
              {results().length
                ? failedTests()
                  ? `${plural(failedTests(), "failure", "failures")} of ${results().length}`
                  : `all ${results().length} passed`
                : "none found (write test_* functions in the test file)"}
            </h2>
            <ul>
              <For each={results()} keyed={(test) => test.name}>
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
