//! Tabbed agent and template forms, with saved configuration as the edit baseline.

import { createSignal, Match, onSettled, Show, Switch, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { SessionDraft } from "../../app/services/sessions";
import type { AgentTemplate, SessionView } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { sessionNameError } from "../../sidebar/agents/agentModel";
import { copyName } from "../../ui/kit/copyName";
import { EditorForm } from "../../ui/kit/EditorForm";
import { Button, Status } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { confirmSubmission, promptText } from "../../ui/kit/prompts";
import { useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { daemonSettings } from "../settings/ConfigPage";
import { useProfiles } from "../settings/pages/profiles";
import { AgentPermissionsForm } from "./AgentPermissionsForm";
import { useResource } from "./forms";
import {
  GeneralTab,
  LimitsTab,
  missingProfiles,
  PreviewTab,
  SandboxTab,
  type SessionFormModel,
} from "./SessionEditorTabs";
import {
  errandDraft,
  launchCommand,
  limitText,
  parseDns,
  parseLimits,
  sandboxDependencies,
  templateRequest,
  templateSettings,
} from "./sessionDraft";
import { openTerminal, retargetTerminals } from "./sessionUi";
import "../settings/settings.css";
import "./agents.css";

export type EditorMode = "edit" | "duplicate";

const tabs = [
  { key: "general", label: "General" },
  { key: "sandbox", label: "Sandbox" },
  { key: "limits", label: "Resource limits" },
  { key: "permissions", label: "Permissions" },
  { key: "preview", label: "Preview" },
] as const;

/**
 * What the form edits: an agent (new, from a template, edited or duplicated), a
 * template, or only a worker's permissions, which is an edited agent that is a worker.
 */
type Kind = "agent" | "template" | "worker";

type FormOptions = {
  kind: Exclude<Kind, "worker">;
  source?: SessionView;
  mode?: EditorMode;
  template?: AgentTemplate;
  /** A template opened as a copy. */
  copy?: boolean;
  /** The project a new agent starts in. */
  project?: string;
};

export function openSessionEditor(source?: SessionView, mode: EditorMode = "edit"): void {
  openEditor(source ? (mode === "duplicate" ? `Copy of '${source.name}'` : `Edit '${source.name}'`) : "New agent", {
    kind: "agent",
    source,
    mode,
  });
}

/** A new agent in `project`, from a template or blank. */
export function openNewAgent(project: string, template?: AgentTemplate): void {
  openEditor("New agent", { kind: "agent", template, project });
}

export function openAgentFromTemplate(template: AgentTemplate): void {
  openNewAgent("", template);
}

export function openTemplateEditor(template?: AgentTemplate, copy = false): void {
  openEditor(template?.version && !copy ? "Edit template" : "New template", { kind: "template", template, copy });
}

function openEditor(title: string, options: FormOptions): void {
  openDialog(title, (close) => <SessionEditor {...options} close={close} />, { wide: true, resizable: true });
}

function SessionEditor(props: FormOptions & { close: () => void }) {
  const app = useApp();
  const loader = useSubmission();
  const source = props.source;
  const kind: Kind =
    props.kind === "agent" && source?.worker?.enabled && props.mode !== "duplicate" ? "worker" : props.kind;
  const template = props.template;
  const initialName =
    props.copy && template
      ? copyName(
          template.name,
          app.services.launchCatalog.templates.value.get()?.map(({ name }) => name) ?? [],
          "template",
        )
      : template?.name;
  const [initial, setInitial] = createSignal<SessionDraft | null>(
    !source
      ? {
          ...templateSettings(template),
          name: kind === "template" ? initialName : "",
          ...(props.project ? { project: props.project } : {}),
        }
      : kind === "worker"
        ? { workers: source.launch?.workers, permissions: source.launch?.permissions }
        : null,
  );
  onSettled(() => {
    if (!source || kind === "worker") return;
    const load = async (): Promise<SessionDraft> =>
      props.mode === "duplicate" && source.ephemeral ? errandDraft(source) : app.services.sessions.loadDraft(source);
    void loader.run(load, (saved) => {
      setInitial(
        props.mode === "duplicate"
          ? {
              ...saved,
              name: copyName(
                source.name,
                app.hub.sessions.get().map(({ name }) => name),
                "agent",
              ),
              label: undefined,
              stateId: undefined,
              worker: undefined,
              parent: undefined,
              taskId: undefined,
            }
          : saved,
      );
    });
  });
  return (
    <Show when={initial()} fallback={<Status busy={loader.busy()} error={loader.error()} />}>
      {(draft) => <SessionForm {...props} kind={kind} initial={draft()} />}
    </Show>
  );
}

function SessionForm(props: Omit<FormOptions, "kind"> & { kind: Kind; initial: SessionDraft; close: () => void }) {
  const app = useApp();
  const { launchCatalog, library, boards, sessions } = app.services;
  const templates = useResource(launchCatalog.templates);
  const presets = useResource(launchCatalog.presets);
  const prompts = useResource(library.items);
  // Watched, not just held: no push refreshes the catalog, so only the board poll
  // brings another client's project or board changes to the Visible boards choices.
  onSettled(() => boards.watch());
  const boardCatalog = useValue(boards.catalog.value);
  const boardError = useValue(boards.catalog.error);
  const presetsError = useValue(launchCatalog.presets.error);
  const capabilities = useValue(app.hub.capabilities);
  // The form owns its draft from here on; the loaded value seeds it once.
  const initial = untrack(() => props.initial);
  const kind = untrack(() => props.kind);
  const isTemplate = kind === "template";
  const isWorker = kind === "worker";
  const [tab, setTab] = createSignal<(typeof tabs)[number]["key"]>(isWorker ? "permissions" : "general");
  const [draft, setDraft] = createSignal(initial);
  const [dnsText, setDnsText] = createSignal(initial.dns?.servers?.join(", ") ?? "");
  const [limits, setLimits] = createSignal(limitText(initial.limits));
  const [description, setDescription] = createSignal(props.template?.description ?? "");
  const [version, setVersion] = createSignal(props.copy ? 0n : (props.template?.version ?? 0n));
  const save = useSubmission();
  const editing = !!(kind === "agent" && props.source && props.mode === "edit");
  const nameError = () => (kind === "agent" ? sessionNameError(draft().name?.trim() ?? "") : null);
  // A new agent starts at once; it cannot without its profile, which the form offers to create.
  const profileMissing = () =>
    !editing && kind === "agent" && missingProfiles(profileApps(), profiles.value(), profileName()).length > 0;
  const canSave = () =>
    !save.busy() && !nameError() && !profileMissing() && (!isWorker || !!props.source?.worker?.parentBound);

  const patch = (update: Partial<SessionDraft>) => setDraft((current) => ({ ...current, ...update }));
  const sandboxCatalog = () => presets()?.presets ?? [];
  const settings = daemonSettings(app.hub);
  const config = useValue(settings.config.value);
  onSettled(() => settings.config.retain());
  const commands = () => presets()?.commands ?? [];
  const profiles = useProfiles();
  // The apps whose configuration this agent reads from a profile, by its presets and what they
  // require, as the daemon resolves them. One profile name applies to each.
  const profileApps = () => {
    const names = [...(selectedCommand()?.sandbox ?? []), ...(draft().sandbox ?? [])];
    const all = new Set([...names, ...sandboxDependencies(names, sandboxCatalog())]);
    return profiles.value()?.apps.filter((entry) => all.has(entry.name)) ?? [];
  };
  const profileName = () => draft().profile?.trim() || profiles.value()?.defaultName || "default";
  const selectedCommand = () => {
    const name = draft().command;
    const command = commands().find((command) => command.name === name);
    return command && launchCommand(command);
  };
  const form: SessionFormModel = {
    isTemplate,
    editing,
    source: props.source,
    template: props.template,
    draft,
    patch,
    commands,
    selectedCommand,
    sandboxCatalog,
    switches: () => presets()?.switches ?? [],
    globalAllow: (id) => !!config()?.values?.defaults?.allow[id],
    profiles,
    profileApps,
    profileName,
  };
  const body = (): SessionDraft => ({
    ...draft(),
    name: draft().name?.trim(),
    limits: parseLimits(limits()),
    dns: draft().dns?.mode === "servers" ? { mode: "servers", servers: parseDns(dnsText()) } : draft().dns,
  });
  const recipe = () => templateRequest(body(), description(), version(), selectedCommand(), sandboxCatalog());
  const previewBody = (): RequestOf<"settingsPreview", "POST"> =>
    isTemplate
      ? { recipe: true, template: recipe() }
      : { existing: editing ? props.source?.name : undefined, session: body(), template: props.template };

  const reload = () =>
    void save.run(
      async () => {
        // Per run, not per form: the draft survives a reconnect and saves on the new connection.
        const generation = requireConnection(app.hub);
        await launchCatalog.templates.refresh();
        requireConnection(app.hub, generation);
        const error = launchCatalog.templates.error.get();
        if (error) throw new Error(error);
        const current = launchCatalog.templates.value.get()?.find(({ name }) => name === props.template?.name);
        if (!current) throw new Error("Template no longer exists. Your draft has been kept.");
        return current;
      },
      (current) => {
        const settings = templateSettings(current);
        setDraft({ ...settings, name: current.name });
        setDescription(current.description);
        setVersion(current.version);
        setLimits(limitText(settings.limits));
        setDnsText(settings.dns?.servers?.join(", ") ?? "");
      },
    );

  const submit = (event: SubmitEvent) => {
    event.preventDefault();
    if (!canSave()) return;
    void save.run(async () => {
      const generation = requireConnection(app.hub);
      const source = props.source;
      if (isWorker && source) {
        await sessions.savePermissions(source, {
          taskId: source.worker?.taskId,
          permissions: draft().permissions ?? {},
          workers: draft().workers ?? {},
        });
      } else if (isTemplate) {
        if (!draft().name?.trim()) throw new Error("Enter a template name.");
        await launchCatalog.saveTemplate(recipe(), version() ? props.template?.name : undefined);
      } else {
        const saved = body();
        if (!saved.name || !saved.project) throw new Error("Enter an agent name and project.");
        if (source && editing) {
          await sessions.update(source, saved, (next) => retargetTerminals(app, source.name, next));
        } else {
          const created = await sessions.create(saved, props.template?.name);
          requireConnection(app.hub, generation);
          openTerminal(app, created.name);
        }
      }
    }, props.close);
  };

  const reset = (source: SessionView) =>
    confirmSubmission(
      "Reset private state",
      `Reset private state for '${source.name}'? This stops the agent. The old state stays recoverable for 14 days.`,
      async () => {
        requireConnection(app.hub);
        await sessions.resetState(source);
      },
    );
  const saveAs = (source: SessionView) =>
    promptText({
      title: "Save agent as template",
      initial: source.name,
      note: `Save agent-owned settings from the saved agent '${source.name}'. Project mounts stay contextual.`,
      validate: (name) => (name.trim() ? null : "Enter a template name."),
      submit: async (name) => {
        requireConnection(app.hub);
        await launchCatalog.captureTemplate(source.name, name.trim());
      },
    });

  return (
    <EditorForm
      class="agent-form"
      fieldsClass="agent-fields"
      tabs={isWorker ? [tabs[3]] : tabs}
      active={tab}
      onSelect={setTab}
      busy={save.busy()}
      error={save.error()}
      canSave={canSave()}
      onSubmit={submit}
      close={props.close}
      actions={
        <>
          <Show when={isTemplate && version() !== 0n}>
            <Button disabled={save.busy()} onClick={reload}>
              Reload
            </Button>
          </Show>
          <Show when={editing && props.source}>
            {(source) => (
              <>
                <Button kind="danger" disabled={save.busy()} onClick={() => reset(source())}>
                  Reset private state
                </Button>
                <Button disabled={save.busy()} onClick={() => saveAs(source())}>
                  Save as template
                </Button>
              </>
            )}
          </Show>
        </>
      }
    >
      <Switch>
        <Match when={tab() === "general"}>
          <GeneralTab
            form={form}
            nameError={nameError()}
            presetsError={presetsError()}
            description={description()}
            setDescription={setDescription}
            prompts={(prompts() ?? []).flatMap(({ name, kind }) => (kind === "prompt" && name ? [name] : []))}
          />
        </Match>
        <Match when={tab() === "sandbox"}>
          <SandboxTab form={form} dnsText={dnsText()} setDnsText={setDnsText} />
        </Match>
        <Match when={tab() === "limits"}>
          <LimitsTab
            supported={isTemplate || !!capabilities()?.perSessionLimits}
            limits={limits}
            setLimits={setLimits}
          />
        </Match>
        <Match when={tab() === "permissions"}>
          <AgentPermissionsForm
            draft={draft()}
            patch={patch}
            boards={boardCatalog()?.boards ?? []}
            boardError={boardError()}
            templates={templates() ?? []}
            recipe={isTemplate}
          />
        </Match>
        <Match when={tab() === "preview"}>
          <PreviewTab request={previewBody} />
        </Match>
      </Switch>
    </EditorForm>
  );
}
