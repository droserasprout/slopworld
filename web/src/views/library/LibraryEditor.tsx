import { createSignal, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Select, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import "./library.css";

export const libraryKinds = [
  { value: "prompt", label: "Prompt" },
  { value: "shell", label: "Shell command" },
  { value: "fa", label: "File action" },
  { value: "timer", label: "Timer" },
] as const;

export function editLibraryItem(item?: LibraryItem, copy = false, renamed?: (name: string) => void): void {
  openDialog(copy ? "Duplicate Library item" : item ? "Edit Library item" : "New Library item",
    (close) => <LibraryEditor item={item} copy={copy} close={close} renamed={renamed} />);
}

export function timerDate(at: bigint): string {
  return new Date(Number(at) * 1000).toLocaleString();
}

const choices = (values: readonly string[], selected?: string) => [...new Set([...values, ...(selected ? [selected] : [])])]
  .map((value) => ({ value, label: value }));
const optional = (items: { value: string; label: string }[], label = "Choose…") => [{ value: "", label }, ...items];

type LibraryDraft = Pick<LibraryItem, "name" | "kind" | "link" | "mode" | "text" | "command" | "host" | "agentTemplate" | "project">;


function LibraryEditor(props: { item?: LibraryItem; copy: boolean; close: () => void; renamed?: (name: string) => void }) {
  const app = useApp();
  const service = app.services.library;
  const generation = app.hub.generation;
  const existing = untrack(() => props.item);
  const previous = untrack(() => props.copy ? undefined : existing?.name);
  const [draft, setDraft] = createSignal<LibraryDraft>({
    kind: "prompt", link: "ask", mode: "ask", ...existing,
    name: untrack(() => props.copy ? `${existing?.name ?? ""} copy` : existing?.name),
  });
  const [timer, setTimer] = createSignal<RequestOf<"timerPreview", "POST">>(existing?.timer ?? {
    action: "prompt", trigger: "active", schedule: "15min", timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
  });
  const [saving, setSaving] = createSignal(false);
  const [saveError, setSaveError] = createSignal<string | null>(null);
  const [preview, setPreview] = createSignal<bigint[]>([]);
  const [previewError, setPreviewError] = createSignal<string | null>(null);
  const [previewBusy, setPreviewBusy] = createSignal(false);
  let previewRevision = 0;
  let savePending = false;
  const items = useValue(service.items.value);
  const templates = useValue(app.services.launchCatalog.templates.value);
  const templateError = useValue(app.services.launchCatalog.templates.error);
  const projects = useValue(app.services.projects.catalog.value);
  const sessions = useValue(app.services.sessions.catalog.value);
  onSettled(() => {
    const releaseItems = service.items.retain();
    const releaseTemplates = app.services.launchCatalog.templates.retain();
    return () => {
      releaseItems();
      releaseTemplates();
      previewRevision++;
    };
  });

  const isTimer = () => draft().kind === "timer";
  const fileAction = () => draft().kind === "fa";
  const textOnly = () => draft().kind === "prompt" && !draft().host && !draft().agentTemplate;
  const projectNames = () => (projects() ?? []).flatMap(({ project }) => project.name ? [project.name] : []);
  const templateNames = () => (templates() ?? []).map(({ name }) => name);
  const update = (patch: LibraryDraft) => setDraft((current) => ({ ...current, ...patch }));
  const updateTimer = (patch: RequestOf<"timerPreview", "POST">) => {
    previewRevision++;
    setPreview([]);
    setPreviewError(null);
    setPreviewBusy(false);
    setTimer((current) => ({ ...current, ...patch }));
  };
  const setTrigger = (trigger: string) => updateTimer({
    trigger, schedule: trigger === "calendar" ? "* 09:00" : "15min",
    timezone: timer().timezone || Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
  });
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
  const save = async (event: SubmitEvent) => {
    event.preventDefault();
    const value = draft();
    if (savePending || !value.name?.trim()) return;
    if (generation !== app.hub.generation) {
      setSaveError("Connection changed. Reopen the editor with the latest Library item.");
      return;
    }
    const body: RequestOf<"library", "POST"> = {
      name: value.name.trim(), kind: value.kind, link: "project",
    };
    if (isTimer()) {
      body.timer = timer();
    } else if (fileAction()) {
      body.command = value.command;
      body.mode = value.mode;
    } else {
      body.text = value.text;
      if (!textOnly()) {
        body.host = value.host;
        body.agentTemplate = value.agentTemplate;
        body.command = value.command || undefined;
        body.link = value.link;
        body.project = value.link === "project" ? value.project : undefined;
      }
    }
    savePending = true;
    setSaving(true);
    setSaveError(null);
    try {
      await service.save(body, previous);
      if (previous && body.name !== previous) props.renamed?.(body.name!);
      props.close();
    } catch (error) {
      setSaveError(describeError(error));
    } finally {
      savePending = false;
      setSaving(false);
    }
  };

  return (
    <form class="library-form" onSubmit={save}>
      <fieldset disabled={saving()}>
        <Field label="Name" hint={previous && existing?.builtin ? "Saving creates a personal override." : undefined}>
          <input class="input" value={draft().name ?? ""} readonly={!!(previous && existing?.builtin)}
            onInput={(e) => update({ name: e.currentTarget.value })} />
        </Field>
        <Show when={!existing}>
          <Field label="Kind"><Select value={() => draft().kind ?? "prompt"} options={libraryKinds}
            onChange={(kind) => update({ kind, command: undefined, text: undefined, host: kind === "shell", agentTemplate: undefined })} /></Field>
        </Show>
        <Show when={isTimer()} fallback={
          <Show when={fileAction()} fallback={
            <>
              <Field label={draft().kind === "shell" ? "Command line" : "Prompt"}>
                <TextArea rows={6} monospace={draft().kind === "shell"} initial={draft().text}
                  onInput={(text) => update({ text })} />
              </Field>
              <Field label="Run using" error={templateError()}>
                <Select value={() => draft().host ? "host" : draft().agentTemplate ? `template:${draft().agentTemplate}` : ""} options={[
                  ...(draft().kind === "prompt" ? [{ value: "", label: "Reusable text" }] : [{ value: "", label: "Choose…" }]),
                  { value: "host", label: "Host" },
                  ...choices(templateNames(), draft().agentTemplate).map(({ value }) => ({ value: `template:${value}`, label: value })),
                ]} onChange={(value) => update({ host: value === "host", agentTemplate: value.startsWith("template:") ? value.slice(9) : undefined })} />
              </Field>
              <Show when={!textOnly()}>
                <Field label="Run location"><Select value={() => draft().link ?? "ask"} onChange={(link) => update({ link })} options={[
                  { value: "project", label: "Saved project" },
                  { value: "temp", label: "Temporary project" },
                  { value: "ask", label: "Ask when running" },
                ]} /></Field>
                <Show when={draft().link === "project"}>
                  <Field label="Project"><Select value={() => draft().project ?? ""} onChange={(project) => update({ project })}
                    options={optional(choices(projectNames(), draft().project))} /></Field>
                </Show>
                <Field label={draft().kind === "shell" ? "Shell executable override" : "Agent command override"} hint="Optional">
                  <TextInput initial={draft().command} monospace onInput={(command) => update({ command })} />
                </Field>
              </Show>
            </>
          }>
            <Field label="Command" hint="Available placeholders include {{ absolute_path }} and {{ relative_path }}.">
              <TextArea initial={draft().command} monospace onInput={(command) => update({ command })} />
            </Field>
            <Field label="Result"><Select value={() => draft().mode ?? "ask"} onChange={(mode) => update({ mode })} options={[
              { value: "ask", label: "Ask" }, { value: "show_result", label: "Show result" },
              { value: "open_terminal", label: "Open terminal" }, { value: "nothing", label: "Run in background" },
            ]} /></Field>
          </Show>
        }>
          <Checkbox label="Enabled" checked={() => !!timer().enabled} onChange={(enabled) => updateTimer({ enabled })} />
          <Field label="Trigger"><Select value={() => timer().trigger ?? "active"} onChange={setTrigger} options={[
            { value: "calendar", label: "Calendar" }, { value: "startup", label: "After daemon startup" },
            { value: "active", label: "After activation" }, { value: "interval", label: "Repeat interval" },
          ]} /></Field>
          <Field label={timer().trigger === "calendar" ? "Calendar schedule" : "Duration"}
            hint={timer().trigger === "calendar" ? "For example Mon..Fri 09:00 or * 18:30" : "For example 1h 30min"}>
            <TextInput initial={timer().schedule} onInput={(schedule) => updateTimer({ schedule })} />
          </Field>
          <Show when={timer().trigger === "calendar"}>
            <Field label="Time zone"><TextInput initial={timer().timezone} onInput={(timezone) => updateTimer({ timezone })} /></Field>
          </Show>
          <Field label="Action"><Select value={() => timer().action ?? "prompt"} onChange={(action) => updateTimer({ action })} options={[
            { value: "prompt", label: "Send prompt" }, { value: "worker", label: "Spawn worker" }, { value: "shell", label: "Run shell command" },
          ]} /></Field>
          <Show when={timer().action === "prompt"}>
            <Field label="Target agent"><Select value={() => timer().target ?? ""} onChange={(target) => updateTimer({ target })}
              options={optional([
                ...(sessions() ?? []).flatMap((session) =>
                  session.launch?.stateId && !session.ephemeral && !session.host
                    ? [{ value: session.launch.stateId, label: session.label || session.name }] : []),
                ...(timer().target && !(sessions() ?? []).some((session) => session.launch?.stateId === timer().target)
                  ? [{ value: timer().target!, label: `Unavailable agent (${timer().target})` }] : []),
              ])} /></Field>
          </Show>
          <Show when={timer().action === "worker"}>
            <Field label="Worker template" error={templateError()}><Select value={() => timer().template ?? ""} onChange={(template) => updateTimer({ template })}
              options={optional(choices(templateNames(), timer().template))} /></Field>
            <Field label="Worker project"><Select value={() => timer().project ?? ""} onChange={(project) => updateTimer({ project })}
              options={optional(choices(projectNames(), timer().project))} /></Field>
          </Show>
          <Show when={timer().action === "shell"} fallback={
            <Field label="Library prompt"><Select value={() => timer().prompt ?? ""} onChange={(prompt) => updateTimer({ prompt })}
              options={optional(choices((items() ?? []).flatMap((item) => item.kind === "prompt" && item.name ? [item.name] : []), timer().prompt))} /></Field>
          }>
            <Field label="Library shell command"><Select value={() => timer().shell ?? ""} onChange={(shell) => updateTimer({ shell })}
              options={optional(choices((items() ?? []).flatMap((item) => item.kind === "shell" && item.link !== "ask" && item.name ? [item.name] : []), timer().shell))} /></Field>
          </Show>
          <Button disabled={previewBusy()} onClick={() => void previewTimer()}>Preview schedule</Button>
          <Status busy={previewBusy()} error={previewError()}>{preview().map(timerDate).join(" · ")}</Status>
        </Show>
        <footer class="dialog-actions">
          <Button onClick={props.close}>Cancel</Button>
          <Button type="submit" kind="primary" disabled={!draft().name?.trim()}>Save</Button>
        </footer>
      </fieldset>
      <Status busy={saving()} error={saveError()} />
    </form>
  );
}
