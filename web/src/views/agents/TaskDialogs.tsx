import { createEffect, createSignal, Show } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import { HOST } from "../../app/services/tasks";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Select, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { canCreateWorktree, ProjectField, useResource, WorktreeField } from "./forms";
import { openTerminal, showActionError } from "./sessionUi";
import { workerRequest } from "./workerDraft";

const lastWorktree = new Map<string, string>();

/** Prefill and follow-up for a dialog opened from a board card (`BoardView.Tasks`). */
export interface TaskDialogOptions {
  readonly body?: string;
  /** Called with the created task's ID, which the card then links. */
  readonly created?: (task: string) => void;
}

export function openWorkerDialog(project = "", caller?: string, options: TaskDialogOptions = {}): void {
  openDialog(
    "Spawn worker",
    (close) => <WorkerDialog project={project} caller={caller} close={close} options={options} />,
    {
      wide: true,
      resizable: true,
      minSize: "initial",
    },
  );
}

function WorkerDialog(props: { close: () => void; project: string; caller?: string; options: TaskDialogOptions }) {
  const app = useApp();
  const {
    hub,
    services: { launchCatalog, tasks, projects, sessions },
  } = app;
  const generation = hub.generation;
  const templates = useResource(launchCatalog.templates);
  const templateError = useValue(launchCatalog.templates.error);
  const agents = useValue(hub.sessions);
  const entries = useValue(projects.catalog.value);
  const [name, setName] = createSignal("");
  const [project, setProject] = createSignal(props.project);
  const worktreeKey = (project: string) => `${hub.endpointIdentity.get()}\n${project}`;
  const [worktree, setWorktree] = createSignal(lastWorktree.get(worktreeKey(props.project)) ?? "@new");
  const [worktreeName, setWorktreeName] = createSignal("");
  const [base, setBase] = createSignal("");
  const [caller, setCaller] = createSignal(props.caller ?? "");
  const [template, setTemplate] = createSignal<string>();
  const [body, setBody] = createSignal(props.options.body ?? "");
  const [durable, setDurable] = createSignal(true);
  const [attempt, retryBase] = createSignal(0);
  const [resolved, setResolved] = createSignal({ key: "", commit: "", error: "", busy: false });
  const submit = useSubmission();

  const callers = () =>
    agents()
      .filter((agent) => !agent.host && agent.project === project())
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  const available = () => {
    const policy = callers().find((agent) => agent.name === caller())?.launch?.workers;
    return (templates() ?? [])
      .filter(
        ({ name }) => !caller() || (!!policy?.enabled && (policy.allTemplates || policy.templates.includes(name))),
      )
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  };
  const selection = () => template() ?? available()[0]?.name ?? "";
  const newWorktree = () => worktree() === "@new";
  const keyOf = (project: string, caller: string, base: string) => JSON.stringify([project, caller, base]);
  const baseKey = () => keyOf(project(), caller(), base().trim());
  const commit = () => (resolved().key === baseKey() ? resolved().commit : "");
  const ready = () =>
    !!(
      project() &&
      body().trim() &&
      available().some(({ name }) => name === selection()) &&
      (!newWorktree() || commit())
    );

  createEffect(
    () => [(entries() ?? []).find((entry) => entry.project.name === project() && !entry.error), worktree()] as const,
    ([entry, id]) => {
      if (entry && id === "@new" && !canCreateWorktree(entry.worktrees)) setWorktree("");
      if (entry && id && id !== "@new" && !entry.worktrees.some((tree) => tree.id === id && tree.phase === "ready")) {
        setWorktree("");
      }
    },
  );

  createEffect(
    () => [project(), caller(), base().trim(), newWorktree(), attempt()] as const,
    ([project, caller, base, newWorktree]) => {
      if (!project || !newWorktree) return;
      const key = keyOf(project, caller, base);
      let active = true;
      setResolved({ key, commit: "", error: "", busy: true });
      const timer = setTimeout(async () => {
        try {
          requireConnection(hub, generation);
          const { commit } = await hub.call("worktreePreview", "POST", {
            body: { project, base },
            caller: caller || HOST,
          });
          requireConnection(hub, generation);
          if (!commit) throw new Error("The daemon did not return a base revision.");
          if (active) setResolved({ key, commit, error: "", busy: false });
        } catch (error) {
          if (active) setResolved({ key, commit: "", error: describeError(error), busy: false });
        }
      }, 200);
      return () => {
        active = false;
        clearTimeout(timer);
      };
    },
  );

  const chooseCaller = (value: string) => {
    const selected = selection();
    setCaller(value);
    setTemplate(available().some(({ name }) => name === selected) ? selected : "");
  };

  return (
    <form
      class="agent-form"
      aria-busy={submit.busy() ? "true" : "false"}
      onSubmit={(event) => {
        event.preventDefault();
        void submit.run(
          async () => {
            requireConnection(hub, generation);
            if (!ready())
              throw new Error(
                "Choose a project and available template, resolve the base for a new worktree, and enter a task.",
              );
            const requestedProject = project();
            const checkout = worktree();
            const resolvedBase = commit();
            if (
              checkout &&
              checkout !== "@new" &&
              !(entries() ?? []).some(
                ({ project, worktrees }) =>
                  project.name === requestedProject &&
                  worktrees.some(({ id, phase }) => id === checkout && phase === "ready"),
              )
            ) {
              throw new Error("Choose an available worktree.");
            }
            const result = await tasks.spawn(
              workerRequest({
                name: name(),
                project: requestedProject,
                worktree: checkout,
                worktreeName: worktreeName(),
                commit: resolvedBase,
                template: selection(),
                body: body(),
                durable: durable(),
              }),
              caller() || undefined,
            );
            lastWorktree.set(worktreeKey(requestedProject), checkout);
            return { result, checkout };
          },
          ({ result, checkout }) => {
            const id = result.task?.id;
            const name = result.worker?.session;
            props.close();
            if (id) props.options.created?.(id);
            if (id && name) {
              void sessions
                .waitForWorker(generation, name, id)
                .then((session) => {
                  if (checkout === "@new")
                    void projects.catalog.refresh().then(() => {
                      if (generation === hub.generation) projects.includeCheckout(session.project, session.worktree);
                    });
                  if (session.runtime?.alive) openTerminal(app, session.name);
                })
                .catch((error) => showActionError("Could not open worker terminal", error));
            }
          },
        );
      }}
    >
      <fieldset class="agent-fields" disabled={submit.busy()}>
        <Field label="Caller">
          <Select
            value={caller}
            onChange={chooseCaller}
            disabled={!!props.caller}
            options={[
              { value: "", label: "You (host)" },
              ...callers().map((agent) => ({ value: agent.name, label: `${agent.name} · ${agent.project}` })),
            ]}
          />
        </Field>
        <Show
          when={props.project}
          fallback={
            <ProjectField
              value={project()}
              onChange={(value) => {
                setProject(value);
                setWorktree(lastWorktree.get(worktreeKey(value)) ?? "@new");
                setCaller("");
                setTemplate(undefined);
              }}
            />
          }
        >
          <Field label="Project">
            <output>{props.project}</output>
          </Field>
        </Show>
        <Field label="Template" error={templateError()}>
          <Select
            value={selection}
            onChange={setTemplate}
            disabled={!available().length}
            options={[
              { value: "", label: "Choose a template" },
              ...available().map(({ name, description }) => ({
                value: name,
                label: description ? `${name} · ${description}` : name,
              })),
            ]}
          />
        </Field>
        <Field label="Worker name" hint="Leave blank to have the daemon choose a name">
          <TextInput onInput={setName} />
        </Field>
        <Show when={project()}>
          {(name) => <WorktreeField project={name()} value={worktree()} onChange={setWorktree} allowNew />}
        </Show>
        <Show when={project() && newWorktree()}>
          <Field label="Base revision" hint="Leave blank to use the caller’s HEAD.">
            <TextInput value={base()} onInput={setBase} monospace />
          </Field>
          <Field label="Worktree name (optional)">
            <TextInput value={worktreeName()} onInput={setWorktreeName} />
          </Field>
          <Status>The new worktree uses committed files. Uncommitted changes stay in the caller’s checkout.</Status>
          <div class="agent-toolbar">
            <Button disabled={resolved().busy} onClick={() => retryBase((value) => value + 1)}>
              Resolve base
            </Button>
            <Status busy={resolved().busy} error={resolved().error}>
              {commit()}
            </Status>
          </div>
        </Show>
        <Field label="Task">
          <TextArea rows={6} initial={body()} onInput={setBody} />
        </Field>
        <Checkbox checked={durable} onChange={setDurable} label="Keep worker after exit" />
      </fieldset>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Spawn" disabled={!ready()} />
    </form>
  );
}

export function openAssignmentDialog(recipient = "", options: TaskDialogOptions = {}): void {
  openDialog(
    recipient ? `Delegate task to '${recipient}'` : "Delegate task",
    (close) => <AssignmentDialog recipient={recipient} close={close} options={options} />,
    { resizable: true, minSize: "initial" },
  );
}

/** Who can receive a task; also gates Add › Task. */
export function eligibleRecipient(session: Pick<SessionView, "host" | "ephemeral" | "name">): boolean {
  return !session.host && !session.ephemeral && !!session.name;
}

function AssignmentDialog(props: { recipient: string; close: () => void; options: TaskDialogOptions }) {
  const app = useApp();
  const { tasks } = app.services;
  const generation = app.hub.generation;
  const choices = useValue(app.hub.sessions);
  const [recipient, setRecipient] = createSignal(props.recipient);
  const [body, setBody] = createSignal(props.options.body ?? "");
  const submit = useSubmission();
  const candidates = () =>
    choices()
      .filter(eligibleRecipient)
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  const ready = () => !!body().trim() && candidates().some(({ name }) => name === recipient());
  return (
    <form
      class="agent-form"
      aria-busy={submit.busy() ? "true" : "false"}
      onSubmit={(event) => {
        event.preventDefault();
        void submit.run(
          async () => {
            requireConnection(app.hub, generation);
            if (!ready()) throw new Error("Choose an available agent and enter a task.");
            return tasks.assign(recipient(), body().trim());
          },
          (task) => {
            props.close();
            if (task) props.options.created?.(task);
          },
        );
      }}
    >
      <fieldset class="agent-fields" disabled={submit.busy()}>
        <Field label="Agent">
          <Select
            value={recipient}
            onChange={setRecipient}
            options={[
              { value: "", label: "Select an agent" },
              ...candidates().map((session) => ({
                value: session.name,
                label: `${session.name} · ${session.project || "no project"}`,
              })),
            ]}
          />
        </Field>
        <Field label="Task">
          <TextArea rows={6} initial={body()} onInput={setBody} />
        </Field>
      </fieldset>
      <FormActions
        close={props.close}
        busy={submit.busy()}
        error={submit.error()}
        submit="Delegate"
        disabled={!ready()}
      />
    </form>
  );
}
