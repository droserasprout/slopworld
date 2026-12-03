import { createSignal, Show } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { Task } from "../../protocol/gen/slopworld_pb";
import { Checkbox, Field, Select, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { FormActions, ProjectField, useResource, useSubmission, WorktreeField } from "./forms";
import { openTerminal, showActionError } from "./sessionUi";

export function openWorkerDialog(project = ""): void {
  openDialog("Spawn worker", (close) => <WorkerDialog close={close} project={project} />, { wide: true });
}

function WorkerDialog(props: { close: () => void; project: string }) {
  const app = useApp();
  const { launchCatalog, tasks } = app.services;
  const templates = useResource(launchCatalog.templates);
  const templateError = useValue(launchCatalog.templates.error);
  const [name, setName] = createSignal("");
  const [project, setProject] = createSignal(props.project);
  const [worktree, setWorktree] = createSignal("");
  const [worktreeName, setWorktreeName] = createSignal("");
  const [base, setBase] = createSignal("");
  const [template, setTemplate] = createSignal("");
  const [body, setBody] = createSignal("");
  const [durable, setDurable] = createSignal(true);
  const submit = useSubmission();

  return (
    <form class="agent-form" onSubmit={(event) => {
      event.preventDefault();
      void submit.run(async () => {
        if (!project() || !template() || !body().trim()) {
          throw new Error("Choose a project and template, and enter an assignment.");
        }
        const newWorktree = worktree() === "@new";
        const generation = requireConnection(app.hub);
        const result = await tasks.spawn({
          name: name().trim() || undefined,
          project: project(),
          worktree: newWorktree ? undefined : worktree(),
          newWorktree,
          worktreeName: newWorktree ? worktreeName().trim() || undefined : undefined,
          base: newWorktree ? base().trim() || undefined : undefined,
          template: template(),
          body: body().trim(),
          durable: durable(),
        });
        if (newWorktree) void app.services.projects.catalog.refresh();
        return { generation, result };
      }, ({ generation, result }) => {
        const id = result.task?.id;
        const name = result.worker?.session;
        props.close();
        if (!id) return;
        app.workspace.open("task-conversation", { id }, { reuseBy: ["id"] });
        if (name) {
          void app.services.sessions.waitForWorker(generation, name, id).then((session) => {
            if (session.runtime?.alive) openTerminal(app, session.name);
          }).catch((error) => showActionError("Could not open worker terminal", error));
        }
      });
    }}>
      <fieldset class="agent-fields" disabled={submit.busy()}>
        <div class="agent-grid">
          <ProjectField value={project()} onChange={(value) => { setProject(value); setWorktree(""); }} />
          <Field label="Template" error={templateError()}>
            <Select value={template} onChange={setTemplate} options={[
              { value: "", label: "Choose a template" },
              ...(templates() ?? []).map(({ name }) => ({ value: name, label: name })),
            ]} />
          </Field>
          <Field label="Worker name" hint="Leave blank to have the daemon choose a name">
            <TextInput onInput={setName} />
          </Field>
          <Show when={project()} keyed>
            {(name) => <WorktreeField project={name} value={worktree()} onChange={setWorktree} allowNew />}
          </Show>
          <Show when={worktree() === "@new"}>
            <Field label="Worktree name"><TextInput initial={worktreeName()} onInput={setWorktreeName} /></Field>
            <Field label="Base ref"><TextInput initial={base()} onInput={setBase} placeholder="Project HEAD" /></Field>
          </Show>
        </div>
        <Field label="Assignment"><TextArea rows={6} onInput={setBody} /></Field>
        <Checkbox checked={durable} onChange={setDurable} label="Keep worker session after exit" />
      </fieldset>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Spawn worker" />
    </form>
  );
}

export function openAssignmentDialog(): void {
  openDialog("Assign a task", (close) => <AssignmentDialog close={close} />);
}

function AssignmentDialog(props: { close: () => void }) {
  const { sessions, tasks } = useApp().services;
  const choices = useValue(sessions.catalog.value);
  const [recipient, setRecipient] = createSignal("");
  const [body, setBody] = createSignal("");
  const submit = useSubmission();
  return (
    <form class="agent-form" onSubmit={(event) => {
      event.preventDefault();
      void submit.run(async () => {
        if (!recipient() || !body().trim()) throw new Error("Choose an agent and enter an assignment.");
        await tasks.assign(recipient(), body().trim());
      }, props.close);
    }}>
      <Field label="Agent">
        <Select value={recipient} onChange={setRecipient} options={[
          { value: "", label: "Choose an agent" },
          ...(choices() ?? []).filter((session) => !session.host && (!session.ephemeral || session.worker?.enabled))
            .map((session) => ({ value: session.name, label: session.label || session.name })),
        ]} />
      </Field>
      <Field label="Assignment"><TextArea rows={6} onInput={setBody} /></Field>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Assign task" />
    </form>
  );
}

export function openTaskReply(task: Task, status?: string): void {
  const title = status === "done" ? "Finish task" : status === "failed" ? "Fail task" : "Send follow-up";
  openDialog(title, (close) => <TaskReply id={task.id} title={title} status={status} close={close} />);
}

function TaskReply(props: { id: string; title: string; status?: string; close: () => void }) {
  const { tasks } = useApp().services;
  const submit = useSubmission();
  const [text, setText] = createSignal("");
  return (
    <form class="agent-form" onSubmit={(event) => {
      event.preventDefault();
      void submit.run(async () => {
        if (props.status) await tasks.update(props.id, props.status, text().trim());
        else {
          if (!text().trim()) throw new Error("Enter a follow-up message.");
          await tasks.followup(props.id, text().trim());
        }
      }, props.close);
    }}>
      <Field label={props.status ? "Result note" : "Message"}><TextArea rows={5} onInput={setText} /></Field>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit={props.title} />
    </form>
  );
}
