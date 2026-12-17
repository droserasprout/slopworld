//! Worktree actions operate on the saved project and recheck the checkout before mutation.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { Project, Worktree } from "../../protocol/gen/slopworld_pb";
import { Button, Field, Status } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { confirmSubmission } from "../../ui/kit/prompts";
import { FormActions, useSubmission } from "../../ui/kit/submission";
import { type Column, Table } from "../../ui/kit/Table";
import { useValue } from "../../ui/reactive";
import { openTerminal } from "../agents/sessionUi";
import { openLandDialog } from "./LandDialog";

export function ProjectWorktrees(props: { project: Project }) {
  const app = useApp();
  const { projects, sessions } = app.services;
  const catalog = useValue(projects.catalog.value);
  const loading = useValue(projects.catalog.loading);
  const catalogError = useValue(projects.catalog.error);
  const entry = () => catalog()?.find(({ project }) => project.id === props.project.id);
  const rows = () => entry()?.worktrees ?? [];
  const submit = useSubmission();
  const disabled = () => loading() || submit.busy();
  const projectName = () => projects.currentProjectName(props.project);

  const edit = (mode: WorktreeMode, tree?: Worktree) => {
    const title =
      mode === "create" ? "Create worktree" : mode === "register" ? "Add existing worktree" : "Rename worktree";
    openDialog(title, (close) => <WorktreeEditor mode={mode} tree={tree} close={close} project={props.project} />, {
      resizable: true,
    });
  };

  const remove = (tree: Worktree) => {
    const title = tree.managed ? "Remove worktree" : "Unregister worktree";
    const message = tree.managed
      ? `Remove the checkout at ${tree.path}?`
      : `Unregister ${tree.path} and keep its files?`;
    confirmSubmission(title, message, async () => {
      const name = projectName();
      const current = rows().find(({ id }) => id === tree.id);
      if (!current || current.id === "main" || current.attachments.length || current.path !== tree.path) {
        throw new Error("The checkout changed. Refresh the worktree list.");
      }
      await projects.removeWorktree(name, tree.id);
    });
  };

  const columns: Column<Worktree>[] = [
    {
      label: "Checkout",
      cell: (tree) => (
        <div class="worktree-info" title={tree.head}>
          <strong>{tree.id === "main" ? "Main" : tree.name}</strong>
          <span class="browse-secondary">
            {tree.branch || "detached"} {tree.phase !== "ready" ? `(${tree.phase})` : ""}
          </span>
          <div class="browse-secondary">{tree.path}</div>
          <Status error={tree.error} />
          <Show when={tree.attachments.length}>
            <div class="browse-secondary">Attached: {tree.attachments.join(", ")}</div>
          </Show>
        </div>
      ),
    },
    {
      label: "Actions",
      width: 320,
      cell: (tree) => (
        <div class="browse-toolbar">
          <Button
            disabled={disabled() || tree.phase !== "ready"}
            onClick={() => {
              void submit.run(
                () => sessions.shell(projectName(), tree.id === "main" ? "" : tree.id),
                (session) => openTerminal(app, session.name),
              );
            }}
          >
            Terminal
          </Button>
          <Show when={tree.id !== "main"}>
            <Button
              disabled={disabled() || tree.phase !== "ready"}
              title="Fast-forward the main checkout's branch to this worktree, then remove it"
              onClick={() => openLandDialog(app, { project: projectName(), id: tree.id, label: tree.name })}
            >
              Land…
            </Button>
            <Show when={tree.managed}>
              <Button
                disabled={disabled() || !!tree.attachments.length || tree.phase !== "ready"}
                onClick={() => edit("rename", tree)}
              >
                Rename
              </Button>
            </Show>
            <Button
              disabled={disabled() || !!tree.attachments.length}
              title={
                tree.attachments.length
                  ? "Detach agents and terminals before removing."
                  : tree.managed
                    ? "Remove this worktree"
                    : "Unregister this worktree (keep files)"
              }
              onClick={() => remove(tree)}
            >
              {tree.managed ? "Remove" : "Unregister"}
            </Button>
          </Show>
        </div>
      ),
    },
  ];

  return (
    <div class="project-fields">
      <div class="browse-toolbar">
        <Button disabled={disabled()} onClick={() => edit("register")}>
          Add
        </Button>
        <Button kind="primary" disabled={disabled()} onClick={() => edit("create")}>
          Create
        </Button>
        <Button disabled={disabled()} onClick={() => void projects.catalog.refresh()}>
          Refresh
        </Button>
      </div>
      <Status busy={disabled()} error={submit.error() ?? entry()?.error ?? catalogError()} />
      <Table rows={rows()} columns={columns} empty="No worktrees available." />
    </div>
  );
}

type WorktreeMode = "create" | "register" | "rename";

function WorktreeEditor(props: { project: Project; mode: WorktreeMode; tree?: Worktree; close: () => void }) {
  const {
    hub,
    services: { projects },
  } = useApp();
  const submit = useSubmission();
  const action = props.mode === "rename" ? "Rename" : props.mode === "register" ? "Add" : "Create";
  return (
    <form
      class="project-form"
      aria-busy={submit.busy() ? "true" : "false"}
      onSubmit={(event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        void submit.run(async () => {
          // Per submit: the checks below read the current connection's catalog.
          requireConnection(hub);
          const project = projects.currentProjectName(props.project);
          const name = String(data.get("name") ?? "").trim() || undefined;
          const base = props.mode === "create" ? String(data.get("base") ?? "").trim() : undefined;
          const path = props.mode === "register" ? String(data.get("path") ?? "").trim() : undefined;
          if (props.mode === "rename" && !name) throw new Error("Choose a worktree name.");
          if (props.mode === "register" && !path) throw new Error("Choose an existing worktree path.");
          if (props.tree) {
            const current = projects.catalog.value
              .get()
              ?.find(({ project }) => project.id === props.project.id)
              ?.worktrees.find(({ id }) => id === props.tree?.id);
            if (
              !current?.managed ||
              current.phase !== "ready" ||
              current.attachments.length ||
              current.path !== props.tree.path
            ) {
              throw new Error("The checkout changed. Refresh the worktree list.");
            }
          }
          await projects.saveWorktree({ project, name, base, path }, props.tree?.id);
        }, props.close);
      }}
    >
      <fieldset class="project-fields" disabled={submit.busy()}>
        <Field label={props.mode === "rename" ? "Name" : "Name (optional)"}>
          <input class="input" name="name" value={props.tree?.name ?? ""} />
        </Field>
        <Show when={props.mode === "create"}>
          <Field label="Base revision" hint="Git creates this worktree from committed files.">
            <input class="input mono" name="base" value="HEAD" />
          </Field>
        </Show>
        <Show when={props.mode === "register"}>
          <Field label="Existing worktree path">
            <input class="input mono" name="path" />
          </Field>
        </Show>
      </fieldset>
      <FormActions close={props.close} busy={submit.busy()} error={submit.error()} submit={action} />
    </form>
  );
}
