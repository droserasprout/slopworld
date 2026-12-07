//! Project identity, mount rows, and board settings share one draft across the tab rail.

import { createEffect, createSignal, For, Match, Show, Switch } from "solid-js";
import { currentApp, useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { Project, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { copyName } from "../../ui/kit/copyName";
import { Button, Checkbox, Field, Select, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { browseDirectory } from "../../ui/kit/prompts";
import { TabbedForm } from "../../ui/kit/Selector";
import { useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { ProjectWorktrees } from "./ProjectWorktrees";
import { type DraftMount, isPrimaryMount, projectRequest, temporaryPath } from "./projectDraft";
import "./projects.css";

const tabs = [
  { key: "general", label: "General" },
  { key: "mounts", label: "Access" },
  { key: "boards", label: "Boards" },
  { key: "worktrees", label: "Worktrees" },
] as const;
type Tab = (typeof tabs)[number]["key"];

const mountModes = [
  { value: "ro", label: "Read-only" },
  { value: "rw", label: "Read-write" },
  { value: "cache", label: "Cache" },
  { value: "hide", label: "Hidden" },
];

export function editProject(
  project?: Project,
  onSaved?: (name: string) => void,
  tab: Tab = "general",
  copy = false,
): void {
  const title = project ? (copy ? `Copy of '${project.name}'` : `Edit '${project.name}'`) : "New project";
  const taken =
    currentApp()
      .services.projects.catalog.value.get()
      ?.map(({ project }) => project.name ?? "") ?? [];
  const name = copy ? copyName(project?.name ?? "", taken, "project") : (project?.name ?? "");
  openDialog(
    title,
    (close) => <ProjectEditor initial={project} name={name} tab={tab} copy={copy} close={close} onSaved={onSaved} />,
    {
      wide: true,
      resizable: true,
    },
  );
}

function ProjectEditor(props: {
  initial?: Project;
  name: string;
  copy: boolean;
  tab: Tab;
  close: () => void;
  onSaved?: (name: string) => void;
}) {
  const {
    hub,
    services: { projects, boards },
  } = useApp();
  const generation = hub.generation;
  const initial = props.initial;
  const existing = props.copy ? undefined : initial;
  const primary = initial?.mounts.find((mount) => isPrimaryMount(initial, mount));
  const [tab, setTab] = createSignal<Tab>(props.tab);
  const [name, setName] = createSignal(props.name);
  const [temp, setTemp] = createSignal(initial?.temp ?? false);
  const [dir, setDir] = createSignal(initial?.dir ?? "");
  const [worktreeRoot, setWorktreeRoot] = createSignal(initial?.worktreeRoot ?? "");
  const [preview, setPreview] = createSignal({ name: "", dir: "", error: "", pending: false });
  const [previewRevision, retryPreview] = createSignal(0);
  const [mode, setMode] = createSignal(primary?.mode ?? "rw");
  let nextId = 0;
  const [mounts, setMounts] = createSignal(
    initial?.mounts
      .filter((mount) => mount !== primary)
      .map((mount) => ({
        from: mount.from,
        to: mount.to,
        mode: mount.mode,
        id: nextId++,
      })) ?? [],
  );
  const [mountProject, setMountProject] = createSignal("");
  const catalog = useValue(projects.catalog.value);
  const save = useSubmission();
  const readBoard = useSubmission();
  const [board, setBoard] = createSignal<{ enabled: boolean; name: string; prefix: string } | null>(null);
  let originalBoard: ProjectBoard | undefined;

  const previewPath = () => temporaryPath(name(), preview());
  const activeDir = () => (temp() ? previewPath() : dir());
  const directoryMount = (): DraftMount | undefined => {
    const path = activeDir();
    if (!path) return undefined;
    if (primary && path === initial?.dir) return { from: primary.from, to: primary.to, mode: mode() };
    return { from: path, to: path, mode: mode() };
  };

  createEffect(
    () => [name().trim(), temp(), previewRevision()] as const,
    ([label, temporary]) => {
      let active = true;
      let timer: ReturnType<typeof setTimeout> | undefined;
      setPreview({ name: label, dir: "", error: "", pending: temporary && !!label });
      if (!temporary || !label) return;
      const load = async (attempt: number) => {
        setPreview({ name: label, dir: "", error: "", pending: true });
        try {
          requireConnection(hub, generation);
          const path = await projects.preview(label);
          if (!path) throw new Error("Daemon preview did not include a path.");
          if (active) setPreview({ name: label, dir: path, error: "", pending: false });
        } catch (failure) {
          if (!active) return;
          setPreview({ name: label, dir: "", error: describeError(failure), pending: false });
          if (attempt < 3 && generation === hub.generation)
            timer = setTimeout(() => void load(attempt + 1), 1000 * attempt);
        }
      };
      timer = setTimeout(() => void load(1), 200);
      return () => {
        active = false;
        clearTimeout(timer);
      };
    },
  );

  const loadBoard = () => {
    if (!existing?.id) return;
    void readBoard.run(
      async () => {
        requireConnection(hub, generation);
        await boards.catalog.refresh();
        requireConnection(hub, generation);
        const failure = boards.catalog.error.get();
        if (failure) throw new Error(failure);
        return boards.catalog.value.get()?.boards.find(({ id }) => id === existing.id);
      },
      (current) => {
        originalBoard = current;
        setBoard({ enabled: !!current, name: current?.name ?? existing.name ?? "", prefix: current?.prefix ?? "" });
      },
    );
  };

  const selectTab = (next: Tab) => {
    setTab(next);
    if (next === "boards" && !board() && !readBoard.error()) loadBoard();
  };
  const editBoard = (value: Partial<NonNullable<ReturnType<typeof board>>>) =>
    setBoard((current) => current && { ...current, ...value });

  const add = (mount: DraftMount) => setMounts((list) => [...list, { ...mount, id: nextId++ }]);
  const addable = () =>
    (catalog() ?? []).flatMap(({ project }) =>
      project.name && project.id && project.dir && project.id !== existing?.id && project.name !== name().trim()
        ? [{ value: project.id, label: project.name, dir: project.dir }]
        : [],
    );

  const submit = (event: SubmitEvent) => {
    event.preventDefault();
    void save.run(
      async () => {
        requireConnection(hub, generation);
        const body = projectRequest(
          {
            name: name(),
            dir: activeDir(),
            temp: temp(),
            worktreeRoot: worktreeRoot(),
          },
          directoryMount(),
          mounts(),
        );
        const value = board();
        if (
          existing?.id &&
          value &&
          (value.enabled !== !!originalBoard ||
            (value.enabled && (value.name !== originalBoard?.name || value.prefix.trim() !== originalBoard?.prefix)))
        ) {
          projects.currentProjectName(existing);
          await boards.edit({
            board: existing.id,
            action: value.enabled ? "enable-board" : "disable-board",
            text: value.name,
            prefix: value.prefix.trim(),
          });
          // If the project write fails after the board write, Retry starts from the accepted board.
          originalBoard = boards.catalog.value.get()?.boards.find(({ id }) => id === existing.id);
          if (originalBoard) editBoard({ name: originalBoard.name, prefix: originalBoard.prefix });
        }
        await projects.save(existing, body);
        if (!existing && body.name) projects.includeCheckout(body.name, "main");
        return body.name!;
      },
      (saved) => {
        props.close();
        props.onSaved?.(saved);
      },
    );
  };

  return (
    <form class="project-form" aria-busy={save.busy() ? "true" : "false"} onSubmit={submit}>
      <TabbedForm
        tabs={tabs}
        active={tab}
        onSelect={selectTab}
        footer={
          <>
            <Button onClick={props.close} disabled={save.busy()}>
              Cancel
            </Button>
            <Button type="submit" kind="primary" disabled={save.busy()}>
              Save
            </Button>
          </>
        }
      >
        <fieldset class="project-fields" disabled={save.busy()}>
          <Switch>
            <Match when={tab() === "general"}>
              <Field label="Name">
                <TextInput value={name()} onInput={setName} />
              </Field>
              <Field label="Managed worktree root (optional)">
                <TextInput monospace value={worktreeRoot()} onInput={setWorktreeRoot} />
              </Field>
              <fieldset class="project-fields" disabled={!!existing}>
                <Checkbox checked={temp} label="Temporary - scratch space under /tmp" onChange={setTemp} />
              </fieldset>
              <Show
                when={temp()}
                fallback={
                  <>
                    <Field label="Directory">
                      <TextInput monospace value={dir()} onInput={setDir} />
                    </Field>
                    <Button onClick={() => browseDirectory(hub, dir(), setDir)}>Choose directory</Button>
                  </>
                }
              >
                <Field label="Directory">
                  <output class="input mono">
                    {previewPath() || (preview().pending ? "Waiting for daemon preview" : "")}
                  </output>
                </Field>
                <Status error={preview().error} />
                <Show when={preview().error}>
                  <Button onClick={() => retryPreview((value) => value + 1)}>Retry preview</Button>
                </Show>
              </Show>
            </Match>
            <Match when={tab() === "mounts"}>
              <Status>
                Agents see the whole host except hidden paths. Each row hides a path, makes one read-only or writable,
                mounts a folder elsewhere, or shares a cache. Rows apply at the next start; relative paths start at the
                project directory.
              </Status>
              <div class="browse-toolbar">
                <Button onClick={() => add({ from: "", to: "", mode: "rw" })}>Add path</Button>
                <Button onClick={() => add({ from: "", to: "", mode: "hide" })}>Hide path</Button>
                <Select
                  value={mountProject}
                  options={[{ value: "", label: "Select a project" }, ...addable()]}
                  onChange={setMountProject}
                />
                <Button
                  disabled={!addable().some(({ value }) => value === mountProject())}
                  onClick={() => {
                    const path = addable().find(({ value }) => value === mountProject())?.dir;
                    if (path) add({ from: path, to: path, mode: "rw" });
                  }}
                >
                  Add project
                </Button>
              </div>
              <Show when={directoryMount()}>
                {(mount) => (
                  <div class="mount-row">
                    <Field label="From">
                      <input class="input mono" value={mount().from} readonly />
                    </Field>
                    <Field label="To">
                      <input class="input mono" value={mount().to} readonly />
                    </Field>
                    <Field label="Access">
                      <Select options={mountModes.slice(0, 2)} value={mode} onChange={setMode} />
                    </Field>
                  </div>
                )}
              </Show>
              <For each={mounts()} keyed={(mount) => mount.id}>
                {(mount) => {
                  const update = (patch: Partial<DraftMount>) =>
                    setMounts((rows) => rows.map((row) => (row.id === mount().id ? { ...row, ...patch } : row)));
                  const hidden = () => mount().mode === "hide";
                  return (
                    <div class="mount-row">
                      <Field label="From" hint={hidden() ? "Hidden paths have no source" : "Blank means managed cache"}>
                        <Show when={!hidden()} fallback={<input class="input mono" value="" disabled />}>
                          <TextInput monospace value={mount().from} onInput={(from) => update({ from })} />
                        </Show>
                      </Field>
                      <Field
                        label={hidden() ? "Path" : "To"}
                        hint={
                          hidden()
                            ? "Absolute or project-relative path to hide"
                            : "Absolute or project-relative sandbox path"
                        }
                      >
                        <TextInput monospace value={mount().to} onInput={(to) => update({ to })} />
                      </Field>
                      <Field label="Access">
                        <Select
                          options={mountModes}
                          value={() => mount().mode}
                          onChange={(mode) => update(mode === "hide" ? { mode, from: "" } : { mode })}
                        />
                      </Field>
                      <Button onClick={() => setMounts((rows) => rows.filter(({ id }) => id !== mount().id))}>
                        Remove
                      </Button>
                    </div>
                  );
                }}
              </For>
            </Match>
            <Match when={tab() === "boards"}>
              <Show when={existing?.id} fallback={<Status>Save the project before managing its board.</Status>}>
                <Status busy={readBoard.busy()} error={readBoard.error()} />
                <Show when={readBoard.error()}>
                  <Button onClick={loadBoard}>Retry</Button>
                </Show>
                <Show when={board()}>
                  {(value) => (
                    <>
                      <Checkbox
                        label="Enable board"
                        checked={() => value().enabled}
                        onChange={(enabled) => editBoard({ enabled })}
                      />
                      <Show when={value().enabled}>
                        <Field label="Name">
                          <TextInput value={value().name} onInput={(name) => editBoard({ name })} />
                        </Field>
                        <Field label="Prefix">
                          <TextInput value={value().prefix} onInput={(prefix) => editBoard({ prefix })} />
                        </Field>
                      </Show>
                    </>
                  )}
                </Show>
              </Show>
            </Match>
            <Match when={tab() === "worktrees"}>
              <Show when={existing} fallback={<Status>Save the project before managing worktrees.</Status>}>
                {(project) => <ProjectWorktrees project={project()} />}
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
