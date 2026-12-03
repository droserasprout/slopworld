//! Daemon configuration forms and their endpoint-scoped drafts.

import { fromJson, type JsonObject } from "@bufbuild/protobuf";
import { createEffect, createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { EditableConfigSchema, type Config, type SandboxPreset } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Select, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { Draft, type Fields } from "./draft";

export const configPages = {
  sandbox: "Sandbox", binaries: "Binaries", workers: "Workers",
  integrations: "Integrations", storage: "Storage", titles: "Agent titles",
} as const;
export type ConfigPageId = keyof typeof configPages;

interface ConfigField {
  path: string;
  label: string;
  kind?: "number" | "text" | "policy" | "boolean";
}

const fields: Record<Exclude<ConfigPageId, "sandbox" | "storage">, readonly ConfigField[]> = {
  binaries: [
    { path: "defaults.agent", label: "Default agent" },
    { path: "defaults.agent_shell", label: "Agent shell" },
    { path: "defaults.shell", label: "Shell" },
    { path: "commands.pager", label: "Pager" },
    { path: "commands.editor", label: "Editor" },
    { path: "commands.highlighter", label: "Highlighter" },
  ],
  workers: [{ path: "daemon.instructions.worker_prompt", label: "Worker instructions", kind: "text" }],
  integrations: [
    { path: "daemon.claude_credentials", label: "Claude credentials path" },
    { path: "daemon.openai_credentials", label: "OpenAI credentials path" },
    { path: "daemon.openrouter_key_file", label: "OpenRouter key file" },
    { path: "daemon.usage_poll_secs", label: "Usage poll interval (seconds)", kind: "number" },
  ],
  titles: [
    { path: "daemon.agent_titles", label: "Agent titles", kind: "policy" },
    { path: "daemon.pi_titles", label: "Pi titles", kind: "policy" },
    { path: "daemon.task_summaries", label: "Task summaries", kind: "policy" },
    { path: "daemon.title_model", label: "Title model" },
    { path: "daemon.title_min_chars", label: "Minimum prompt length", kind: "number" },
    { path: "daemon.summary_prompt", label: "Summary prompt", kind: "text" },
  ],
};

const camel = (value: string) => value.replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase());
const policyOptions = [
  { value: "never", label: "Never" }, { value: "once", label: "Once" }, { value: "always", label: "Always" },
];

export function configFields(config: Config, descriptors: readonly ConfigField[]): Fields {
  return Object.fromEntries(descriptors.map(({ path }) => {
    const value = path.split(".").reduce<unknown>((parent, segment) =>
      (parent as Record<string, unknown> | undefined)?.[camel(segment)], config);
    return [path, String(value ?? "")];
  }));
}

export function configPatch(changes: Fields, descriptors: readonly ConfigField[]) {
  const values: JsonObject = {};
  for (const [path, value] of Object.entries(changes)) {
    const segments = path.split(".").map(camel);
    const key = segments.pop()!;
    const parents = segments.reduce<JsonObject>((part, segment) => (part[segment] ??= {}) as JsonObject, values);
    if (descriptors.find((field) => field.path === path)?.kind === "number" && !/^\d+$/.test(value)) {
      throw new Error("Enter whole, nonnegative numbers.");
    }
    parents[key] = value;
  }
  return { paths: Object.keys(changes), values: fromJson(EditableConfigSchema, values) };
}

class DaemonSettings {
  readonly config: Resource<Awaited<ReturnType<typeof this.loadConfig>>>;
  readonly binaries: Resource<Awaited<ReturnType<typeof this.loadBinaries>>>;
  readonly storage: Resource<Awaited<ReturnType<typeof this.loadStorage>>>;
  readonly size: Resource<Awaited<ReturnType<typeof this.loadStorage>>>;
  readonly drafts = new Map<string, Draft>();

  constructor(readonly hub: Hub) {
    this.config = new Resource(hub, { load: this.loadConfig });
    this.binaries = new Resource(hub, { load: this.loadBinaries });
    this.storage = new Resource(hub, { load: (owner) => this.loadStorage(owner, false) });
    this.size = new Resource(hub, { load: (owner) => this.loadStorage(owner, true) });
  }

  private loadConfig(hub: Hub) { return hub.call("config", "GET"); }
  private loadBinaries(hub: Hub) { return hub.call("whereis", "GET"); }
  private loadStorage(hub: Hub, sizes: boolean) { return hub.call("state", "GET", { query: { sizes } }); }

  draft(key: string): Draft {
    let value = this.drafts.get(key);
    if (!value) this.drafts.set(key, value = new Draft());
    return value;
  }
}

const settings = new WeakMap<Hub, DaemonSettings>();
function daemonSettings(hub: Hub): DaemonSettings {
  let state = settings.get(hub);
  if (!state) settings.set(hub, state = new DaemonSettings(hub));
  return state;
}

export function ConfigPage(props: { page: ConfigPageId }) {
  const state = daemonSettings(useApp().hub);
  return <>
    <p class="settings-scope">Daemon · applies to all connected clients</p>
    <Show when={props.page === "sandbox"}><SandboxPage /></Show>
    <Show when={props.page === "storage"}><StoragePage state={state} /></Show>
    <Show when={props.page !== "sandbox" && props.page !== "storage"}>
      <EditablePage state={state} page={props.page as keyof typeof fields} />
    </Show>
    <Show when={props.page === "binaries"}><BinaryLocations state={state} /></Show>
  </>;
}

function EditablePage(props: { state: DaemonSettings; page: keyof typeof fields }) {
  const state = props.state;
  const draft = state.draft(props.page);
  const config = useValue(state.config.value);
  const status = useValue(state.hub.status);
  const loading = useValue(state.config.loading);
  const loadError = useValue(state.config.error);
  onSettled(() => state.config.retain());
  createEffect(config, (reply) => {
    if (reply?.values) draft.load(configFields(reply.values, fields[props.page]));
  });
  const save = async (changes: Fields) => {
    await state.hub.call("configPatch", "PUT", { body: configPatch(changes, fields[props.page]) });
  };

  return <>
    <Status busy={loading()} error={loadError()} />
    <Show when={config()?.path}><p class="settings-scope">{config()?.path}</p></Show>
    <DraftEditor draft={draft} fields={fields[props.page]} connected={() => status().kind === "connected"}
      loaded={() => !!config()?.values} save={save} reload={() => state.config.refresh()} hub={state.hub} />
  </>;
}

function DraftEditor(props: {
  draft: Draft;
  fields: readonly ConfigField[];
  connected: () => boolean;
  loaded: () => boolean;
  save: (values: Fields) => Promise<unknown>;
  reload: () => Promise<void>;
  hub: Hub;
}) {
  const values = useValue(props.draft.values);
  const conflicts = useValue(props.draft.conflicts);
  const busy = useValue(props.draft.saving);
  const [error, setError] = createSignal("");
  const [message, setMessage] = createSignal("");
  const save = async () => {
    const generation = props.hub.generation;
    const draft = props.draft;
    const changes = draft.changes();
    if (draft.saving.get() || !props.connected() || !props.loaded() || !Object.keys(changes).length) return;
    draft.saving.set(true);
    setError("");
    setMessage("");
    try {
      await props.save(changes);
      if (generation !== props.hub.generation) return;
      draft.acknowledge(changes);
      await props.reload();
      if (generation === props.hub.generation) setMessage("Saved.");
    } catch (failure) {
      if (generation === props.hub.generation) setError(describeError(failure));
    } finally {
      draft.saving.set(false);
    }
  };

  return <form class="settings-group" onSubmit={(event) => { event.preventDefault(); void save(); }}>
    <For each={props.fields}>{(field) =>
      <Show when={field.kind === "boolean"} fallback={
      <Field label={field.label} error={conflicts().includes(field.path) ? "Changed on the daemon. Save to apply your value, or discard to keep the daemon value." : undefined}>
        {field.kind === "text" ?
          <textarea class="input textarea mono" rows={5} value={values()[field.path] ?? ""}
            disabled={!props.loaded()} onInput={(event) => props.draft.edit(field.path, event.currentTarget.value)} /> :
          field.kind === "policy" && props.loaded() ?
            <Select options={policyOptions} value={() => values()[field.path] ?? "never"}
              onChange={(value) => props.draft.edit(field.path, value)} /> :
            <input class="input" type={field.kind === "number" ? "number" : "text"} min={field.kind === "number" ? 0 : undefined}
              value={values()[field.path] ?? ""} disabled={!props.loaded()}
              onInput={(event) => props.draft.edit(field.path, event.currentTarget.value)} />}
      </Field>
      }>
        <Checkbox label={field.label} checked={() => values()[field.path] === "true"}
          onChange={(value) => props.draft.edit(field.path, String(value))} />
        <Show when={conflicts().includes(field.path)}><small class="field-error">Changed on the daemon.</small></Show>
      </Show>
    }</For>
    <div class="settings-actions">
      <Button kind="primary" type="submit" disabled={!props.connected() || busy() || !props.loaded() || !Object.keys(values()).length || !Object.keys(props.draft.changes()).length}>Save</Button>
      <Button disabled={busy()} onClick={() => { props.draft.discard(); setError(""); setMessage(""); }}>Discard</Button>
      <Button disabled={!props.connected() || busy()} onClick={() => { setMessage(""); void props.reload(); }}>Reload</Button>
    </div>
    <Status busy={busy()} error={error()}>{message()}</Status>
  </form>;
}

const sandboxFields = [
  { path: "description", label: "Description" },
  { path: "requires", label: "Required presets", kind: "text" },
  { path: "ro", label: "Read-only paths", kind: "text" },
  { path: "rw", label: "Writable paths", kind: "text" },
  { path: "dev", label: "Device binds", kind: "text" },
  { path: "cache", label: "Cache paths", kind: "text" },
  { path: "private", label: "Private paths", kind: "text" },
  { path: "seed", label: "Seed paths", kind: "text" },
  { path: "skip", label: "Excluded paths", kind: "text" },
  { path: "shared", label: "Shared paths", kind: "text" },
  { path: "env", label: "Inherited environment variables", kind: "text" },
  { path: "setenv", label: "Environment overrides (NAME=value)", kind: "text" },
  { path: "warningLevel", label: "Warning level" },
  { path: "escapes", label: "Isolation exceptions" },
  { path: "tmux", label: "Expose tmux", kind: "boolean" },
  { path: "daemonConfig", label: "Expose daemon configuration", kind: "boolean" },
] as const satisfies readonly ConfigField[];

function SandboxPage() {
  const app = useApp();
  const resource = app.services.launchCatalog.presets;
  const catalog = useValue(resource.value);
  const error = useValue(resource.error);
  const loading = useValue(resource.loading);
  const status = useValue(app.hub.status);
  const [selected, setSelected] = createSignal("");
  const [newName, setNewName] = createSignal("");
  const [createError, setCreateError] = createSignal("");
  const [creating, setCreating] = createSignal(false);
  const list = () => catalog()?.presets ?? [];
  const preset = () => list().find(({ name }) => name === selected());
  onSettled(() => resource.retain());

  return <>
    <div class="settings-group">
      <Field label="Sandbox preset">
        <Select value={selected} options={[{ value: "", label: "Select a preset" }, ...list().flatMap(
          ({ name }) => name ? [{ value: name, label: name }] : [],
        )]} onChange={setSelected} />
      </Field>
      <Field label="New preset name">
        <input class="input" value={newName()} onInput={(event) => setNewName(event.currentTarget.value)} />
      </Field>
      <Button disabled={creating() || status().kind !== "connected" || !catalog() || !newName().trim()}
        onClick={async () => {
          const name = newName().trim();
          const generation = app.hub.generation;
          setCreateError("");
          if (list().some((entry) => entry.name === name)) {
            setCreateError("A preset with this name already exists.");
            return;
          }
          setCreating(true);
          try {
            await app.hub.call("preset", "PUT", { params: { kind: "sandbox_presets", name },
              body: { definition: { case: "sandbox", value: { name } } } });
            if (generation !== app.hub.generation) return;
            await resource.refresh();
            if (generation !== app.hub.generation) return;
            setSelected(name);
            setNewName("");
          } catch (failure) {
            if (generation === app.hub.generation) setCreateError(describeError(failure));
          } finally {
            setCreating(false);
          }
        }}>Create preset</Button>
      <Status busy={loading() || creating()} error={error() ?? createError()} />
    </div>
    <Show when={preset()?.name} keyed>{(name) => <SandboxDraft name={name} preset={preset} />}</Show>
  </>;
}

function SandboxDraft(props: { name: string; preset: () => SandboxPreset | undefined }) {
  const { hub, services: { launchCatalog } } = useApp();
  const status = useValue(hub.status);
  const draft = daemonSettings(hub).draft(`sandbox/${props.name}`);
  createEffect(props.preset, (value) => {
    if (!value || value.name !== props.name) return;
    draft.load(Object.fromEntries(sandboxFields.map(({ path }) => {
      const field = value[path];
      if (path === "setenv") return [path, Object.entries(value.setenv).map(([key, field]) => key + "=" + field).join("\n")];
      if (Array.isArray(field)) return [path, field.join("\n")];
      if (path === "tmux" || path === "daemonConfig") return [path, String(field ?? false)];
      return [path, String(field ?? "")];
    })));
  });
  return <DraftEditor draft={draft} fields={sandboxFields} hub={hub}
    connected={() => status().kind === "connected"} loaded={() => !!props.preset()}
    reload={() => launchCatalog.presets.refresh()}
    save={(changes) => {
      const preset = props.preset();
      if (!preset) return Promise.reject(new Error("The sandbox preset is unavailable."));
      const next = { ...preset, name: props.name };
      for (const { path } of sandboxFields) {
        const value = changes[path];
        if (value === undefined) continue;
        switch (path) {
          case "description":
          case "escapes":
          case "warningLevel":
            next[path] = value;
            break;
          case "tmux":
          case "daemonConfig":
            next[path] = value === "true";
            break;
          case "setenv":
            next.setenv = Object.fromEntries(value.split("\n").filter((line) => line.trim()).map((line) => {
              const at = line.indexOf("=");
              if (at <= 0) throw new Error("Write each environment override as NAME=value.");
              return [line.slice(0, at).trim(), line.slice(at + 1)];
            }));
            break;
          default:
            next[path] = value.split("\n").map((line) => line.trim()).filter(Boolean);
        }
      }
      return hub.call("preset", "PUT", { params: { kind: "sandbox_presets", name: props.name },
        body: { definition: { case: "sandbox", value: next } } });
    }} />;
}

function BinaryLocations(props: { state: DaemonSettings }) {
  const resource = props.state.binaries;
  const value = useValue(resource.value);
  const busy = useValue(resource.loading);
  const error = useValue(resource.error);
  onSettled(() => resource.retain());
  return <section class="settings-group">
    <h3>Daemon executable paths</h3>
    <Button onClick={() => void resource.refresh()}>Refresh paths</Button>
    <Status busy={busy()} error={error()} />
    <dl class="settings-results"><For each={value()?.binaries ?? []}>{(binary) =>
      <><dt>{binary.name}</dt><dd>{binary.path || "Unavailable"}</dd></>
    }</For></dl>
  </section>;
}

function StoragePage(props: { state: DaemonSettings }) {
  const { storage, size } = props.state;
  const value = useValue(storage.value);
  const measured = useValue(size.value);
  const busy = useValue(storage.loading);
  const measuring = useValue(size.loading);
  const error = useValue(storage.error);
  const sizeError = useValue(size.error);
  const bytes = (entry: NonNullable<ReturnType<typeof value>>["entries"][number]) => {
    const match = measured()?.entries.find((item) =>
      item.kind === entry.kind && item.key === entry.key && item.path === entry.path && item.modified === entry.modified);
    return match ? match.bytes.toLocaleString() + " bytes" : "Size unavailable";
  };
  onSettled(() => {
    const release = storage.retain();
    const releaseSizes = size.retain();
    return () => { release(); releaseSizes(); };
  });
  return <section class="settings-group">
    <h3>Stored agent state</h3>
    <Button onClick={() => { void storage.refresh(); void size.refresh(); }}>Refresh inventory</Button>
    <Status busy={busy() || measuring()} error={error() ?? sizeError()} />
    <Show when={value()?.entries.length === 0}><p>No stored state.</p></Show>
    <dl class="settings-results"><For each={value()?.entries ?? []}>{(entry) =>
      <><dt>{entry.session ?? entry.key} · {entry.kind}</dt><dd>{entry.path} · {bytes(entry)}</dd></>
    }</For></dl>
  </section>;
}
