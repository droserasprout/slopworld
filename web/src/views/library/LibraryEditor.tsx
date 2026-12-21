import { createSignal, onSettled, Show, untrack } from "solid-js";
import { currentApp, useApp } from "../../app/context";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import { copyName } from "../../ui/kit/copyName";
import { useDialogDraft } from "../../ui/kit/draftGuard";
import { Field, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { ProjectField } from "../agents/forms";
import { editProject } from "../projects/ProjectEditor";
import { type LibraryDraft, libraryRequest } from "./libraryDraft";
import "./library.css";

export const libraryKinds = [
  { value: "prompt", label: "Prompt" },
  { value: "shell", label: "Shell script" },
  { value: "fa", label: "File action" },
] as const;

/** `prefill` seeds a new item, as terminal "Save as" does with the selection. */
export function editLibraryItem(
  item?: LibraryItem,
  copy = false,
  renamed?: (name: string) => void,
  kind: (typeof libraryKinds)[number]["value"] = "prompt",
  prefill?: Pick<LibraryDraft, "text" | "command">,
): void {
  const noun = libraryKinds.find(({ value }) => value === kind)?.label.toLowerCase();
  const taken =
    currentApp()
      .services.library.items.value.get()
      ?.map(({ name }) => name ?? "") ?? [];
  const name = copy ? copyName(item?.name ?? "", taken, "library") : item?.name;
  openDialog(
    copy ? `Copy of '${item?.name}'` : item ? `Edit '${item.name}'` : `New ${noun}`,
    (close) => (
      <LibraryEditor
        item={item}
        copy={copy}
        close={close}
        renamed={renamed}
        kind={kind}
        name={name}
        prefill={prefill}
      />
    ),
    { resizable: true, minSize: "initial" },
  );
}

const choices = (values: readonly string[], selected?: string) =>
  [...new Set([...values, ...(selected ? [selected] : [])])].map((value) => ({ value, label: value }));

function LibraryEditor(props: {
  item?: LibraryItem;
  copy: boolean;
  kind: string;
  name?: string;
  close: () => void;
  renamed?: (name: string) => void;
  prefill?: Pick<LibraryDraft, "text" | "command">;
}) {
  const app = useApp();
  const service = app.services.library;
  const existing = untrack(() => props.item);
  const previous = untrack(() => (props.copy ? undefined : existing?.name));
  const [draft, setDraft] = createSignal<LibraryDraft>({
    kind: props.kind,
    link: props.kind === "prompt" ? "ask" : "project",
    mode: "ask",
    ...existing,
    ...untrack(() => props.prefill),
    name: props.name,
  });
  const saving = useSubmission();
  const templates = useValue(app.services.launchCatalog.templates.value);
  const templateError = useValue(app.services.launchCatalog.templates.error);
  onSettled(() => service.items.retain());

  const fileAction = () => draft().kind === "fa";
  const textOnly = () => draft().kind === "prompt" && !draft().host && !draft().agentTemplate;
  const templateNames = () => (templates() ?? []).map(({ name }) => name);
  // Any edit counts: Escape or the close cross then asks before dropping the draft.
  let edited = false;
  useDialogDraft(() => edited);
  const update = (patch: LibraryDraft) => {
    edited = true;
    setDraft((current) => ({ ...current, ...patch }));
  };
  const save = (event: SubmitEvent) => {
    event.preventDefault();
    void saving.run(
      async () => {
        // The connection is checked per write (`LibraryService.save`), not per editor: the
        // draft survives a reconnect. The daemon refuses an edit of an item renamed or removed
        // meanwhile and a name already taken, so the editor needs no generation of its own.
        const body = libraryRequest(draft());
        await service.save(body, previous);
        return body.name!;
      },
      (name) => {
        props.close();
        if (name !== previous) props.renamed?.(name);
      },
    );
  };

  return (
    <form class="library-form" aria-busy={saving.busy() ? "true" : "false"} onSubmit={save}>
      <fieldset disabled={saving.busy()}>
        <Field label="Name">
          <input class="input" value={draft().name ?? ""} onInput={(e) => update({ name: e.currentTarget.value })} />
        </Field>
        <Show
          when={fileAction()}
          fallback={
            <>
              <Field label="Run using" error={templateError()}>
                <Selector
                  value={() =>
                    draft().host ? "host" : draft().agentTemplate ? `template:${draft().agentTemplate}` : ""
                  }
                  options={[
                    ...(draft().kind === "prompt"
                      ? [{ value: "", label: "Reusable text only" }]
                      : [{ value: "", label: "Choose…" }]),
                    { value: "host", label: "Host" },
                    ...choices(templateNames(), draft().agentTemplate).map(({ value }) => ({
                      value: `template:${value}`,
                      label: value,
                    })),
                  ]}
                  onChange={(value) =>
                    update(
                      value
                        ? {
                            host: value === "host",
                            agentTemplate: value.startsWith("template:") ? value.slice(9) : undefined,
                          }
                        : {
                            host: false,
                            agentTemplate: undefined,
                            link: "ask",
                            project: undefined,
                            command: undefined,
                          },
                    )
                  }
                />
              </Field>
              <Show when={!textOnly()}>
                <Field label="Run location">
                  <Selector
                    value={() => draft().link ?? "ask"}
                    onChange={(link) => update({ link })}
                    options={[
                      { value: "project", label: "Saved project" },
                      { value: "temp", label: "Temporary project" },
                      { value: "ask", label: "Ask when running" },
                    ]}
                  />
                </Field>
                <Show when={draft().link !== "ask"}>
                  <ProjectField
                    value={draft().project}
                    onChange={(project) => update({ project })}
                    label={draft().link === "temp" ? "Temporary workspace" : "Project workspace"}
                    optional={draft().link === "temp"}
                    onCreate={() => editProject()}
                  />
                </Show>
                <Field
                  label={draft().kind === "shell" ? "Shell executable override" : "Agent command override"}
                  hint="Optional"
                >
                  <TextInput initial={draft().command} monospace onInput={(command) => update({ command })} />
                </Field>
              </Show>
              <Field label={draft().kind === "shell" ? "Command line" : "Prompt"}>
                <TextArea
                  rows={6}
                  monospace={draft().kind === "shell"}
                  value={draft().text}
                  onInput={(text) => update({ text })}
                />
              </Field>
            </>
          }
        >
          <Field label="After choosing the file action">
            <Selector
              value={() => draft().mode ?? "ask"}
              onChange={(mode) => update({ mode })}
              options={[
                { value: "nothing", label: "Nothing" },
                { value: "ask", label: "Ask every time" },
                { value: "show_result", label: "Show result" },
                { value: "open_terminal", label: "Open terminal" },
              ]}
            />
          </Field>
          <Field label="Command" hint="Use {{ absolute_path }} or {{ relative_path }}.">
            <TextInput value={draft().command} monospace onInput={(command) => update({ command })} />
          </Field>
        </Show>
      </fieldset>
      <FormActions close={props.close} busy={saving.busy()} error={saving.error()} submit="Save" />
    </form>
  );
}
