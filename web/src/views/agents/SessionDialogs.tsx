import { createSignal, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { labelError } from "../../sidebar/agents/agentModel";
import { Button, Field, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useSubmission } from "../../ui/kit/submission";
import { openTerminal, showActionError } from "./sessionUi";
import "./agents.css";

/** Open a host shell in a project's main checkout (or home) without a dialog. */
export function openHostShell(app: AppContext, project: string): void {
  void app.services.sessions
    .shell(project, "")
    .then((session) => openTerminal(app, session.name))
    .catch((error) => showActionError("Could not open a host shell", error));
}

export function openLabelDialog(session: SessionView): void {
  openDialog("Change session label", (close) => <LabelDialog session={session} close={close} />);
}

function LabelDialog(props: { session: SessionView; close: () => void }) {
  const { sessions } = useApp().services;
  const [label, setLabel] = createSignal(props.session.label);
  const submit = useSubmission();
  const save = (value: string) => {
    if (!labelError(value)) void submit.run(() => sessions.label(props.session, value.trim()), props.close);
  };
  return (
    <form
      class="agent-form"
      onSubmit={(event) => {
        event.preventDefault();
        save(label());
      }}
    >
      <p class="dialog-note">
        {props.session.host
          ? "Set a fixed label for this host terminal. Leave it blank to use its terminal title."
          : "Set a fixed label. Leave it blank to use the generated title."}
      </p>
      <Field label="Label">
        <TextInput initial={props.session.label} autofocus onInput={setLabel} />
      </Field>
      <Status busy={submit.busy()} error={labelError(label()) ?? submit.error()} />
      <footer class="dialog-actions">
        <Button disabled={submit.busy()} onClick={props.close}>
          Cancel
        </Button>
        <Show when={label().trim()}>
          <Button kind="danger" disabled={submit.busy()} onClick={() => save("")}>
            Remove
          </Button>
        </Show>
        <span class="dialog-actions-gap" />
        <Button kind="primary" type="submit" disabled={submit.busy() || !!labelError(label())}>
          Save
        </Button>
      </footer>
    </form>
  );
}
