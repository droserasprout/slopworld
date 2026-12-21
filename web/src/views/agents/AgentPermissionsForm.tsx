//! Shared permissions and worker-spawning controls for the agent and template editor.

import { For, Show, untrack } from "solid-js";
import type { SessionDraft } from "../../app/services/sessions";
import type { AgentTemplate, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { Checkbox, Field, Status, TextInput } from "../../ui/kit/Fields";
import { MultiSelect, Selector } from "../../ui/kit/Selector";

const scopes = [
  { value: "deny", label: "Deny" },
  { value: "own_workers", label: "Own workers" },
  { value: "project_agents", label: "Project agents" },
];
const flowScopes = [
  { value: "deny", label: "Deny" },
  { value: "own", label: "Flows it owns" },
  { value: "project", label: "Project flows" },
];

/** Host commands as typed: program names separated by spaces or commas, each once. */
export function parseHostCommands(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).filter(Boolean))];
}

const permissionFields = [
  { key: "followup", label: "Send follow-ups", fallback: "own_workers" },
  { key: "cancel", label: "Cancel tasks", fallback: "own_workers" },
  { key: "terminal", label: "Type in terminals", fallback: "deny" },
  { key: "lifecycle", label: "Start, stop or restart agents", fallback: "deny" },
  { key: "delete", label: "Delete agents", fallback: "deny" },
] as const;

export function AgentPermissionsForm(props: {
  draft: SessionDraft;
  patch: (update: Partial<SessionDraft>) => void;
  boards: readonly ProjectBoard[];
  boardError: string | null;
  templates: readonly AgentTemplate[];
  recipe: boolean;
}) {
  const permissions = () => props.draft.permissions;
  const workers = () => props.draft.workers;
  const setPermissions = (patch: NonNullable<SessionDraft["permissions"]>) =>
    props.patch({ permissions: { ...permissions(), ...patch } });
  const setWorkers = (patch: NonNullable<SessionDraft["workers"]>) =>
    props.patch({ workers: { ...workers(), ...patch } });
  const visible = () => permissions()?.visibleBoards ?? [];
  const ownBoard = () => permissions()?.ownProjectBoard ?? true;
  const templates = () => workers()?.templates ?? [];
  const allTemplates = () => workers()?.allTemplates ?? true;
  const boardChoices = () => {
    const options = new Map(
      props.boards.map((board) => [board.id, board.name + (board.archived ? " (archived)" : "")]),
    );
    for (const id of visible()) if (!options.has(id)) options.set(id, id);
    return [
      { label: "Agent’s project", selected: ownBoard, toggle: () => setPermissions({ ownProjectBoard: !ownBoard() }) },
      ...Array.from(options, ([id, label]) => ({
        label,
        selected: () => visible().includes(id),
        toggle: () => setPermissions({ visibleBoards: toggle(visible(), id) }),
      })),
    ];
  };
  const templateChoices = () => [
    { label: "All templates", selected: allTemplates, toggle: () => setWorkers({ allTemplates: !allTemplates() }) },
    ...props.templates.map(({ name, description }) => ({
      label: description ? `${name} · ${description}` : name,
      selected: () => allTemplates() || templates().includes(name),
      toggle: () =>
        setWorkers({
          allTemplates: false,
          templates: toggle(allTemplates() ? props.templates.map(({ name }) => name) : templates(), name),
        }),
    })),
  ];

  return (
    <>
      <Field label="Board access">
        <Selector
          value={() => permissions()?.boardAccess || "write"}
          onChange={(boardAccess) => setPermissions({ boardAccess })}
          options={["Off", "Read", "Write", "Admin"].map((label) => ({ value: label.toLowerCase(), label }))}
        />
      </Field>
      <Field label="Visible boards" error={props.boardError}>
        <MultiSelect label="Visible boards" choices={boardChoices} />
      </Field>
      <For each={permissionFields}>
        {({ key, label, fallback }) => (
          <Field label={label}>
            <Selector
              value={() => permissions()?.[key] || fallback}
              options={scopes}
              onChange={(value) => setPermissions({ [key]: value })}
            />
          </Field>
        )}
      </For>
      <Field label="Manage worktrees">
        <Selector
          value={() => (permissions()?.worktrees ? "enabled" : "deny")}
          options={[
            { value: "deny", label: "Deny" },
            { value: "enabled", label: "Project worktrees" },
          ]}
          onChange={(value) => setPermissions({ worktrees: value === "enabled" })}
        />
      </Field>
      <Field label="Land worktrees (moves the base branch)">
        <Selector
          value={() => (permissions()?.land ? "enabled" : "deny")}
          options={[
            { value: "deny", label: "Deny" },
            { value: "enabled", label: "Project worktrees" },
          ]}
          onChange={(value) => setPermissions({ land: value === "enabled" })}
        />
      </Field>
      <Status>Landing also needs Manage worktrees. Workers this agent spawns never get it.</Status>
      <Field label="Flows (write, change, start and cancel)">
        <Selector
          value={() => permissions()?.flows || "deny"}
          options={flowScopes}
          onChange={(flows) => setPermissions({ flows })}
        />
      </Field>
      <Field
        label="Host commands for flows"
        hint="Programs host.run may execute outside the sandbox, by exact name; separate them with spaces. Flows this agent writes get them only when you grant them."
      >
        <TextInput
          label="Host commands for flows"
          initial={untrack(() => (permissions()?.hostCommands ?? []).join(" "))}
          placeholder="none"
          monospace
          onInput={(text) => setPermissions({ hostCommands: parseHostCommands(text) })}
        />
      </Field>
      <Status>
        {props.recipe
          ? "New agents copy these permissions."
          : "Changes apply when saved, including to existing workers. No restart required."}
      </Status>
      <h3>Worker spawning</h3>
      <Checkbox
        label="Allow spawning workers"
        checked={() => !!workers()?.enabled}
        onChange={(enabled) => setWorkers({ enabled })}
      />
      <Status>Applies to new workers. Edit existing workers separately.</Status>
      <Field label="Available templates">
        <MultiSelect
          label="Available templates"
          choices={templateChoices}
          disabled={!workers()?.enabled}
          summary={() => (allTemplates() ? "All templates" : undefined)}
        />
      </Field>
      <Show when={!props.templates.length}>
        <Status>No templates. Create one in Library.</Status>
      </Show>
      <fieldset class="agent-fields" disabled={!workers()?.enabled}>
        <legend>Advanced</legend>
        <Checkbox
          label="Allow workers to spawn workers"
          checked={() => !!workers()?.recursive}
          onChange={(recursive) => setWorkers({ recursive })}
        />
      </fieldset>
      <Status>Workers use the stricter limits of their parent and template.</Status>
    </>
  );
}

function toggle(values: string[], value: string): string[] {
  return values.includes(value) ? values.filter((item) => item !== value) : [...values, value];
}
