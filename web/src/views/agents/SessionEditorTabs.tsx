//! The agent and template editor's tabs. `SessionForm` owns the draft and what more
//! than one tab reads (`SessionFormModel`); each tab owns what only it shows.

import { type Accessor, For, type Setter, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { SessionDraft } from "../../app/services/sessions";
import type {
  AgentTemplate,
  CommandPreset,
  ProfileApp,
  ProfilesReply,
  SandboxPreset,
  SandboxSwitch,
  SessionView,
} from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { ChoiceList } from "../../ui/kit/ChoiceList";
import { Button, Checkbox, Field, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { useDaemonRequest } from "../../ui/kit/request";
import { Selector, type SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { editProject } from "../projects/ProjectEditor";
import { ResetControl } from "../settings/controls";
import { MissingProfile, type useProfiles } from "../settings/pages/profiles";
import { hostControlPresets, SwitchHelpButton, switchGroups, switchOwned } from "../settings/pages/sandboxAccess";
import { ProjectField, ProjectMounts, WorktreeField } from "./forms";
import { type LimitText, launchCommand, limitFields, limitKeys, sandboxChoices } from "./sessionDraft";

/** The draft and what the tabs share. */
export interface SessionFormModel {
  readonly isTemplate: boolean;
  /** An existing agent saved in place (not a duplicate). */
  readonly editing: boolean;
  readonly source: SessionView | undefined;
  readonly template: AgentTemplate | undefined;
  draft(): SessionDraft;
  patch(update: Partial<SessionDraft>): void;
  commands(): readonly CommandPreset[];
  /** The draft's command preset, with its launch command line. */
  selectedCommand(): CommandPreset | undefined;
  sandboxCatalog(): readonly SandboxPreset[];
  switches(): readonly SandboxSwitch[];
  /** The switch as Settings sets it for every agent. */
  globalAllow(id: string): boolean;
  readonly profiles: ReturnType<typeof useProfiles>;
  /** The apps that read their configuration from the agent's profile. */
  profileApps(): readonly ProfileApp[];
  profileName(): string;
}

const flags = [
  { key: "autostart", label: "Start with the daemon" },
  { key: "autoResume", label: "Auto-resume last conversation" },
  { key: "persistentTmp", label: "Persistent /tmp" },
] as const;

export function GeneralTab(props: {
  form: SessionFormModel;
  nameError: string | null;
  presetsError: string | null;
  description: string;
  setDescription: (description: string) => void;
  /** Library prompt names. */
  prompts: readonly string[];
}) {
  const form = props.form;
  const { draft, patch, isTemplate } = form;
  const sessions = useValue(useApp().hub.sessions);
  // The daemon refuses renaming a running agent: its process keeps the old name's
  // identity and credential until it restarts.
  const running = () =>
    form.editing && sessions().some(({ name, runtime }) => name === form.source?.name && runtime?.alive);
  const chooseProject = (project: string) => patch({ project, worktree: undefined });
  const commandOptions = (): SelectorOption<string>[] => {
    const option = (command: CommandPreset, label = command.name ?? "") => ({
      value: command.name ?? "",
      label,
      tip: command.cmd,
    });
    return [
      { value: "", label: "Daemon default" },
      ...form
        .commands()
        .filter((command) => command.name)
        // A feature-tuned command line is long; it stays in the tip.
        .map((command) =>
          option(launchCommand(command), command.features.length ? command.name : `${command.name} · ${command.cmd}`),
        ),
      { value: "@custom", label: "Custom command" },
    ];
  };
  // The hint under the command line override.
  const commandNote = () => {
    const preset = form.selectedCommand();
    if (preset) {
      const sandbox = preset.sandbox.length ? `  Sandbox: ${preset.sandbox.join(", ")}.` : "";
      return `If blank, the daemon runs '${preset.cmd}'.${sandbox}`;
    }
    if (draft().cmd?.trim()) return "This custom command does not use an app preset or its sandbox settings.";
    if (isTemplate) return "If blank, a new agent uses the destination daemon's default command.";
    const agent = form.editing ? form.source?.launch?.agent : undefined;
    return agent
      ? `If blank, the daemon runs its default agent ('${agent}').`
      : "If blank, the daemon runs its default agent.";
  };
  return (
    <>
      <Show when={form.template && !isTemplate}>
        <Status>Template: {form.template?.name}. This agent copies its settings once.</Status>
      </Show>
      <Field
        label={isTemplate ? "Template name" : "Name"}
        error={props.nameError}
        hint={running() ? "Stop the agent to rename it." : undefined}
      >
        <TextInput value={draft().name} disabled={running()} onInput={(name) => patch({ name })} />
      </Field>
      <Show
        when={isTemplate}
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
          <TextArea value={props.description} onInput={props.setDescription} />
        </Field>
      </Show>
      <Field label="Command" error={props.presetsError}>
        <Selector
          value={() => draft().command || (draft().cmd?.trim() ? "@custom" : "")}
          options={commandOptions}
          placeholder={`${draft().command} (unknown here)`}
          onChange={(command) =>
            patch(command === "" ? { command, cmd: undefined } : { command: command === "@custom" ? "" : command })
          }
        />
      </Field>
      <Show when={form.profileApps().length > 0}>
        <ProfileField
          apps={form.profileApps()}
          name={form.profileName()}
          profiles={form.profiles.value()}
          error={form.profiles.error()}
          onChange={(profile) => patch({ profile })}
        />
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
            when={isTemplate}
            fallback={
              <Checkbox
                label={label}
                checked={() => draft()[key] === true}
                onChange={(value) => patch({ [key]: value })}
              />
            }
          >
            <Field label={label}>
              <Selector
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
        <Selector
          value={() => draft().initialPrompt ?? ""}
          onChange={(initialPrompt) => patch({ initialPrompt })}
          options={[{ value: "", label: "None" }, ...props.prompts.map((name) => ({ value: name, label: name }))]}
        />
      </Field>
    </>
  );
}

export function SandboxTab(props: { form: SessionFormModel; dnsText: string; setDnsText: (text: string) => void }) {
  const form = props.form;
  const { draft, patch } = form;
  const switchOn = (id: string) => draft().allow?.[id] ?? form.globalAllow(id);
  const owned = () => switchOwned(form.switches(), form.sandboxCatalog());
  // What lets this agent leave the sandbox: host switches that are on, and presets that reach the host.
  const hostReach = () => [
    ...form
      .switches()
      .filter((entry) => entry.group === "host" && switchOn(entry.id))
      .map((entry) => entry.label),
    ...hostControlPresets(
      [...(form.selectedCommand()?.sandbox ?? []), ...(draft().sandbox ?? [])],
      form.sandboxCatalog(),
      owned(),
    ).map((preset) => `the ${preset.name} preset`),
  ];
  // An agent keeps a switch of its own only while it differs from Settings; reset follows Settings again.
  const setSwitch = (id: string, on?: boolean) => {
    const allow = { ...(draft().allow ?? {}) };
    if (on === undefined || on === form.globalAllow(id)) delete allow[id];
    else allow[id] = on;
    patch({ allow });
  };
  const presetChoices = () =>
    sandboxChoices({
      selected: draft().sandbox ?? [],
      inherited: form.selectedCommand()?.sandbox ?? [],
      catalog: form.sandboxCatalog(),
      switchOwned: owned(),
      template: form.isTemplate,
    });
  return (
    <>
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
        <Selector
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
          <TextInput value={props.dnsText} onInput={props.setDnsText} monospace />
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
            <For each={form.switches().filter((entry) => entry.group === group.id)}>
              {(entry) => (
                <div class="agent-switch">
                  <div class="agent-switch-row">
                    <Checkbox
                      label={entry.label}
                      checked={() => switchOn(entry.id)}
                      onChange={(on) => setSwitch(entry.id, on)}
                    />
                    <SwitchHelpButton entry={entry} catalog={form.sandboxCatalog()} />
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
      <For each={presetChoices().warnings}>{(warning) => <Status error={warning} />}</For>
      <ChoiceList
        choices={presetChoices().choices}
        empty="No custom presets. Add one in Settings › Sandbox › Presets."
        onChange={(name, checked) =>
          patch({
            sandbox: checked
              ? [...(draft().sandbox ?? []), name]
              : draft().sandbox?.filter((selected) => selected !== name),
          })
        }
      />
    </>
  );
}

export function LimitsTab(props: {
  /** Templates keep limits even for daemons that cannot apply them per agent. */
  supported: boolean;
  limits: Accessor<LimitText>;
  setLimits: Setter<LimitText>;
}) {
  return (
    <Show
      when={props.supported}
      fallback={
        <Status>This runtime does not support per-agent limits. Slopcar applies limits to the whole daemon.</Status>
      }
    >
      <Status>Leave a field blank for no cap.</Status>
      <For each={limitKeys}>
        {(key) => (
          <Field label={limitFields[key]}>
            <TextInput
              value={props.limits()[key]}
              onInput={(value) => props.setLimits((previous) => ({ ...previous, [key]: value }))}
            />
          </Field>
        )}
      </For>
    </Show>
  );
}

/** What the daemon would launch from the draft, while it is connected. */
export function PreviewTab(props: { request: () => RequestOf<"settingsPreview", "POST"> }) {
  const { hub } = useApp();
  const connection = useValue(hub.status);
  return (
    <Show
      when={connection().kind === "connected"}
      fallback={<Status>Connect to the daemon to preview settings.</Status>}
    >
      <SettingsPreviewPane request={props.request} />
    </Show>
  );
}

/** The apps among `apps` with no profile called `name`; none while the profiles are unknown. */
export function missingProfiles(
  apps: readonly ProfileApp[],
  profiles: ProfilesReply | null,
  name: string,
): ProfileApp[] {
  if (!profiles) return [];
  return apps.filter(
    (entry) => !profiles.profiles.some((profile) => profile.app === entry.name && profile.name === name),
  );
}

/** The profile the agent's apps read their configuration from, offering to create a missing one. */
function ProfileField(props: {
  apps: readonly ProfileApp[];
  name: string;
  profiles: ProfilesReply | null;
  error: string | null;
  onChange: (name: string) => void;
}) {
  const known = (app: string) => props.profiles?.profiles.filter((profile) => profile.app === app) ?? [];
  const describe = (name: string) => {
    const found = props.apps.map((entry) => ({
      entry,
      profile: known(entry.name).find((profile) => profile.name === name),
    }));
    const missing = found.filter((item) => !item.profile);
    if (missing.length === found.length) return `${name} (does not exist)`;
    if (missing.length) return `${name} (no ${missing.map((item) => item.entry.label).join(" or ")} profile)`;
    return found.every((item) => item.profile?.loggedIn) ? name : `${name} (not logged in)`;
  };
  const names = () => [
    ...new Set([
      props.profiles?.defaultName ?? "default",
      ...props.apps.flatMap((entry) => known(entry.name).map((profile) => profile.name)),
      props.name,
    ]),
  ];
  return (
    <>
      <Field
        label={`${props.apps.map((entry) => entry.label).join(" and ")} profile`}
        hint="Its settings, login, hooks and MCP servers. Manage profiles in Settings › Storage."
        error={props.error}
      >
        <Selector
          value={() => props.name}
          onChange={props.onChange}
          options={names().map((name) => ({ value: name, label: describe(name) }))}
        />
      </Field>
      <For each={missingProfiles(props.apps, props.profiles, props.name)}>
        {(entry) => <MissingProfile app={entry} name={props.name} />}
      </For>
    </>
  );
}

function SettingsPreviewPane(props: { request: () => RequestOf<"settingsPreview", "POST"> }) {
  const { hub } = useApp();
  const preview = useDaemonRequest(hub, props.request, (body) => hub.call("settingsPreview", "POST", { body }));
  return (
    <>
      <Status busy={preview.busy()} error={preview.error()} />
      <Show when={preview.value()}>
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
      <Button onClick={preview.retry} disabled={preview.busy()}>
        Refresh preview
      </Button>
    </>
  );
}
