//! Shared permissions and worker-spawning controls for the agent and template editor.

import { For, Show } from "solid-js";
import type { SessionDraft } from "../../app/services/sessions";
import type { AgentTemplate, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { Checkbox, Field, Status } from "../../ui/kit/Fields";
import { Segmented } from "../../ui/kit/Segmented";
import { MultiSelect } from "../../ui/kit/Selector";
import { type PermissionKey, permissionFields, permissionLevel, withPermissions } from "./agentPermissions";

const field = (key: PermissionKey) => permissionFields.find((each) => each.key === key)!;
const agentFields = (["followup", "cancel", "terminal", "lifecycle", "delete"] as const).map(field);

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
    props.patch({ permissions: withPermissions(permissions(), patch) });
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

  const Level = (level: { field: (typeof permissionFields)[number] }) => (
    <Segmented
      label={level.field.label}
      options={level.field.options}
      value={() => permissionLevel(permissions(), level.field.key)}
      onChange={(value) => setPermissions({ [level.field.key]: value })}
    />
  );

  return (
    <>
      <Level field={field("boardAccess")} />
      <Field label="Visible boards" error={props.boardError}>
        <MultiSelect label="Visible boards" choices={boardChoices} />
      </Field>
      <For each={agentFields}>{(each) => <Level field={each} />}</For>
      <Level field={field("worktrees")} />
      <Level field={field("land")} />
      <Status>Landing also needs Manage worktrees. Workers this agent spawns never get it.</Status>
      <Level field={field("flows")} />
      <Status>
        A flow the agent changes turns Off until you approve it: runs act with full permissions in the flow’s project,
        not the agent’s.
      </Status>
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
