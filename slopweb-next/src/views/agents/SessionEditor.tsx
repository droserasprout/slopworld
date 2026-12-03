//! Session settings drafts are loaded from saved configuration and edited locally.

import { createSignal, For, onSettled, Show } from "solid-js";
import { requireConnection } from "../../app/services/connection";
import type { SessionDraft } from "../../app/services/sessions";
import { useApp } from "../../app/context";
import type { AgentTemplate, SessionView, SettingsPreview } from "../../protocol/gen/slopworld_pb";
import { Button, Checkbox, Field, Select, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { FormActions, ProjectField, ProjectMounts, useResource, useSubmission, WorktreeField } from "./forms";
import { openTerminal, retargetTerminals, runSessionAction, showActionError } from "./sessionUi";
import "./agents.css";

export type EditorMode = "edit" | "duplicate";

export function openSessionEditor(source?: SessionView, mode: EditorMode = "edit"): void {
  const title = source ? (mode === "duplicate" ? "Duplicate agent" : "Edit or rename agent") : "New agent";
  openDialog(title, (close) => <SessionEditor source={source} mode={mode} close={close} />, { wide: true });
}

function templateSettings(template?: AgentTemplate): SessionDraft {
  const defaults = template?.defaults;
  return {
    command: defaults?.command?.name,
    cmd: defaults?.cmd,
    args: defaults?.args,
    sandbox: defaults?.sandbox ?? [],
    sandboxSnapshots: defaults?.sandboxPresets,
    commandSnapshot: defaults?.command,
    network: defaults?.network,
    dns: defaults?.dns,
    limits: defaults?.limits,
    workers: defaults?.workers,
    permissions: defaults?.permissions,
    autostart: defaults?.autostart,
    autoResume: defaults?.autoResume,
    persistentTmp: defaults?.persistentTmp,
    initialPrompt: defaults?.initialPrompt,
  };
}

function SessionEditor(props: { source?: SessionView; mode: EditorMode; close: () => void }) {
  const app = useApp();
  const loader = useSubmission();
  const [initial, setInitial] = createSignal<SessionDraft | null>(props.source ? null : {});
  onSettled(() => {
    const source = props.source;
    if (!source) return;
    void loader.run(() => app.services.sessions.loadDraft(source), (saved) => {
      setInitial(props.mode === "duplicate" ? {
        ...saved, name: "", label: undefined, stateId: undefined,
        commandSnapshot: undefined, sandboxSnapshots: undefined,
      } : saved);
    });
  });
  return (
    <Show when={initial()} fallback={<Status busy={loader.busy()} error={loader.error()} />}>
      {(draft) => <SessionForm initial={draft()} source={props.source} mode={props.mode} close={props.close} />}
    </Show>
  );
}

function SessionForm(props: { initial: SessionDraft; source?: SessionView; mode: EditorMode; close: () => void }) {
  const app = useApp();
  const catalog = app.services.launchCatalog;
  const templates = useResource(catalog.templates);
  const presets = useResource(catalog.presets);
  const templatesError = useValue(catalog.templates.error);
  const presetsError = useValue(catalog.presets.error);
  const [draft, setDraft] = createSignal<SessionDraft>(props.initial);
  const [dnsText, setDnsText] = createSignal(props.initial.dns?.servers?.join(", ") ?? "");
  const [templateName, setTemplateName] = createSignal("");
  const [launch, setLaunch] = createSignal(true);
  const [preview, setPreview] = createSignal<SettingsPreview | null>(null);
  const previewRequest = useSubmission();
  const save = useSubmission();
  const editing = props.source && props.mode === "edit";
  let revision = 0;

  const patch = (update: Partial<SessionDraft>) => {
    revision++;
    setPreview(null);
    setDraft((current) => ({ ...current, ...update }));
  };
  const selectTemplate = (name: string) => {
    const settings = templateSettings(templates()?.find((item) => item.name === name));
    setTemplateName(name);
    setDnsText(settings.dns?.servers?.join(", ") ?? "");
    patch(settings);
  };
  const dnsServers = (value: string) => value.split(/[,\s]+/).filter(Boolean);
  const commands = () => {
    const available = (presets()?.commands ?? []).flatMap((command) => {
      if (!command.name) return [];
      const name = command.name;
      return [
        { value: name, label: name },
        ...command.variants.map((variant) => ({ value: `${name}/${variant.name}`, label: `${name}/${variant.name}` })),
      ];
    });
    const current = draft().command;
    if (current && !available.some((option) => option.value === current)) {
      available.push({ value: current, label: current });
    }
    return [{ value: "", label: "Daemon default" }, ...available];
  };
  const sandboxOptions = () => {
    const available = (presets()?.presets ?? []).flatMap((preset) =>
      preset.name ? [{ name: preset.name, warning: preset.warningLevel }] : [],
    );
    return [
      ...available,
      ...(draft().sandbox ?? []).filter((name) => !available.some((preset) => preset.name === name))
        .map((name) => ({ name, warning: undefined })),
    ];
  };
  const body = () => ({ ...draft(), name: draft().name?.trim() });

  const loadPreview = () => {
    const requested = revision;
    void previewRequest.run(async () => {
      const generation = requireConnection(app.hub);
      try {
        const result = await app.hub.call("settingsPreview", "POST", { body: {
          session: body(),
          existing: editing ? props.source?.name : undefined,
          template: templates()?.find((template) => template.name === templateName()),
        } });
        requireConnection(app.hub, generation);
        return result;
      } catch (error) {
        if (revision === requested) throw error;
      }
    }, (result) => {
      if (result && revision === requested) setPreview(result);
    });
  };

  const submit = (event: SubmitEvent) => {
    event.preventDefault();
    const saved = body();
    const shouldLaunch = launch();
    const template = templateName();
    void save.run(async () => {
      if (!saved.name || !saved.project) throw new Error("Enter a name and choose a project.");
      const source = props.source;
      if (source && editing) {
        await app.services.sessions.update(source, saved, (next) => retargetTerminals(app, source.name, next));
        return;
      }
      return app.services.sessions.create(saved, template || undefined);
    }, (session) => {
      props.close();
      if (!session) return;
      const start = () => {
        if (!shouldLaunch) return;
        if (session.runtime?.alive) openTerminal(app, session.name);
        else runSessionAction(app, session, "start");
      };
      // The template API only copies portable settings. The label belongs to
      // the resulting session and can be applied once its identity is known.
      if (template && saved.label) {
        void app.services.sessions.label(session, saved.label).catch((error) =>
          showActionError("Agent created, but the label could not be saved", error),
        ).finally(start);
      } else start();
    });
  };

  return (
    <form class="agent-form" onSubmit={submit}>
      <fieldset class="agent-fields" disabled={save.busy()}>
        <div class="agent-grid">
          <Field label="Name"><TextInput initial={props.initial.name} onInput={(name) => patch({ name })} /></Field>
          <Field label="Label"><TextInput initial={props.initial.label} onInput={(label) => patch({ label })} /></Field>
          <ProjectField value={draft().project} onChange={(project) => patch({ project, worktree: undefined })} />
          <Show when={draft().project} keyed>
            {(project) => <WorktreeField project={project} value={draft().worktree ?? ""}
              onChange={(worktree) => patch({ worktree })} />}
          </Show>
          <Show when={!props.source}>
            <Field label="Agent template" error={templatesError()}>
              <Select value={templateName} onChange={selectTemplate} options={[
                { value: "", label: "None" },
                ...(templates() ?? []).map(({ name }) => ({ value: name, label: name })),
              ]} />
            </Field>
          </Show>
          <Field label="Command preset" error={presetsError()}>
            <Select value={() => draft().command ?? ""} onChange={(command) => patch({ command })} options={commands()} />
          </Field>
          <Field label="Command override">
            <TextInput initial={draft().cmd} onInput={(cmd) => patch({ cmd: cmd || undefined })} monospace />
          </Field>
          <Field label="Arguments">
            <TextInput initial={draft().args} onInput={(args) => patch({ args: args || undefined })} monospace />
          </Field>
          <Field label="Network">
            <Select value={() => draft().network ?? ""} onChange={(network) => patch({ network: network || undefined })}
              options={[
                { value: "", label: "Inherit" },
                { value: "private", label: "Private" },
                { value: "none", label: "Disabled" },
                { value: "host", label: "Host" },
              ]} />
          </Field>
          <Field label="DNS">
            <Select value={() => draft().dns?.mode ?? ""} onChange={(mode) => patch({
              dns: mode ? { mode, servers: mode === "servers" ? dnsServers(dnsText()) : [] } : undefined,
            })} options={[
              { value: "", label: "Inherit" },
              { value: "resolved", label: "Daemon resolver" },
              { value: "servers", label: "Custom IPv4 servers" },
            ]} />
          </Field>
          <Show when={draft().dns?.mode === "servers"}>
            <Field label="DNS server addresses" hint="Separate IPv4 addresses with commas">
              <TextInput initial={dnsText()} onInput={(value) => {
                setDnsText(value);
                patch({ dns: { mode: "servers", servers: dnsServers(value) } });
              }}
              />
            </Field>
          </Show>
        </div>
        <ProjectMounts project={draft().project ?? ""} />
        <fieldset class="agent-fields">
          <legend>Sandbox presets</legend>
          <div class="agent-checks">
            <For each={sandboxOptions()} keyed={(preset) => preset.name}>
              {(preset) => <Checkbox label={preset().warning && preset().warning !== "none"
                ? `${preset().name} (${preset().warning === "host_control" ? "host control" : "sensitive"})` : preset().name}
                checked={() => draft().sandbox?.includes(preset().name) === true}
                onChange={(checked) => patch({ sandbox: checked
                  ? [...(draft().sandbox ?? []), preset().name]
                  : draft().sandbox?.filter((name) => name !== preset().name) })}
              />}
            </For>
          </div>
        </fieldset>
        <div class="agent-checks">
          <Checkbox checked={() => draft().autostart === true} onChange={(autostart) => patch({ autostart })} label="Autostart" />
          <Checkbox checked={() => draft().autoResume === true} onChange={(autoResume) => patch({ autoResume })} label="Auto-resume" />
          <Checkbox checked={() => draft().persistentTmp === true} onChange={(persistentTmp) => patch({ persistentTmp })} label="Persistent /tmp" />
          <Show when={!editing}><Checkbox checked={launch} onChange={setLaunch} label="Open and start after creation" /></Show>
        </div>
        <Button onClick={loadPreview} disabled={previewRequest.busy()}>Preview settings</Button>
        <Status busy={previewRequest.busy()} error={previewRequest.error()} />
        <Show when={preview()}>
          {(result) => <div class="agent-preview">
            <strong>{result().subtitle || result().title}</strong>
            <For each={result().notes}>{(note) => <p>{note}</p>}</For>
            <dl><For each={result().fields}>{(field) => <><dt>{field.label}</dt><dd>{field.values.join(", ")}</dd></>}</For></dl>
          </div>}
        </Show>
      </fieldset>
      <FormActions close={props.close} busy={save.busy()} error={save.error()}
        submit={editing ? "Save changes" : props.mode === "duplicate" ? "Duplicate agent" : "Create agent"} />
    </form>
  );
}
