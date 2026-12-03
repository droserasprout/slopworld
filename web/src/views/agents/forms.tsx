//! Shared controls for agent, host shell, and worker launch dialogs.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { Resource } from "../../hub/resource";
import { describeError } from "../../protocol/wire";
import { Button, Field, Select, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";

export function useResource<T>(resource: Resource<T>) {
  onSettled(() => resource.retain());
  return useValue(resource.value);
}

export function useSubmission() {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let pending = false;
  let disposed = false;
  onSettled(() => () => { disposed = true; });

  async function run<T>(work: () => Promise<T>, complete?: (result: T) => void) {
    if (pending || disposed) return;
    pending = true;
    setBusy(true);
    setError(null);
    try {
      const result = await work();
      if (!disposed) complete?.(result);
    } catch (failure) {
      if (!disposed) setError(describeError(failure));
    } finally {
      pending = false;
      if (!disposed) setBusy(false);
    }
  }

  return { busy, error, run };
}

export function FormActions(props: { close: () => void; busy: boolean; error: string | null; submit: string }) {
  return (
    <>
      <div role="status"><Status busy={props.busy} error={props.error} /></div>
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={props.busy}>Cancel</Button>
        <Button type="submit" kind="primary" disabled={props.busy}>{props.submit}</Button>
      </footer>
    </>
  );
}

export function ProjectField(props: {
  value: string | undefined;
  onChange: (project: string) => void;
  optional?: boolean;
}) {
  const { catalog } = useApp().services.projects;
  const data = useValue(catalog.value);
  const projects = () => data()?.map(({ project }) => project);
  const error = useValue(catalog.error);
  return (
    <Field label="Project" error={error()}>
      <Select value={() => props.value ?? ""} onChange={props.onChange} options={[
        { value: "", label: props.optional ? "Default directory" : "Choose a project" },
        ...(props.value && !projects()?.some((project) => project.name === props.value)
          ? [{ value: props.value, label: props.value }]
          : []),
        ...(projects() ?? []).flatMap(({ name }) => name ? [{ value: name, label: name }] : []),
      ]} />
    </Field>
  );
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
    <Field label="Worktree" error={entry()?.error}>
      <Select value={() => props.value} onChange={props.onChange} options={[
        { value: "", label: "Project checkout" },
        ...(worktrees() ?? []).filter((tree) => tree.phase === "ready" || tree.id === props.value).map((tree) => ({
          value: tree.id, label: tree.branch ? `${tree.name} · ${tree.branch}` : tree.name,
        })),
        ...(props.allowNew ? [{ value: "@new", label: "Create a worktree" }] : []),
        ...(props.value && props.value !== "@new" && !worktrees()?.some((tree) => tree.id === props.value)
          ? [{ value: props.value, label: props.value }]
          : []),
      ]} />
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
          <For each={mounts()}>{(mount) => <li>{mount.from} → {mount.to} ({mount.mode})</li>}</For>
        </ul>
      </details>
    </Show>
  );
}
