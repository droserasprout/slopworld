//! Project catalog and editors for project settings, mounts, and checkouts.

import { createEffect, createSignal, For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { currentApp, useApp } from "../../app/context";
import type { Mount, Project, Worktree } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, EmptyState, Field, Select, Status } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition } from "../registry";
import "./projects.css";

type DraftMount = Pick<Mount, "from" | "to" | "mode">;

export const projectsView: ViewDefinition = {
  id: "projects",
  icon: "▤",
  title: () => "Projects",
  component: ProjectsView,
};

function ProjectsView() {
  const { services: { projects } } = useApp();
  const catalog = useValue(projects.catalog.value);
  const loading = useValue(projects.catalog.loading);
  const error = useValue(projects.catalog.error);

  return (
    <section class="project-view">
      <header class="browse-toolbar">
        <h1>Projects</h1>
        <Button onClick={() => void projects.catalog.refresh()}>Refresh</Button>
        <Button kind="primary" onClick={() => editProject()}>New project</Button>
      </header>
      <Status busy={loading()} error={error()} />
      <Show when={catalog()?.length === 0}><EmptyState>Add a project to browse its files and worktrees.</EmptyState></Show>
      <For each={catalog()} keyed={(entry) => entry.project.id || entry.project.name}>
        {(entry) => (
          <article class="project-card">
            <header class="browse-toolbar">
              <h2>{entry().project.name}</h2>
              <Button onClick={() => editProject(entry().project)}>Edit</Button>
              <Button onClick={() => deleteProjectDialog(entry().project)}>Delete</Button>
            </header>
            <div class="browse-secondary">{entry().project.expandedDir || entry().project.dir}</div>
            <h3>Worktrees</h3>
            <Status error={entry().error} />
            <For each={entry().worktrees} keyed={(tree) => tree.id}>
              {(tree) => (
                <div class="worktree-row browse-toolbar">
                  <div class="worktree-info">
                    <strong>{tree().id === "main" ? "Main" : tree().name}</strong>
                    <span class="browse-secondary">{tree().branch || tree().head?.slice(0, 12)} {tree().phase !== "ready" ? tree().phase : ""}</span>
                    <div class="browse-secondary">{tree().path}</div>
                    <Show when={tree().error}><Status error={tree().error} /></Show>
                    <Show when={tree().attachments.length}><div class="browse-secondary">Attached sessions: {tree().attachments.join(", ")}</div></Show>
                  </div>
                  <Show when={tree().id !== "main"}>
                    <Show when={tree().managed}>
                      <Button disabled={!!tree().attachments.length || tree().phase !== "ready"}
                        onClick={() => editWorktree(entry().project.name!, "rename", tree())}>Rename</Button>
                    </Show>
                    <Button disabled={!!tree().attachments.length} onClick={() => {
                      const item = tree();
                      const project = entry().project.name!;
                      removeDialog(item.managed ? "Remove worktree" : "Unregister worktree",
                        item.managed ? `Remove the checkout at ${item.path}?` : `Unregister ${item.path} and keep its files?`,
                        () => projects.removeWorktree(project, item.id));
                    }}>{tree().managed ? "Remove" : "Unregister"}</Button>
                  </Show>
                </div>
              )}
            </For>
            <div class="browse-toolbar">
              <Button onClick={() => editWorktree(entry().project.name!, "create")}>Create worktree</Button>
              <Button onClick={() => editWorktree(entry().project.name!, "register")}>Register existing</Button>
            </div>
          </article>
        )}
      </For>
    </section>
  );
}

export function editProject(project?: Project): void {
  openDialog(project ? `Edit ${project.name}` : "New project",
    (close) => <ProjectEditor project={project} close={close} />, { wide: true });
}

export function deleteProjectDialog(project: Project): void {
  const { services: { projects } } = currentApp();
  removeDialog("Delete project", `Delete the project settings for ${project.name}?`, () => projects.remove(project));
}

function removeDialog(title: string, message: string, run: () => Promise<void>): void {
  openDialog(title, (close) => <MutationForm close={close} label={title} run={run} danger>
    <p>{message}</p>
  </MutationForm>);
}

function ProjectEditor(props: { project?: Project; close: () => void }) {
  const { services: { projects } } = useApp();
  const initial = props.project;
  const isPrimary = (mount: DraftMount) => mount.from === initial?.dir && mount.to === initial?.dir;
  const [name, setName] = createSignal(initial?.name ?? "");
  const [temp, setTemp] = createSignal(initial?.temp ?? false);
  const [preview, setPreview] = createSignal({ name: initial?.name ?? "", dir: initial?.expandedDir ?? "", error: "" });
  const [previewRevision, retryPreview] = createSignal(0);
  const [mode, setMode] = createSignal(initial?.mounts.find(isPrimary)?.mode ?? "rw");
  let nextId = 0;
  const [mounts, setMounts] = createSignal(initial?.mounts.filter((mount) => !isPrimary(mount)).map((mount) => ({
    ...mount, id: nextId++,
  })) ?? []);

  createEffect(
    () => [name(), temp(), previewRevision()] as const,
    ([name, temp]) => {
      let current = true;
      setPreview({ name, dir: "", error: "" });
      if (!temp || !name.trim()) return;
      const timer = setTimeout(() => {
        void projects.preview(name.trim()).then((dir) => {
          if (current) setPreview({ name, dir, error: "" });
        }, (error: unknown) => {
          if (current) setPreview({ name, dir: "", error: describeError(error) });
        });
      }, 200);
      return () => { current = false; clearTimeout(timer); };
    },
  );

  function add(mount: DraftMount): void {
    setMounts((list) => [...list, { $typeName: "slopworld.Mount", ...mount, id: nextId++ }]);
  }

  const catalog = useValue(projects.catalog.value);
  const [mountProject, setMountProject] = createSignal("");
  return (
    <MutationForm close={props.close} label="Save project" run={async (form) => {
      const label = name().trim();
      const dir = temp() ? preview().dir : String(form.get("dir") ?? "");
      if (!label) throw new Error("Enter a project name.");
      if (!dir || (temp() && preview().name.trim() !== label)) throw new Error(temp() ? "Wait for the daemon to resolve the temporary directory." : "Enter a directory.");
      const bodyMounts: DraftMount[] = mounts().map(({ from, to, mode }) => ({ from, to, mode }));
      if (mode() === "ro") bodyMounts.unshift({ from: dir, to: dir, mode: "ro" });
      await projects.save(initial, {
        name: label, dir, temp: temp(), mounts: bodyMounts,
        worktreeRoot: String(form.get("worktreeRoot") ?? ""),
      });
    }}>
      <Field label="Project name"><input class="input" value={initial?.name ?? ""} onInput={(e) => setName(e.currentTarget.value)} required /></Field>
      <Show when={!initial}>
        <Checkbox checked={temp} label="Temporary directory" onChange={setTemp} />
      </Show>
      <Show when={temp()} fallback={
        <Field label="Directory"><input class="input mono" name="dir" value={initial?.dir ?? ""} required /></Field>
      }>
        <Field label="Temporary directory"><output class="browse-secondary">{preview().dir}</output></Field>
        <Show when={preview().error}>
          <Status error={preview().error} /><Button onClick={() => retryPreview((value) => value + 1)}>Retry preview</Button>
        </Show>
      </Show>
      <Field label="Worktree root" hint="Optional directory for daemon-managed worktrees">
        <input class="input mono" name="worktreeRoot" value={initial?.worktreeRoot ?? ""} />
      </Field>
      <Field label="Project directory access">
        <Select options={mountModes.slice(0, 2)} value={mode} onChange={setMode} />
      </Field>
      <fieldset class="project-mounts">
        <legend>Additional mounts</legend>
        <For each={mounts()} keyed={(mount) => mount.id}>
          {(mount) => {
            const update = (patch: Partial<DraftMount>) => {
              const id = mount().id;
              setMounts((list) => list.map((row) => row.id === id ? { ...row, ...patch } : row));
            };
            return (
              <div class="mount-row">
                <Field label="From">
                  <input class="input mono" value={mount().from} onInput={(e) => update({ from: e.currentTarget.value })} />
                </Field>
                <Field label="To">
                  <input class="input mono" value={mount().to} onInput={(e) => update({ to: e.currentTarget.value })} required />
                </Field>
                <Field label="Access"><Select options={mountModes} value={() => mount().mode} onChange={(mode) => update({ mode })} /></Field>
                <Button onClick={() => setMounts((list) => list.filter((row) => row.id !== mount().id))}>Remove</Button>
              </div>
            );
          }}
        </For>
        <div class="browse-toolbar">
          <Button onClick={() => add({ from: "", to: "", mode: "rw" })}>Add path</Button>
          <select class="input" aria-label="Project directory to mount" onChange={(e) => setMountProject(e.currentTarget.value)}>
            <option value="">Select a project</option>
            <For each={catalog()?.filter(({ project }) => project.id !== initial?.id && !!project.dir)}>
              {({ project }) => <option value={project.id} selected={project.id === mountProject()}>{project.name}</option>}
            </For>
          </select>
          <Button disabled={!mountProject()} onClick={() => {
            const path = projects.catalog.value.get()?.find(({ project }) => project.id === mountProject())?.project.dir;
            if (path) add({ from: path, to: path, mode: "rw" });
          }}>Add project</Button>
        </div>
      </fieldset>
    </MutationForm>
  );
}

const mountModes = [
  { value: "ro", label: "Read-only" },
  { value: "rw", label: "Read-write" },
  { value: "cache", label: "Cache" },
];

function editWorktree(project: string, mode: "create" | "register" | "rename", tree?: Worktree): void {
  const title = mode === "create" ? "Create worktree" : mode === "register" ? "Register worktree" : "Rename worktree";
  openDialog(title, (close) => <WorktreeEditor {...{ project, mode, tree, title, close }} />);
}

function WorktreeEditor(props: {
  project: string; mode: "create" | "register" | "rename"; tree?: Worktree; title: string; close: () => void;
}) {
  const { services: { projects } } = useApp();
  return (
    <MutationForm close={props.close} label={props.title} run={async (form) => {
      const name = String(form.get("name") ?? "").trim() || undefined;
      const base = form.has("base") ? String(form.get("base")).trim() : undefined;
      const path = form.has("path") ? String(form.get("path")) : undefined;
      await projects.saveWorktree({ project: props.project, name, base, path }, props.tree?.id);
    }}>
      <Field label={props.mode === "rename" ? "Name" : "Name (optional)"}>
        <input class="input" name="name" value={props.tree?.name ?? ""} required={props.mode === "rename"} />
      </Field>
      <Show when={props.mode === "create"}>
        <Field label="Base revision"><input class="input mono" name="base" value="HEAD" /></Field>
      </Show>
      <Show when={props.mode === "register"}>
        <Field label="Existing checkout path"><input class="input mono" name="path" required /></Field>
      </Show>
    </MutationForm>
  );
}

function MutationForm(props: {
  label: string; close: () => void; run: (data: FormData) => Promise<void>; danger?: boolean; children: JSX.Element;
}) {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  let running = false;
  return (
    <form class="project-form" onSubmit={async (event) => {
      event.preventDefault();
      if (running) return;
      running = true;
      setBusy(true);
      setError("");
      try {
        await props.run(new FormData(event.currentTarget));
        props.close();
      } catch (error) {
        setError(describeError(error));
      } finally {
        running = false;
        setBusy(false);
      }
    }}>
      {props.children}
      <Status busy={busy()} error={error()} />
      <footer class="dialog-actions">
        <Button onClick={props.close}>Cancel</Button>
        <Button type="submit" kind={props.danger ? "danger" : "primary"} disabled={busy()}>{props.label}</Button>
      </footer>
    </form>
  );
}
