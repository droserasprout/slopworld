import { createSignal, onSettled, Show, untrack } from "solid-js";
import { currentApp, useApp } from "../../app/context";
import { timeZones } from "../../platform/locale";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { copyName } from "../../ui/kit/copyName";
import { useDialogDraft } from "../../ui/kit/draftGuard";
import { Button, Checkbox, Field, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { ProjectField } from "../agents/forms";
import { editProject } from "../projects/ProjectEditor";
import { calendarFields, type LibraryDraft, libraryRequest, type TimerDraft } from "./libraryDraft";
import "./library.css";

export const libraryKinds = [
  { value: "prompt", label: "Prompt" },
  { value: "shell", label: "Shell script" },
  { value: "fa", label: "File action" },
  { value: "timer", label: "Timer" },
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

function timerDate(at: bigint): string {
  return new Date(Number(at) * 1000).toLocaleString();
}

const choices = (values: readonly string[], selected?: string) =>
  [...new Set([...values, ...(selected ? [selected] : [])])].map((value) => ({ value, label: value }));
const optional = (items: { value: string; label: string }[], label = "Choose…") => [{ value: "", label }, ...items];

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
  const preferredZone = () => {
    const zone = app.services.preferences.layers.get().device.timeZone;
    return typeof zone === "string" && zone !== "auto"
      ? zone
      : Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  };
  const initialTimer: TimerDraft = existing?.timer ?? {
    action: "prompt",
    trigger: "interval",
    schedule: "15min",
    timezone: preferredZone(),
  };
  const [timer, setTimer] = createSignal<TimerDraft>(initialTimer);
  const [calendar, setCalendar] = createSignal(calendarFields(initialTimer));
  const saving = useSubmission();
  const [preview, setPreview] = createSignal<bigint[]>([]);
  const [previewError, setPreviewError] = createSignal<string | null>(null);
  const [previewBusy, setPreviewBusy] = createSignal(false);
  let previewRevision = 0;
  const items = useValue(service.items.value);
  const templates = useValue(app.services.launchCatalog.templates.value);
  const templateError = useValue(app.services.launchCatalog.templates.error);
  const projects = useValue(app.services.projects.catalog.value);
  const sessions = useValue(app.hub.sessions);
  onSettled(() => {
    const releaseItems = service.items.retain();
    return () => {
      releaseItems();
      previewRevision++;
    };
  });

  const isTimer = () => draft().kind === "timer";
  const fileAction = () => draft().kind === "fa";
  const textOnly = () => draft().kind === "prompt" && !draft().host && !draft().agentTemplate;
  const projectNames = () => (projects() ?? []).flatMap(({ project }) => (project.name ? [project.name] : []));
  const templateNames = () => (templates() ?? []).map(({ name }) => name);
  // Any edit counts: Escape or the close cross then asks before dropping the draft.
  let edited = false;
  useDialogDraft(() => edited);
  const update = (patch: LibraryDraft) => {
    edited = true;
    setDraft((current) => ({ ...current, ...patch }));
  };
  const updateTimer = (patch: TimerDraft) => {
    edited = true;
    previewRevision++;
    setPreview([]);
    setPreviewError(null);
    setPreviewBusy(false);
    setTimer((current) => ({ ...current, ...patch }));
  };
  const setTrigger = (trigger: string) =>
    updateTimer({
      trigger,
      schedule: trigger === "calendar" ? `${calendar().days} ${calendar().time}` : "15min",
      timezone: timer().timezone || preferredZone(),
    });
  const updateCalendar = (patch: Partial<ReturnType<typeof calendar>>) => {
    const updated = { ...calendar(), ...patch };
    setCalendar(updated);
    updateTimer({ schedule: `${updated.days} ${updated.time}` });
  };
  const newPrompt = () => {
    const revision = previewRevision;
    editLibraryItem(
      undefined,
      false,
      (name) => {
        if (revision === previewRevision) updateTimer({ prompt: name });
      },
      "prompt",
    );
  };
  const previewTimer = async () => {
    const revision = ++previewRevision;
    const value = timer();
    setPreview([]);
    setPreviewError(null);
    setPreviewBusy(true);
    try {
      const result = await service.preview(value);
      if (revision === previewRevision) setPreview(result);
    } catch (error) {
      if (revision === previewRevision) setPreviewError(describeError(error));
    } finally {
      if (revision === previewRevision) setPreviewBusy(false);
    }
  };
  const save = (event: SubmitEvent) => {
    event.preventDefault();
    void saving.run(
      async () => {
        // The connection is checked per write (`LibraryService.save`), not per editor: the
        // draft survives a reconnect. The daemon refuses an edit of an item renamed or removed
        // meanwhile and a name already taken, so the editor needs no generation of its own.
        const body = libraryRequest(draft(), timer());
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
          when={isTimer()}
          fallback={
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
          }
        >
          <Checkbox
            label="Enabled"
            checked={() => !!timer().enabled}
            onChange={(enabled) => updateTimer({ enabled })}
          />
          <Field label="When">
            <Selector
              value={() => timer().trigger ?? "interval"}
              onChange={setTrigger}
              options={[
                { value: "calendar", label: "Calendar" },
                { value: "startup", label: "After daemon startup" },
                { value: "active", label: "After activation" },
                { value: "interval", label: "Repeat interval" },
              ]}
            />
          </Field>
          <Show
            when={timer().trigger === "calendar"}
            fallback={
              <Field label={timer().trigger === "interval" ? "Every" : "Delay"} hint="For example 15min or 1h 30min">
                <TextInput value={timer().schedule} onInput={(schedule) => updateTimer({ schedule })} />
              </Field>
            }
          >
            <Field label="Days" hint="* for daily, Mon..Fri or Mon,Wed,Fri">
              <TextInput value={calendar().days} onInput={(days) => updateCalendar({ days })} />
            </Field>
            <Field label="Time (24-hour HH:MM)">
              <TextInput value={calendar().time} onInput={(time) => updateCalendar({ time })} />
            </Field>
            <Field label="Time zone">
              <Selector
                value={() => timer().timezone ?? ""}
                options={() => [
                  { value: preferredZone(), label: `Use Settings time zone (${preferredZone()})` },
                  { value: "UTC", label: "UTC" },
                  ...[
                    "Africa",
                    "America",
                    "Antarctica",
                    "Asia",
                    "Atlantic",
                    "Australia",
                    "Europe",
                    "Indian",
                    "Pacific",
                    "Other",
                  ].map((region) => ({
                    label: region,
                    children: () =>
                      timeZones()
                        .filter((zone) => (zone.includes("/") ? zone.split("/")[0] : "Other") === region)
                        .map((zone) => ({ value: zone, label: zone })),
                  })),
                ]}
                onChange={(timezone) => updateTimer({ timezone })}
              />
            </Field>
          </Show>
          <Field label="Action">
            <Selector
              value={() => timer().action ?? "prompt"}
              onChange={(action) => {
                if (action !== timer().action)
                  updateTimer({ action, target: "", template: "", project: "", prompt: "", shell: "" });
              }}
              options={[
                { value: "prompt", label: "Prompt" },
                { value: "worker", label: "Worker" },
                { value: "shell", label: "Shell script" },
              ]}
            />
          </Field>
          <Show when={timer().action === "prompt"}>
            <Field label="Target agent">
              <Selector
                value={() => timer().target ?? ""}
                onChange={(target) => updateTimer({ target })}
                options={optional([
                  ...sessions().flatMap((session) =>
                    session.launch?.stateId && !session.ephemeral && !session.host && !session.worker?.enabled
                      ? [{ value: session.launch.stateId, label: session.label || session.name }]
                      : [],
                  ),
                  ...(timer().target && !sessions().some((session) => session.launch?.stateId === timer().target)
                    ? [{ value: timer().target!, label: `Unavailable agent (${timer().target})` }]
                    : []),
                ])}
              />
            </Field>
          </Show>
          <Show when={timer().action === "worker"}>
            <Field label="Worker template" error={templateError()}>
              <Selector
                value={() => timer().template ?? ""}
                onChange={(template) => updateTimer({ template })}
                options={optional(choices(templateNames(), timer().template))}
              />
            </Field>
            <Field label="Worker project">
              <Selector
                value={() => timer().project ?? ""}
                onChange={(project) => updateTimer({ project })}
                options={optional(choices(projectNames(), timer().project))}
              />
            </Field>
          </Show>
          <Show
            when={timer().action === "shell"}
            fallback={
              <Field label={timer().action === "worker" ? "Task from prompt" : "Library Prompt"}>
                <Selector
                  value={() => timer().prompt ?? ""}
                  onChange={(prompt) => (prompt === "@new" ? newPrompt() : updateTimer({ prompt }))}
                  options={[
                    ...optional(
                      choices(
                        (items() ?? []).flatMap((item) => (item.kind === "prompt" && item.name ? [item.name] : [])),
                        timer().prompt,
                      ),
                    ),
                    { value: "@new", label: "New" },
                  ]}
                />
              </Field>
            }
          >
            <Field label="Library shell command">
              <Selector
                value={() => timer().shell ?? ""}
                onChange={(shell) => updateTimer({ shell })}
                options={optional(
                  choices(
                    (items() ?? []).flatMap((item) => (item.kind === "shell" && item.name ? [item.name] : [])),
                    timer().shell,
                  ),
                )}
              />
            </Field>
          </Show>
          <Button disabled={previewBusy()} onClick={() => void previewTimer()}>
            Preview schedule
          </Button>
          <Status busy={previewBusy()} error={previewError()}>
            {preview().map(timerDate).join(" · ")}
          </Status>
        </Show>
      </fieldset>
      <FormActions close={props.close} busy={saving.busy()} error={saving.error()} submit="Save" />
    </form>
  );
}
