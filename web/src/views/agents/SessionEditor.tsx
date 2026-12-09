//! Tabbed agent and template forms, with saved configuration as the edit baseline.

import { createEffect, createSignal, For, Match, onSettled, Show, Switch, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { SessionDraft } from "../../app/services/sessions";
import type { AgentTemplate, CommandPreset, SessionView, SettingsPreview } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { sessionNameError } from "../../sidebar/agents/agentModel";
import { copyName } from "../../ui/kit/copyName";
import { Button, Checkbox, Field, Select, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { confirmSubmission, promptText } from "../../ui/kit/prompts";
import { type Choice, ChoiceList, Selector, type SelectorOption, TabbedForm } from "../../ui/kit/Selector";
import { useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { editProject } from "../projects/ProjectEditor";
import { daemonSettings } from "../settings/ConfigPage";
import { ResetControl } from "../settings/controls";
import { MissingProfile, useProfiles } from "../settings/pages/profiles";
import { hostControlPresets, SwitchHelpButton, switchGroups, switchOwned } from "../settings/pages/sandboxAccess";
import { presetWarning } from "../settings/presetWarnings";
import { AgentPermissionsForm } from "./AgentPermissionsForm";
import { ProjectField, ProjectMounts, useResource, WorktreeField } from "./forms";
import {
  launchCommand,
  limitFields,
  limitKeys,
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

const flags = [
  { key: "autostart", label: "Start with the daemon" },
  { key: "autoResume", label: "Auto-resume last conversation" },
  { key: "persistentTmp", label: "Persistent /tmp" },
] as const;

type FormOptions = {
  source?: SessionView;
  mode?: EditorMode;
  template?: AgentTemplate;
  recipe?: boolean;
  copy?: boolean;
};

export function openSessionEditor(source?: SessionView, mode: EditorMode = "edit"): void {
  openEditor(source ? (mode === "duplicate" ? `Copy of '${source.name}'` : `Edit '${source.name}'`) : "New agent", {
    source,
    mode,
  });
}

export function openAgentFromTemplate(template: AgentTemplate): void {
  openEditor("New agent", { template });
}

export function openTemplateEditor(template?: AgentTemplate, copy = false): void {
  openEditor(template?.version && !copy ? "Edit template" : "New template", { template, recipe: true, copy });
}

function openEditor(title: string, options: FormOptions): void {
  openDialog(title, (close) => <SessionEditor {...options} close={close} />, { wide: true, resizable: true });
}

function SessionEditor(props: FormOptions & { close: () => void }) {
  const app = useApp();
  const loader = useSubmission();
  const source = props.source;
  const worker = source?.worker?.enabled && props.mode !== "duplicate";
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
          name: props.recipe ? initialName : "",
        }
      : worker
        ? { workers: source.launch?.workers, permissions: source.launch?.permissions }
        : null,
  );
  onSettled(() => {
    if (!source || worker) return;
    // Errands have a launch view but no saved config to load.
    const load = async (): Promise<SessionDraft> => {
      if (props.mode !== "duplicate" || !source.ephemeral) return app.services.sessions.loadDraft(source);
      const launch = source.launch;
      return {
        project: source.project,
        worktree: source.worktree,
        command: launch?.command,
        cmd: launch?.cmd,
        args: launch?.args,
        sandbox: launch?.sandbox,
        network: launch?.network,
        dns: launch?.dns,
        workers: launch?.workers,
        permissions: launch?.permissions,
        limits: launch?.limits,
        autostart: launch?.autostart,
        autoResume: launch?.autoResume,
        persistentTmp: launch?.persistentTmp,
        initialPrompt: launch?.initialPrompt,
      };
    };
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
      {(draft) => <SessionForm {...props} initial={draft()} worker={!!worker} />}
    </Show>
  );
}

function SessionForm(props: FormOptions & { initial: SessionDraft; worker: boolean; close: () => void }) {
  const app = useApp();
  const { launchCatalog, library, boards, sessions } = app.services;
  const templates = useResource(launchCatalog.templates);
  const presets = useResource(launchCatalog.presets);
  const prompts = useResource(library.items);
  const boardCatalog = useResource(boards.catalog);
  const boardError = useValue(boards.catalog.error);
  const presetsError = useValue(launchCatalog.presets.error);
  const capabilities = useValue(app.hub.capabilities);
  const connection = useValue(app.hub.status);
  const generation = app.hub.generation;
  // The form owns its draft from here on; the loaded value seeds it once.
  const initial = untrack(() => props.initial);
  const [tab, setTab] = createSignal<(typeof tabs)[number]["key"]>(
    untrack(() => props.worker) ? "permissions" : "general",
  );
  const [draft, setDraft] = createSignal(initial);
  const [dnsText, setDnsText] = createSignal(initial.dns?.servers?.join(", ") ?? "");
  const [limits, setLimits] = createSignal(limitText(initial.limits));
  const [description, setDescription] = createSignal(props.template?.description ?? "");
  const [version, setVersion] = createSignal(props.copy ? 0n : (props.template?.version ?? 0n));
  const save = useSubmission();
  const editing = props.source && props.mode === "edit";
  const nameError = () => (props.recipe || props.worker ? null : sessionNameError(draft().name?.trim() ?? ""));
  // A new agent starts at once; it cannot without its profile, which the form offers to create.
  const profileMissing = () =>
    !editing &&
    !props.recipe &&
    !!profiles.value() &&
    profileApps().some(
      (entry) =>
        !profiles.value()?.profiles.some((profile) => profile.app === entry.name && profile.name === profileName()),
    );
  const canSave = () =>
    !save.busy() && !nameError() && !profileMissing() && (!props.worker || !!props.source?.worker?.parentBound);

  const patch = (update: Partial<SessionDraft>) => setDraft((current) => ({ ...current, ...update }));
  const sandboxCatalog = () => presets()?.presets ?? [];
  const settings = daemonSettings(app.hub);
  const config = useValue(settings.config.value);
  onSettled(() => settings.config.retain());
  const switches = () => presets()?.switches ?? [];
  const globalAllow = (id: string) => !!config()?.values?.defaults?.allow[id];
  const switchOn = (id: string) => draft().allow?.[id] ?? globalAllow(id);
  const owned = () => switchOwned(switches(), sandboxCatalog());
  // What lets this agent leave the sandbox: host switches that are on, and presets that reach the host.
  const hostReach = () => [
    ...switches()
      .filter((entry) => entry.group === "host" && switchOn(entry.id))
      .map((entry) => entry.label),
    ...hostControlPresets(
      [...(selectedCommand()?.sandbox ?? []), ...(draft().sandbox ?? [])],
      sandboxCatalog(),
      owned(),
    ).map((preset) => `the ${preset.name} preset`),
  ];
  // An agent keeps a switch of its own only while it differs from Settings; reset follows Settings again.
  const setSwitch = (id: string, on?: boolean) => {
    const allow = { ...(draft().allow ?? {}) };
    if (on === undefined || on === globalAllow(id)) delete allow[id];
    else allow[id] = on;
    patch({ allow });
  };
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
  const commandOptions = (): SelectorOption<string>[] => {
    const option = (command: CommandPreset, label = command.name ?? "") => ({
      value: command.name ?? "",
      label,
      tip: command.cmd,
    });
    return [
      { value: "", label: "Daemon default" },
      ...commands()
        .filter((command) => command.name)
        // A feature-tuned command line is long; it stays in the tip.
        .map((command) =>
          option(launchCommand(command), command.features.length ? command.name : `${command.name} · ${command.cmd}`),
        ),
      { value: "@custom", label: "Custom command" },
    ];
  };
  // `EditSessionDialog.CommandNote`.
  const commandNote = () => {
    const preset = selectedCommand();
    if (preset) {
      const sandbox = preset.sandbox.length ? `  Sandbox: ${preset.sandbox.join(", ")}.` : "";
      return `If blank, the daemon runs '${preset.cmd}'.${sandbox}`;
    }
    if (draft().cmd?.trim()) return "This custom command does not use an app preset or its sandbox settings.";
    if (props.recipe) return "If blank, a new agent uses the destination daemon's default command.";
    const agent = editing ? props.source?.launch?.agent : undefined;
    return agent
      ? `If blank, the daemon runs its default agent ('${agent}').`
      : "If blank, the daemon runs its default agent.";
  };
  const sandboxChoices = () => {
    const selected = draft().sandbox ?? [];
    const inherited = selectedCommand()?.sandbox ?? [];
    const catalog = sandboxCatalog();
    const required = sandboxDependencies([...inherited, ...selected], catalog);
    const definitions = new Map(catalog.map((preset) => [preset.name, preset]));
    const names = [...new Set([...inherited, ...selected, ...required, ...definitions.keys()])]
      .filter((name): name is string => !!name && name !== "global")
      .sort(
        (a, b) =>
          Number(definitions.get(b)?.source === "system") - Number(definitions.get(a)?.source === "system") ||
          a.localeCompare(b, undefined, { sensitivity: "base" }),
      );
    const fromCommand: Choice[] = [];
    const dependencies: Choice[] = [];
    const additions: Choice[] = [];
    const available: Choice[] = [];
    for (const name of names) {
      const definition = definitions.get(name);
      const warning = definition && presetWarning(definition, catalog);
      const switchControlled = owned().has(name);
      const base = {
        key: name,
        label: switchControlled
          ? `${name} (ignored: use the Access switches)`
          : definition
            ? name
            : `${name} (missing)`,
        tip: [warning?.details, definition?.description].filter(Boolean).join("\n"),
        warn: !definition || !!warning?.tone,
      };
      if (inherited.includes(name)) fromCommand.push({ ...base, group: "From command", locked: true, on: true });
      else if (required.has(name) && !selected.includes(name)) {
        dependencies.push({ ...base, group: "Required by selected presets", locked: true, on: true });
      }
      if (selected.includes(name))
        additions.push({
          ...base,
          group: props.recipe ? "Added by template" : "Added by this agent",
          on: true,
        });
      // Built-in presets are reached through the switches and app presets; only custom ones are offered.
      else if (!inherited.includes(name) && !required.has(name) && definition?.source === "user")
        available.push({ ...base, group: "Available additions", on: false });
    }
    const warnings = [
      ...new Set(
        [...inherited, ...selected, "global"].flatMap((name) => {
          const definition = definitions.get(name);
          return definition ? presetWarning(definition, catalog).details.split("\n").filter(Boolean) : [];
        }),
      ),
    ];
    return { choices: [...fromCommand, ...dependencies, ...additions, ...available], warnings };
  };
  const body = (): SessionDraft => ({
    ...draft(),
    name: draft().name?.trim(),
    limits: parseLimits(limits()),
    dns: draft().dns?.mode === "servers" ? { mode: "servers", servers: parseDns(dnsText()) } : draft().dns,
  });
  const recipe = () => templateRequest(body(), description(), version(), selectedCommand(), sandboxCatalog());
  const previewBody = (): RequestOf<"settingsPreview", "POST"> =>
    props.recipe
      ? { recipe: true, template: recipe() }
      : { existing: editing ? props.source?.name : undefined, session: body(), template: props.template };

  const reload = () =>
    void save.run(
      async () => {
        requireConnection(app.hub, generation);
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
      requireConnection(app.hub, generation);
      const source = props.source;
      if (props.worker && source) {
        await sessions.savePermissions(source, {
          taskId: source.worker?.taskId,
          permissions: draft().permissions ?? {},
          workers: draft().workers ?? {},
        });
      } else if (props.recipe) {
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

  const chooseProject = (project: string) => patch({ project, worktree: undefined });
  const reset = (source: SessionView) =>
    confirmSubmission(
      "Reset private state",
      `Reset private state for '${source.name}'? This stops the agent. The old state stays recoverable for 14 days.`,
      async () => {
        requireConnection(app.hub, generation);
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
        requireConnection(app.hub, generation);
        await launchCatalog.captureTemplate(source.name, name.trim());
      },
    });

  return (
    <form class="agent-form" aria-busy={save.busy() ? "true" : "false"} onSubmit={submit}>
      <TabbedForm
        tabs={props.worker ? [tabs[3]] : tabs}
        active={tab}
        onSelect={setTab}
        footer={
          <>
            <Show when={props.recipe && version() !== 0n}>
              <Button disabled={save.busy()} onClick={reload}>
                Reload
              </Button>
            </Show>
            <Show when={editing && !props.worker && props.source}>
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
            <Button onClick={props.close} disabled={save.busy()}>
              Cancel
            </Button>
            <Button type="submit" kind="primary" disabled={!canSave()}>
              Save
            </Button>
          </>
        }
      >
        <fieldset class="agent-fields" disabled={save.busy()}>
          <Switch>
            <Match when={tab() === "general"}>
              <Show when={props.template && !props.recipe}>
                <Status>Template: {props.template?.name}. This agent copies its settings once.</Status>
              </Show>
              <Field label={props.recipe ? "Template name" : "Name"} error={nameError()}>
                <TextInput value={draft().name} onInput={(name) => patch({ name })} />
              </Field>
              <Show
                when={props.recipe}
                fallback={
                  <>
                    <ProjectField
                      value={draft().project}
                      onChange={chooseProject}
                      onCreate={() => editProject(undefined, chooseProject)}
                    />
                    <Show when={draft().project}>
                      {(project) => (
                        <>
                          <WorktreeField
                            project={project()}
                            value={draft().worktree ?? ""}
                            onChange={(worktree) => patch({ worktree })}
                          />
                          <ProjectMounts project={project()} />
                        </>
                      )}
                    </Show>
                  </>
                }
              >
                <Field label="Description">
                  <TextArea value={description()} onInput={setDescription} />
                </Field>
              </Show>
              <Field label="Command" error={presetsError()}>
                <Selector
                  value={() => draft().command || (draft().cmd?.trim() ? "@custom" : "")}
                  options={commandOptions}
                  placeholder={`${draft().command} (unknown here)`}
                  onChange={(command) =>
                    patch(
                      command === "" ? { command, cmd: undefined } : { command: command === "@custom" ? "" : command },
                    )
                  }
                />
              </Field>
              <Show when={profileApps().length > 0}>
                {(() => {
                  const known = (app: string) =>
                    profiles.value()?.profiles.filter((profile) => profile.app === app) ?? [];
                  const missingApps = () =>
                    profiles.value()
                      ? profileApps().filter((entry) => !known(entry.name).some((p) => p.name === profileName()))
                      : [];
                  const describe = (name: string) => {
                    const found = profileApps().map((entry) => ({
                      entry,
                      profile: known(entry.name).find((profile) => profile.name === name),
                    }));
                    const missing = found.filter((item) => !item.profile);
                    if (missing.length === found.length) return `${name} (does not exist)`;
                    if (missing.length)
                      return `${name} (no ${missing.map((item) => item.entry.label).join(" or ")} profile)`;
                    return found.every((item) => item.profile?.loggedIn) ? name : `${name} (not logged in)`;
                  };
                  return (
                    <>
                      <Field
                        label={`${profileApps()
                          .map((entry) => entry.label)
                          .join(" and ")} profile`}
                        hint="Its settings, login, hooks and MCP servers. Manage profiles in Settings › Storage."
                        error={profiles.error()}
                      >
                        <Select
                          value={profileName}
                          onChange={(profile) => patch({ profile })}
                          options={[
                            ...new Set([
                              profiles.value()?.defaultName ?? "default",
                              ...profileApps().flatMap((entry) => known(entry.name).map((profile) => profile.name)),
                              profileName(),
                            ]),
                          ].map((name) => ({ value: name, label: describe(name) }))}
                        />
                      </Field>
                      <For each={missingApps()}>{(entry) => <MissingProfile app={entry} name={profileName()} />}</For>
                    </>
                  );
                })()}
              </Show>
              <Field label="Command line override" hint={commandNote()}>
                <TextInput value={draft().cmd} onInput={(cmd) => patch({ cmd })} monospace />
              </Field>
              <Field label="Arguments" hint="Appended to the command line. Quote values containing spaces.">
                <TextInput value={draft().args} onInput={(args) => patch({ args })} monospace />
              </Field>
              <For each={flags}>
                {({ key, label }) => (
                  <Show
                    when={props.recipe}
                    fallback={
                      <Checkbox
                        label={label}
                        checked={() => draft()[key] === true}
                        onChange={(value) => patch({ [key]: value })}
                      />
                    }
                  >
                    <Field label={label}>
                      <Select
                        value={() => (draft()[key] === undefined ? "" : String(draft()[key]))}
                        options={[
                          { value: "", label: "Session default" },
                          { value: "true", label: "Enabled" },
                          { value: "false", label: "Disabled" },
                        ]}
                        onChange={(value) => patch({ [key]: value ? value === "true" : undefined })}
                      />
                    </Field>
                  </Show>
                )}
              </For>
              <Field label="Initial Library Prompt">
                <Select
                  value={() => draft().initialPrompt ?? ""}
                  onChange={(initialPrompt) => patch({ initialPrompt })}
                  options={[
                    { value: "", label: "None" },
                    ...(prompts() ?? []).flatMap(({ name, kind }) =>
                      kind === "prompt" && name ? [{ value: name, label: name }] : [],
                    ),
                  ]}
                />
              </Field>
            </Match>
            <Match when={tab() === "sandbox"}>
              <Field label="Network" hint="This setting stays with the agent when its project changes.">
                <Selector
                  value={() => draft().network ?? ""}
                  placeholder="Private network"
                  onChange={(network) => patch({ network })}
                  options={[
                    { value: "none", label: "No network" },
                    { value: "private", label: "Private network (Internet, no host loopback)" },
                    { value: "host", label: "Host network (daemon’s local network)" },
                  ]}
                />
              </Field>
              <Field label="DNS">
                <Select
                  value={() => draft().dns?.mode ?? "resolved"}
                  onChange={(mode) => patch({ dns: { mode, servers: [] } })}
                  options={[
                    { value: "resolved", label: "System resolver" },
                    { value: "servers", label: "Custom DNS servers" },
                  ]}
                />
              </Field>
              <Show when={draft().dns?.mode === "servers"}>
                <Field label="DNS servers" hint="Enter one or two IPv4 addresses, separated by commas or spaces.">
                  <TextInput value={dnsText()} onInput={setDnsText} monospace />
                </Field>
              </Show>
              <h3>Access</h3>
              <Show when={hostReach().length}>
                <Status error={`Can leave the sandbox: ${hostReach().join(", ")}.`} />
              </Show>
              <For each={switchGroups}>
                {(group) => (
                  <>
                    <h4>{group.title}</h4>
                    <For each={switches().filter((entry) => entry.group === group.id)}>
                      {(entry) => (
                        <div class="field">
                          <span class="field-label">
                            {entry.label}
                            <SwitchHelpButton entry={entry} catalog={sandboxCatalog()} />
                          </span>
                          <div class="agent-switch">
                            <Checkbox
                              bare
                              label={entry.label}
                              checked={() => switchOn(entry.id)}
                              onChange={(on) => setSwitch(entry.id, on)}
                            />
                            <ResetControl
                              label={entry.label}
                              reset={draft().allow?.[entry.id] === undefined ? undefined : () => setSwitch(entry.id)}
                            />
                          </div>
                          <span class="field-hint">{entry.allows}</span>
                        </div>
                      )}
                    </For>
                  </>
                )}
              </For>
              <h3>Presets</h3>
              <For each={sandboxChoices().warnings}>{(warning) => <Status error={warning} />}</For>
              <ChoiceList
                choices={sandboxChoices().choices}
                empty="No custom presets. Add one in Settings › Sandbox › Presets."
                onChange={(name, checked) =>
                  patch({
                    sandbox: checked
                      ? [...(draft().sandbox ?? []), name]
                      : draft().sandbox?.filter((selected) => selected !== name),
                  })
                }
              />
            </Match>
            <Match when={tab() === "limits"}>
              <Show
                when={props.recipe || capabilities()?.perSessionLimits}
                fallback={
                  <Status>
                    This runtime does not support per-agent limits. Slopcar applies limits to the whole daemon.
                  </Status>
                }
              >
                <Status>Leave a field blank for no cap.</Status>
                <For each={limitKeys}>
                  {(key) => (
                    <Field label={limitFields[key]}>
                      <TextInput
                        value={limits()[key]}
                        onInput={(value) => setLimits((previous) => ({ ...previous, [key]: value }))}
                      />
                    </Field>
                  )}
                </For>
              </Show>
            </Match>
            <Match when={tab() === "permissions"}>
              <AgentPermissionsForm
                draft={draft()}
                patch={patch}
                boards={boardCatalog()?.boards ?? []}
                boardError={boardError()}
                templates={templates() ?? []}
                recipe={!!props.recipe}
              />
            </Match>
            <Match when={tab() === "preview"}>
              <Show
                when={connection().kind === "connected"}
                fallback={<Status>Connect to the daemon to preview settings.</Status>}
              >
                <SettingsPreviewPane request={previewBody} generation={generation} />
              </Show>
            </Match>
          </Switch>
        </fieldset>
      </TabbedForm>
      <div role="status">
        <Status busy={save.busy()} error={save.error()} />
      </div>
    </form>
  );
}

function SettingsPreviewPane(props: { request: () => RequestOf<"settingsPreview", "POST">; generation: number }) {
  const { hub } = useApp();
  const [preview, setPreview] = createSignal<SettingsPreview | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [refresh, setRefresh] = createSignal(0);
  createEffect(
    () => {
      refresh();
      try {
        return { body: props.request() };
      } catch (error) {
        return { error: describeError(error) };
      }
    },
    (request) => {
      setPreview(null);
      setError(request.error ?? null);
      setBusy(false);
      if (!request.body) return;
      let current = true;
      setBusy(true);
      void (async () => {
        try {
          requireConnection(hub, props.generation);
          const result = await hub.call("settingsPreview", "POST", { body: request.body });
          requireConnection(hub, props.generation);
          if (current) setPreview(result);
        } catch (error) {
          if (current) setError(describeError(error));
        } finally {
          if (current) setBusy(false);
        }
      })();
      return () => {
        current = false;
      };
    },
  );
  return (
    <>
      <Status busy={busy()} error={error()} />
      <Show when={preview()}>
        {(result) => (
          <div class="agent-preview">
            <strong>{result().title}</strong>
            <Show when={result().subtitle}>
              <p>{result().subtitle}</p>
            </Show>
            <For each={result().notes}>{(note) => <p>{note}</p>}</For>
            <For each={result().fields}>
              {(field) => (
                <>
                  <h3>{field.label}</h3>
                  <Show when={field.values.length} fallback={<p>None</p>}>
                    <ul>
                      <For each={field.values}>{(value) => <li>{value}</li>}</For>
                    </ul>
                  </Show>
                </>
              )}
            </For>
          </div>
        )}
      </Show>
      <Button onClick={() => setRefresh((revision) => revision + 1)} disabled={busy()}>
        Refresh preview
      </Button>
    </>
  );
}
