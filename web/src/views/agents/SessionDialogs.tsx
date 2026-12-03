import { createSignal, For, Show } from "solid-js";
import { useApp, type AppContext } from "../../app/context";
import type { SessionView, StoredState } from "../../protocol/gen/slopworld_pb";
import { Button, Field, Status, TextInput } from "../../ui/kit/Fields";
import { confirmAction, openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { ProjectField, useResource, WorktreeField } from "./forms";
import { openTerminal, showActionError } from "./sessionUi";
import "./agents.css";

export function openShellDialog(project = ""): void {
  openDialog("New host shell", (close) => <ShellDialog close={close} project={project} />);
}

/** Open a host shell in a project's main checkout (or home) without a dialog. */
export function openHostShell(app: AppContext, project: string): void {
  void app.services.sessions.shell(project, "").then((session) => openTerminal(app, session.name))
    .catch((error) => showActionError("Could not open a host shell", error));
}

function ShellDialog(props: { close: () => void; project: string }) {
  const app = useApp();
  const [project, setProject] = createSignal(props.project);
  const [worktree, setWorktree] = createSignal("");
  const submit = useSubmission();
  return (
    <form class="agent-form" onSubmit={(event) => {
      event.preventDefault();
      void submit.run(() => app.services.sessions.shell(project(), worktree()), (session) => {
        props.close();
        openTerminal(app, session.name);
      });
    }}>
      <ProjectField value={project()} optional onChange={(name) => { setProject(name); setWorktree(""); }} />
      <Show when={project()} keyed>
        {(name) => <WorktreeField project={name} value={worktree()} onChange={setWorktree} />}
      </Show>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Open shell" />
    </form>
  );
}

export function openLabelDialog(session: SessionView): void {
  openDialog("Change session label", (close) => <LabelDialog session={session} close={close} />);
}

function LabelDialog(props: { session: SessionView; close: () => void }) {
  const { sessions } = useApp().services;
  const [label, setLabel] = createSignal(props.session.label);
  const submit = useSubmission();
  return (
    <form class="agent-form" onSubmit={(event) => {
      event.preventDefault();
      void submit.run(() => sessions.label(props.session, label()), props.close);
    }}>
      <Field label="Label"><TextInput initial={props.session.label} onInput={setLabel} /></Field>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit="Save label" />
    </form>
  );
}

export function openTrashDialog(): void {
  openDialog("Agent trash", (close) => <TrashDialog close={close} />);
}

function TrashDialog(props: { close: () => void }) {
  const app = useApp();
  const { storage } = app.services.sessions;
  const entries = useResource(storage);
  const error = useValue(storage.error);
  const loading = useValue(storage.loading);
  const submit = useSubmission();
  const trashed = () => entries()?.filter(({ kind }) => kind === "trash") ?? [];
  const purge = (entry: StoredState) => confirmAction(
    "Permanently delete private state",
    `Permanently delete the archived state for ${entry.session || entry.key}?`,
    "Delete permanently",
    () => void submit.run(() => app.services.sessions.purge(entry.key)),
    true,
  );
  return (
    <div class="agent-form">
      <Status busy={loading() || submit.busy()} error={submit.error() ?? error()} />
      <ul class="agent-list">
        <For each={trashed()} keyed={(entry) => entry.key}
          fallback={<Show when={entries() && !loading()}><li>Trash is empty.</li></Show>}>
          {(entry) => <li class="agent-toolbar">
            <span class="agent-grow">{entry().session || entry().key}
              <small class="agent-meta">{entry().project}</small>
            </span>
            <Button disabled={submit.busy()} onClick={() => {
              void submit.run(() => app.services.sessions.restore(entry().key), (session) => {
                props.close();
                openTerminal(app, session.name);
              });
            }}>Restore</Button>
            <Button kind="danger" disabled={submit.busy()} onClick={() => purge(entry())}>Delete</Button>
          </li>}
        </For>
      </ul>
      <footer class="dialog-actions"><Button onClick={props.close}>Close</Button></footer>
    </div>
  );
}
