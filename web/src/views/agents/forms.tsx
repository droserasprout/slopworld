//! Shared controls for agent, host shell, and worker launch dialogs.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { Resource } from "../../hub/resource";
import type { Worktree } from "../../protocol/gen/slopworld_pb";
import { Field } from "../../ui/kit/Fields";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";

export function useResource<T>(resource: Resource<T>) {
  onSettled(() => resource.retain());
  return useValue(resource.value);
}

export function ProjectField(props: {
  value: string | undefined;
  onChange: (project: string) => void;
  optional?: boolean;
  onCreate?: () => void;
  label?: string;
}) {
  const { catalog } = useApp().services.projects;
  const data = useValue(catalog.value);
  const projects = () => data()?.map(({ project }) => project);
  const error = useValue(catalog.error);
  return (
    <Field label={props.label ?? "Project"} error={error()}>
      <Selector
        value={() => props.value ?? ""}
        onChange={(name) => {
          if (name === "@new") props.onCreate?.();
          else props.onChange(name);
        }}
        options={[
          { value: "", label: props.optional ? (props.label ? "None" : "Default directory") : "Choose a project" },
          ...(props.value && !projects()?.some((project) => project.name === props.value)
            ? [{ value: props.value, label: props.value }]
            : []),
          ...(projects() ?? []).flatMap(({ name }) => (name ? [{ value: name, label: name }] : [])),
          ...(props.onCreate ? [{ value: "@new", label: "Create new project" }] : []),
        ]}
      />
    </Field>
  );
}

/** New worktrees start from a commit: the main checkout must be a repository with one. */
export function canCreateWorktree(worktrees: readonly Pick<Worktree, "id" | "head">[]): boolean {
  return worktrees.some(({ id, head }) => id === "main" && !!head);
}

export function WorktreeField(props: {
  project: string;
  value: string;
  onChange: (worktree: string) => void;
  allowNew?: boolean;
}) {
  const entries = useValue(useApp().services.projects.catalog.value);
  const entry = () => entries()?.find(({ project }) => project.name === props.project);
  const worktrees = () => entry()?.worktrees.filter(({ id }) => id !== "main");
  return (
    <Field label="Worktree">
      <Selector
        value={() => props.value}
        onChange={props.onChange}
        options={[
          { value: "", label: "Main checkout" },
          ...(worktrees() ?? [])
            .filter((tree) => tree.phase === "ready" || tree.id === props.value)
            .map((tree) => ({
              value: tree.id,
              label: tree.branch && tree.branch !== tree.name ? `${tree.name} · ${tree.branch}` : tree.name,
            })),
          ...(props.allowNew
            ? [
                canCreateWorktree(entry()?.worktrees ?? [])
                  ? { value: "@new", label: "Create a worktree" }
                  : {
                      value: "@new",
                      label: "Create a worktree",
                      disabled: true,
                      tip: "This project has no Git commit to start a worktree from.",
                    },
              ]
            : []),
          ...(props.value && props.value !== "@new" && !worktrees()?.some((tree) => tree.id === props.value)
            ? [{ value: props.value, label: props.value }]
            : []),
        ]}
      />
    </Field>
  );
}

export function ProjectMounts(props: { project: string }) {
  const projects = useValue(useApp().services.projects.catalog.value);
  const mounts = () => projects()?.find(({ project }) => project.name === props.project)?.project.mounts ?? [];
  return (
    <Show when={mounts().length > 0}>
      <details class="agent-mounts">
        <summary>Project mounts ({mounts().length})</summary>
        <ul>
          <For each={mounts()}>
            {(mount) => (
              <li>
                {mount.from} → {mount.to} ({mount.mode})
              </li>
            )}
          </For>
        </ul>
      </details>
    </Show>
  );
}
