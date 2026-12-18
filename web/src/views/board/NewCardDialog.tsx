//! A new card from text picked elsewhere (a terminal selection): the user names it and
//! picks the board and column; the text becomes its description.

import { createMemo, createSignal, onCleanup, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Field, TextArea, TextInput } from "../../ui/kit/Fields";
import { showNotice } from "../../ui/kit/notice";
import { openDialog } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { boardLabel } from "./boardModel";

export function openNewCardDialog(description: string, project?: string): void {
  openDialog("New card", (close) => <NewCardDialog description={description} project={project} close={close} />);
}

function NewCardDialog(props: { description: string; project?: string; close: () => void }) {
  const app = useApp();
  const service = app.services.boards;
  onCleanup(service.watch());
  const catalog = useValue(service.catalog.value);
  const projects = useValue(app.services.projects.catalog.value);
  const boards = () => (catalog()?.boards ?? []).filter((board) => !board.archived);
  const [title, setTitle] = createSignal("");
  const [description, setDescription] = createSignal(props.description);
  const [picked, setPicked] = createSignal<string>();
  const [pickedColumn, setPickedColumn] = createSignal<string>();
  // The session's project board, else the first; a board ID is its project's ID.
  const board = createMemo(() => {
    const list = boards();
    const home = (projects() ?? []).find(({ project }) => project.name === props.project)?.project.id;
    return list.find(({ id }) => id === picked()) ?? list.find(({ id }) => id === home) ?? list[0];
  });
  // The picked column while it is on the board, else the backlog, else the first.
  const column = createMemo(() => {
    const columns = board()?.columns ?? [];
    return (
      columns.find(({ id }) => id === pickedColumn()) ??
      columns.find(({ role }) => role === "backlog") ??
      columns[0]
    );
  });
  const submit = useSubmission();
  const writable = () => !!catalog()?.canWrite;
  const ready = () => !!title().trim() && !!board() && !!column() && writable();
  const save = () => {
    const target = board();
    const list = column();
    if (!ready() || !target || !list) return;
    void submit.run(
      () =>
        service.edit({
          action: "add-card",
          board: target.id,
          column: list.id,
          text: title().trim(),
          description: description(),
        }),
      () => {
        showNotice(`Card added to ${target.name} › ${list.name}`);
        props.close();
      },
    );
  };
  return (
    <form
      class="agent-form"
      onSubmit={(event) => {
        event.preventDefault();
        save();
      }}
    >
      <Field label="Title">
        <TextInput autofocus onInput={setTitle} />
      </Field>
      <Show
        when={board()}
        fallback={<p class="dialog-note">{catalog() ? "No visible boards." : "Loading boards…"}</p>}
      >
        <Field label="Board">
          <Selector
            label="Board"
            value={() => board()?.id}
            onChange={(id) => {
              setPicked(id);
              setPickedColumn(undefined);
            }}
            options={() => boards().map((each) => ({ value: each.id, label: boardLabel(boards(), each) }))}
          />
        </Field>
        <Field label="Column">
          <Selector
            label="Column"
            value={() => column()?.id}
            onChange={setPickedColumn}
            options={() => (board()?.columns ?? []).map((each) => ({ value: each.id, label: each.name }))}
          />
        </Field>
      </Show>
      <Field label="Description">
        <TextArea initial={props.description} rows={8} monospace onInput={setDescription} />
      </Field>
      <FormActions
        close={props.close}
        busy={submit.busy()}
        error={submit.error() ?? (catalog() && !writable() ? "You cannot add cards to these boards." : null)}
        submit="Add card"
        disabled={!ready()}
      />
    </form>
  );
}
