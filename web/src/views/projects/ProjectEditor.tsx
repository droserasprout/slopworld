//! Project identity, mount rows, and board settings share one draft across the tab rail.

import { type Accessor, createSignal, For, Match, type Setter, Show, Switch } from "solid-js";
import { currentApp, useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { Project, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { copyName } from "../../ui/kit/copyName";
import { EditorForm } from "../../ui/kit/EditorForm";
import { Button, Checkbox, Field, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { browseDirectory } from "../../ui/kit/prompts";
import { type DaemonRequest, useDaemonRequest } from "../../ui/kit/request";
import { Selector } from "../../ui/kit/Selector";
import { useSubmission } from "../../ui/kit/submission";
import { useValue } from "../../ui/reactive";
import { briefingTextError, PROJECT_TEXT_LIMIT, textLength } from "../briefingText";
import { type CheckRow, ChecksTab } from "./ProjectChecks";
import { ProjectWorktrees } from "./ProjectWorktrees";
import {
  type DraftMount,
  draftChecks,
  draftGates,
  gatesRequest,
  isPrimaryMount,
  projectRequest,
  temporaryPath,
} from "./projectDraft";
import "./projects.css";

const tabs = [
  { key: "general", label: "General" },
  { key: "mounts", label: "Access" },
  { key: "checks", label: "Checks" },
  { key: "boards", label: "Boards" },
  { key: "worktrees", label: "Worktrees" },
  { key: "instructions", label: "Instructions" },
] as const;
type Tab = (typeof tabs)[number]["key"];
type MountRow = DraftMount & { readonly id: number };
type BoardDraft = { enabled: boolean; name: string; prefix: string };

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
  const initial = props.initial;
  const existing = props.copy ? undefined : initial;
  const primary = initial?.mounts.find((mount) => isPrimaryMount(initial, mount));
  const [tab, setTab] = createSignal<Tab>(props.tab);
  const [name, setName] = createSignal(props.name);
  const [temp, setTemp] = createSignal(initial?.temp ?? false);
  const [dir, setDir] = createSignal(initial?.dir ?? "");
  const [worktreeRoot, setWorktreeRoot] = createSignal(initial?.worktreeRoot ?? "");
  const [instructions, setInstructions] = createSignal(initial?.instructions ?? "");
  // A temporary project's directory is the daemon's to choose; it previews the path for the name.
  const preview = useDaemonRequest(
    hub,
    () => (temp() && name().trim() ? name().trim() : undefined),
    async (label) => {
      const dir = await projects.preview(label);
      if (!dir) throw new Error("Daemon preview did not include a path.");
      return { name: label, dir };
    },
    { delay: 200, retries: 2 },
  );
  const [mode, setMode] = createSignal(primary?.mode ?? "rw");
  /** The project chosen in the Mounts tab's picker; kept here so it survives a tab switch. */
  const [mountProject, setMountProject] = createSignal("");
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
  const [checks, setChecks] = createSignal<CheckRow[]>(
    draftChecks(initial).map((check) => ({ ...check, id: nextId++ })),
  );
  const [gates, setGates] = createSignal(draftGates(initial));
  const addCheck = () =>
    setChecks((rows) => [...rows, { name: "", command: "", paths: "", timeout: "1800", network: false, id: nextId++ }]);
  const catalog = useValue(projects.catalog.value);
  const save = useSubmission();
  const readBoard = useSubmission();
  const [board, setBoard] = createSignal<BoardDraft | null>(null);
  let originalBoard: ProjectBoard | undefined;

  const previewPath = () => temporaryPath(name(), preview.value() ?? { name: "", dir: "" });
  const activeDir = () => (temp() ? previewPath() : dir());
  const directoryMount = (): DraftMount | undefined => {
    const path = activeDir();
    if (!path) return undefined;
    if (primary && path === initial?.dir) return { from: primary.from, to: primary.to, mode: mode() };
    return { from: path, to: path, mode: mode() };
  };

  const loadBoard = () => {
    if (!existing?.id) return;
    void readBoard.run(
      async () => {
        // Per read, not per form: the editor outlives reconnects.
        const generation = requireConnection(hub);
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
  const editBoard = (value: Partial<BoardDraft>) => setBoard((current) => current && { ...current, ...value });

  const add = (mount: DraftMount) => setMounts((list) => [...list, { ...mount, id: nextId++ }]);
  /** Other projects whose directory can be mounted here. */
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
        requireConnection(hub);
        const body = projectRequest(
          {
            name: name(),
            dir: activeDir(),
            temp: temp(),
            worktreeRoot: worktreeRoot(),
            instructions: instructions(),
          },
          directoryMount(),
          mounts(),
          gatesRequest(checks(), gates()),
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
        if (!existing && body.name) projects.showProject(body.name);
        return body.name!;
      },
      (saved) => {
        props.close();
        props.onSaved?.(saved);
      },
    );
  };

  return (
    <EditorForm
      class="project-form"
      fieldsClass="project-fields"
      tabs={tabs}
      active={tab}
      onSelect={selectTab}
      busy={save.busy()}
      error={save.error()}
      onSubmit={submit}
      close={props.close}
    >
      <Switch>
        <Match when={tab() === "general"}>
          <GeneralTab
            name={name}
            setName={setName}
            worktreeRoot={worktreeRoot}
            setWorktreeRoot={setWorktreeRoot}
            existing={!!existing}
            temp={temp}
            setTemp={setTemp}
            dir={dir}
            setDir={setDir}
            previewPath={previewPath}
            preview={preview}
          />
        </Match>
        <Match when={tab() === "mounts"}>
          <MountsTab
            mounts={mounts}
            setMounts={setMounts}
            add={add}
            addable={addable}
            directoryMount={directoryMount}
            mode={mode}
            setMode={setMode}
            mountProject={mountProject}
            setMountProject={setMountProject}
          />
        </Match>
        <Match when={tab() === "checks"}>
          <ChecksTab checks={checks} setChecks={setChecks} add={addCheck} gates={gates} setGates={setGates} />
        </Match>
        <Match when={tab() === "boards"}>
          <Show when={existing?.id} fallback={<Status>Save the project before managing its board.</Status>}>
            <BoardTab board={board} editBoard={editBoard} read={readBoard} retry={loadBoard} />
          </Show>
        </Match>
        <Match when={tab() === "worktrees"}>
          <Show when={existing} fallback={<Status>Save the project before managing worktrees.</Status>}>
            {(project) => <ProjectWorktrees project={project()} />}
          </Show>
        </Match>
        <Match when={tab() === "instructions"}>
          <Status>Added to the briefing of every agent in this project, after the global rules.</Status>
          <Field
            label="Instructions"
            hint={`${textLength(instructions())} of ${PROJECT_TEXT_LIMIT} characters`}
            error={briefingTextError(instructions(), PROJECT_TEXT_LIMIT)}
          >
            <TextArea value={instructions()} rows={12} onInput={setInstructions} />
          </Field>
        </Match>
      </Switch>
    </EditorForm>
  );
}

function GeneralTab(props: {
  name: Accessor<string>;
  setName: (name: string) => void;
  worktreeRoot: Accessor<string>;
  setWorktreeRoot: (root: string) => void;
  /** A saved project keeps whether it is temporary. */
  existing: boolean;
  temp: Accessor<boolean>;
  setTemp: (temp: boolean) => void;
  dir: Accessor<string>;
  setDir: (dir: string) => void;
  previewPath: () => string;
  preview: DaemonRequest<unknown>;
}) {
  const { hub } = useApp();
  const { name, setName, worktreeRoot, setWorktreeRoot, temp, setTemp, dir, setDir, previewPath, preview } = props;
  return (
    <>
      <Field label="Name">
        <TextInput value={name()} onInput={setName} />
      </Field>
      <Field label="Managed worktree root (optional)">
        <TextInput monospace value={worktreeRoot()} onInput={setWorktreeRoot} />
      </Field>
      <fieldset class="project-fields" disabled={props.existing}>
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
          <output class="input mono">{previewPath() || (preview.busy() ? "Waiting for daemon preview" : "")}</output>
        </Field>
        <Status error={preview.error()} />
        <Show when={preview.error()}>
          <Button onClick={preview.retry}>Retry preview</Button>
        </Show>
      </Show>
    </>
  );
}

function MountsTab(props: {
  mounts: Accessor<readonly MountRow[]>;
  setMounts: Setter<MountRow[]>;
  add: (mount: DraftMount) => void;
  addable: () => { value: string; label: string; dir: string }[];
  /** The project directory's own row, whose access is the only part to edit. */
  directoryMount: () => DraftMount | undefined;
  mode: Accessor<string>;
  setMode: (mode: string) => void;
  mountProject: Accessor<string>;
  setMountProject: (project: string) => void;
}) {
  const { mounts, setMounts, add, addable, directoryMount, mode, setMode, mountProject, setMountProject } = props;
  return (
    <>
      <Status>
        Agents see the whole host except hidden paths. Each row hides a path, makes one read-only or writable, mounts a
        folder elsewhere, or shares a cache. Rows apply at the next start; relative paths start at the project
        directory.
      </Status>
      <div class="browse-toolbar">
        <Button onClick={() => add({ from: "", to: "", mode: "rw" })}>Add path</Button>
        <Button onClick={() => add({ from: "", to: "", mode: "hide" })}>Hide path</Button>
        <Selector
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
              <Selector options={mountModes.slice(0, 2)} value={mode} onChange={setMode} />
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
                  hidden() ? "Absolute or project-relative path to hide" : "Absolute or project-relative sandbox path"
                }
              >
                <TextInput monospace value={mount().to} onInput={(to) => update({ to })} />
              </Field>
              <Field label="Access">
                <Selector
                  options={mountModes}
                  value={() => mount().mode}
                  onChange={(mode) => update(mode === "hide" ? { mode, from: "" } : { mode })}
                />
              </Field>
              <Button onClick={() => setMounts((rows) => rows.filter(({ id }) => id !== mount().id))}>Remove</Button>
            </div>
          );
        }}
      </For>
    </>
  );
}

function BoardTab(props: {
  board: Accessor<BoardDraft | null>;
  editBoard: (value: Partial<BoardDraft>) => void;
  /** The board read, retried by `retry`. */
  read: { busy: Accessor<boolean>; error: Accessor<string | null> };
  retry: () => void;
}) {
  const { board, editBoard } = props;
  return (
    <>
      <Status busy={props.read.busy()} error={props.read.error()} />
      <Show when={props.read.error()}>
        <Button onClick={props.retry}>Retry</Button>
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
    </>
  );
}
