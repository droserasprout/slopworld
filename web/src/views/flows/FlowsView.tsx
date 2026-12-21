//! The Flows view: every flow by project with its mode, owner, approval and runs, and each
//! project's runs grouped by subject; create a flow (empty or a copy of a built-in template such
//! as Deliver) or open one in its page (`FlowView`). The flow list and the templates belong to
//! `FlowsService`, the runs to `RunsService`.

import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import {
  approvalLabel,
  type FlowMode,
  flowMode,
  flowNameError,
  flowsByProject,
  MODE_LABELS,
  newFlowSave,
} from "../../app/services/flows";
import type { FlowSummary, Project, RunSummary } from "../../protocol/gen/slopworld_pb";
import { Button, EmptyState, Field, Status, TextInput } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { openDialog } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { findView } from "../../workspace/layout";
import type { ViewDefinition, ViewProps } from "../registry";
import { RunsList } from "./RunsList";
import "./flows.css";

export const flowsView: ViewDefinition = {
  id: "flows",
  icon: "flows",
  title: () => "Flows",
  component: FlowsView,
};

/** F7: close Flows when focused, else open it or bring it forward. */
export function toggleFlows(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const flows = layout && findView(layout, "flows");
  if (!flows) app.workspace.open("flows");
  else if (app.workspace.focused.get() === flows.id) app.workspace.close(flows.id);
  else app.workspace.focus(flows.id);
}

/** One flow's page; opening it again brings the open page forward. */
function openFlow(app: AppContext, project: string, name: string): void {
  app.workspace.open("flow", { project, name }, { reuseBy: ["project", "name"] });
}

/** A project's display name from the catalog, else its ID. */
export function projectLabel(catalog: readonly { project: Project }[] | null, id: string): string {
  return catalog?.find((each) => each.project.id === id)?.project.name || id;
}

/** Who owns a flow, from the host's side. */
export function ownerLabel(owner: string): string {
  return !owner || owner === "host" ? "you" : owner;
}

function FlowsView(props: ViewProps) {
  const app = useApp();
  const { flows, projects, runs } = app.services;
  const list = useValue(flows.list.value);
  const loading = useValue(flows.list.loading);
  const error = useValue(flows.list.error);
  const catalog = useValue(projects.catalog.value);
  const [runList, setRunList] = createSignal<readonly RunSummary[]>([]);
  const [runsError, setRunsError] = createSignal<string | null>(null);

  createEffect(
    () => props.visible(),
    (visible) => {
      if (!visible) return;
      const releaseList = flows.watch();
      const releaseProjects = projects.catalog.retain();
      const held = runs.watchRuns();
      const offRuns = held.value.subscribe((reply) => setRunList(reply?.runs ?? []));
      const offError = held.error.subscribe((failure) => setRunsError(failure));
      setRunList(held.value.get()?.runs ?? []);
      return () => {
        offRuns();
        offError();
        held.release();
        releaseList();
        releaseProjects();
      };
    },
  );

  const groups = () => flowsByProject(list()?.flows ?? []);
  const runsOf = (project: string) => runList().filter((run) => run.project === project);
  /** Projects with runs but no flow listed (a flow deleted while its runs remain). */
  const runOnly = createMemo(() => {
    const listed = new Set(groups().map((group) => group.project));
    return [...new Set(runList().map((run) => run.project))].filter((project) => !listed.has(project));
  });

  return (
    <section class="flows-view">
      <header class="browse-toolbar flows-toolbar">
        <h1>Flows</h1>
        <Button onClick={() => void flows.list.refresh()} disabled={loading()}>
          Refresh
        </Button>
        <Show when={list()?.templates.length}>
          <Button onClick={() => newFlowDialog(undefined, list()?.templates[0]?.name)}>New from template</Button>
        </Show>
        <Button kind="primary" onClick={() => newFlowDialog()}>
          New flow
        </Button>
      </header>
      <Status busy={loading() && !list()} error={error()} />
      <Show when={list() && !groups().length}>
        <EmptyState>
          No flows yet. A flow is a Starlark program that reacts to what happens in a project: create one with New flow.
        </EmptyState>
      </Show>
      <For each={groups()} keyed={(group) => group.project}>
        {(group) => (
          <section class="flows-project">
            <h2>{projectLabel(catalog(), group().project)}</h2>
            <ul class="flows-list">
              <For each={group().flows} keyed={(flow) => flow.name}>
                {(flow) => <FlowRow flow={flow()} />}
              </For>
            </ul>
            <Show when={runsOf(group().project).length}>
              <h3 class="flows-runs-title">Runs</h3>
              <RunsList runs={runsOf(group().project)} showFlow />
            </Show>
          </section>
        )}
      </For>
      <For each={runOnly()}>
        {(project) => (
          <section class="flows-project">
            <h2>{projectLabel(catalog(), project)}</h2>
            <RunsList runs={runsOf(project)} showFlow />
          </section>
        )}
      </For>
      <Show when={runsError()}>
        <div class="status-line error">Runs could not be read: {runsError()}</div>
      </Show>
    </section>
  );
}

function FlowRow(props: { flow: FlowSummary }) {
  const app = useApp();
  const mode = (): FlowMode => flowMode(props.flow.mode);
  return (
    <li>
      <button type="button" class="flows-row" onClick={() => openFlow(app, props.flow.project, props.flow.name)}>
        <span class="flows-row-name">
          <Icon slot="flows" />
          <strong>{props.flow.title || props.flow.name}</strong>
          <Show when={props.flow.title && props.flow.title !== props.flow.name}>
            <span class="flows-dim">{props.flow.name}</span>
          </Show>
        </span>
        <span class="flows-row-meta">
          <span class={["flows-chip", `mode-${mode()}`]}>{MODE_LABELS[mode()]}</span>
          <Show when={!props.flow.valid}>
            <span class="flows-chip invalid" title="Errors or failing tests: it cannot run until they are fixed">
              invalid
            </span>
          </Show>
          <Show
            when={props.flow.approval === "pending"}
            fallback={
              <Show when={props.flow.approval}>
                <span class="flows-dim" title="Approval">
                  {approvalLabel(props.flow.approval)}
                </span>
              </Show>
            }
          >
            <span class="flows-chip pending" title="An agent wrote it: approve it before turning it on">
              {approvalLabel(props.flow.approval)}
            </span>
          </Show>
          <span class="flows-dim" title="Owner">
            {ownerLabel(props.flow.owner)}
          </span>
          <Show when={props.flow.liveRuns}>
            <span class="flows-dim">
              {props.flow.liveRuns === 1 ? "1 live run" : `${props.flow.liveRuns} live runs`}
            </span>
          </Show>
          <Show when={props.flow.needsYou}>
            <span class="flows-chip needs-you">
              {props.flow.needsYou === 1 ? "1 run needs you" : `${props.flow.needsYou} runs need you`}
            </span>
          </Show>
        </span>
        <Show when={props.flow.description}>
          <span class="flows-row-description">{props.flow.description}</span>
        </Show>
      </button>
    </li>
  );
}

/** Pick a project, a name and what to start from; the flow is saved and opened. `template`
 * preselects a built-in template by name. */
export function newFlowDialog(project?: string, template?: string): void {
  openDialog(template ? "New flow from template" : "New flow", (close) => (
    <NewFlowForm close={close} project={project} template={template} />
  ));
}

function NewFlowForm(props: { close: () => void; project?: string; template?: string }) {
  const app = currentApp();
  const { flows, projects } = app.services;
  const catalog = useValue(projects.catalog.value);
  const submit = useSubmission();
  const [project, setProject] = createSignal(() => props.project ?? "");
  const list = useValue(flows.list.value);
  const [templateName, setTemplateName] = createSignal(() => props.template ?? "");
  const template = () => list()?.templates.find((each) => each.name === templateName());
  const [name, setName] = createSignal(() => props.template ?? "");
  const [problem, setProblem] = createSignal<string | null>(null);
  // Opened from the palette, nothing else may be following the projects or the flows.
  onSettled(() => {
    const releaseProjects = projects.catalog.retain();
    const releaseFlows = flows.watch();
    return () => {
      releaseProjects();
      releaseFlows();
    };
  });
  const options = () =>
    (catalog() ?? [])
      .filter((entry) => entry.project.id)
      .map((entry) => ({ value: entry.project.id ?? "", label: entry.project.name || (entry.project.id ?? "") }));
  const taken = () =>
    (flows.list.value.get()?.flows ?? []).filter((flow) => flow.project === chosenProject()).map((flow) => flow.name);
  /** The picked project; with only one, that one. */
  const chosenProject = () => project() || (options().length === 1 ? options()[0]!.value : "");
  const accept = () => {
    const chosen = chosenProject();
    const text = name().trim();
    const error = chosen ? flowNameError(text, taken()) : "Pick a project.";
    setProblem(error);
    if (error) return;
    void submit.run(
      () => flows.save(newFlowSave(chosen, text, template())),
      () => {
        props.close();
        openFlow(app, chosen, text);
      },
    );
  };
  return (
    <form
      class="flows-new"
      onSubmit={(event) => {
        event.preventDefault();
        accept();
      }}
    >
      <Field label="Project">
        <Selector
          value={chosenProject}
          options={options()}
          placeholder="Pick a project"
          onChange={(value) => setProject(value)}
        />
      </Field>
      <Field label="Start from">
        <Selector
          value={templateName}
          options={[
            { value: "", label: "An empty flow" },
            ...(list()?.templates ?? []).map((each) => ({ value: each.name, label: `Template: ${each.name}` })),
          ]}
          onChange={(value) => {
            // A name still equal to the previous template's follows the new choice.
            if (!name() || name() === templateName()) setName(value);
            setTemplateName(value);
          }}
        />
      </Field>
      <Show when={template()?.description}>
        <p class="flows-template-description">{template()?.description}</p>
      </Show>
      <Field label="Name" hint="The file name: lowercase letters, digits, - and _." error={problem()}>
        <TextInput
          value={name()}
          placeholder="deliver"
          monospace
          autofocus
          onInput={(text) => {
            setName(text);
            setProblem(null);
          }}
        />
      </Field>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Create" />
    </form>
  );
}
