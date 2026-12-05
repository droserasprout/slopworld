//! Library execution and management. The sidebar's buttons and menus act through here.

import type { AppContext } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import { writeClipboard } from "../../platform/clipboard";
import type { AgentTemplate, LibraryItem, Project } from "../../protocol/gen/slopworld_pb";
import { type LibraryTarget, runnable } from "../../sidebar/library/libraryModel";
import { fail } from "../../ui/kit/failure";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { openHostShell } from "../agents/SessionDialogs";
import { openAgentFromTemplate, openTemplateEditor } from "../agents/SessionEditor";
import { openTerminal } from "../agents/sessionUi";
import { editProject } from "../projects/ProjectEditor";
import { deleteProjectDialog } from "../projects/ProjectsView";
import { presetRequest } from "../settings/PresetEditor";
import { openSettings } from "../settings/SettingsView";
import { editLibraryItem } from "./LibraryEditor";

/** Menus open at the pointer. */
let pointer = { x: 0, y: 0 };
if (typeof window !== "undefined") {
  window.addEventListener(
    "pointerdown",
    (event) => {
      pointer = { x: event.clientX, y: event.clientY };
    },
    true,
  );
}
const menuAtPointer = (items: MenuItem[]) => {
  if (items.length) openMenu(pointer.x, pointer.y, items);
};

/** The daemon's temporary project root, for the Run menu's last row. */
let temporaryRoot = "";
export function setTemporaryRoot(root: string): void {
  temporaryRoot = root;
}

function project(app: AppContext, name: string): Project | undefined {
  return app.services.projects.catalog.value.get()?.find(({ project }) => project.name === name)?.project;
}

export function runItem(app: AppContext, item: LibraryItem, where: { project?: string; temp?: boolean } = {}): void {
  const { library } = app.services;
  if (item.kind === "timer") {
    void library.runTimer(item.name!).catch((error) => fail("Run now", error));
    return;
  }
  if (!runnable(item)) return;
  if (item.link === "ask" && where.project === undefined && !where.temp) {
    menuAtPointer(whereItems(app, item));
    return;
  }
  const scratch = !!where.temp || item.link === "temp";
  const generation = app.hub.generation;
  void library
    .run(item.name!, { project: where.project ?? (scratch ? undefined : item.project || undefined), temp: scratch })
    .then((session) => app.services.sessions.waitForErrand(generation, session))
    .then((entry) => {
      requireConnection(app.hub, generation);
      openTerminal(app, entry.name);
    })
    .catch((error) => fail(`Run '${item.name}'`, error));
}

/** Every project, then a temporary one (`LibraryActions.WhereOptions`). */
export function whereItems(app: AppContext, item: LibraryItem): MenuItem[] {
  const projects = (app.services.projects.catalog.value.get() ?? []).map(({ project }) => project);
  return [
    ...projects.map(
      (each): MenuItem => ({
        label: `${each.name}  -  ${each.dir}`,
        run: () => runItem(app, item, { project: each.name }),
      }),
    ),
    { label: `A temporary project under ${temporaryRoot}`, run: () => runItem(app, item, { temp: true }) },
  ];
}

export function toggleTimer(app: AppContext, item: LibraryItem): void {
  if (!item.timer) return;
  void app.services.library
    .save({ ...item, timer: { ...item.timer, enabled: !item.timer.enabled } }, item.name)
    .catch((error) => fail(item.timer!.enabled ? "Disable" : "Enable", error));
}

export function removeItem(app: AppContext, item: LibraryItem): void {
  const name = item.name!;
  confirmDialog(
    `Remove library entry '${name}'? Anything it already started keeps running.`,
    () => {
      void app.services.library.remove(name).catch((error) => fail("Delete", error));
    },
    true,
  );
}

export function itemMenu(app: AppContext, item: LibraryItem): MenuItem[] {
  const items: MenuItem[] = [];
  if (item.kind === "timer" && item.timer) {
    items.push({ label: "Run now", run: () => runItem(app, item) });
    items.push({ label: item.timer.enabled ? "Disable" : "Enable", run: () => toggleTimer(app, item) });
  }
  // Prompts without execution settings are reusable text.
  if (runnable(item)) items.push({ label: "Run", run: () => runItem(app, item) });
  if (runnable(item) && item.link === "ask")
    items.push({ label: "Choose a project", children: () => whereItems(app, item) });
  items.push({ label: "Edit", run: () => editLibraryItem(item) });
  items.push({ label: "Duplicate", run: () => editLibraryItem(item, true) });
  if (!item.builtin) items.push({ label: "Delete", run: () => removeItem(app, item) });
  return items;
}

export function removeTemplate(app: AppContext, template: AgentTemplate): void {
  confirmDialog(
    `Remove template '${template.name}'? Existing agents keep their snapshots.`,
    () => {
      void app.services.launchCatalog.removeTemplate(template).catch((error) => fail("Delete", error));
    },
    true,
  );
}

export function templateMenu(app: AppContext, template: AgentTemplate): MenuItem[] {
  return [
    { label: "Create agent", run: () => openAgentFromTemplate(template) },
    { label: "Edit", run: () => openTemplateEditor(template) },
    { label: "Duplicate", run: () => openTemplateEditor(template, true) },
    { label: "Delete", run: () => removeTemplate(app, template) },
  ];
}

export function projectMenu(app: AppContext, value: Project): MenuItem[] {
  return [
    { label: "Edit", run: () => editProject(value) },
    { label: "Duplicate", run: () => editProject(value, undefined, "general", true) },
    { label: "Manage worktrees", run: () => editProject(value, undefined, "worktrees") },
    { label: "Terminal (host)", run: () => openHostShell(app, value.name!) },
    { label: "Delete", run: () => deleteProjectDialog(value) },
  ];
}

function worktreeShell(app: AppContext, projectName: string, tree: string): void {
  void app.services.sessions
    .shell(projectName, tree)
    .then((session) => openTerminal(app, session.name))
    .catch((error) => fail("Could not open a host shell", error));
}

function projectWorktrees(app: AppContext, name: string): void {
  const value = project(app, name);
  if (value) editProject(value, undefined, "worktrees");
}

export function worktreeMenu(
  app: AppContext,
  projectName: string,
  tree: { id: string; name: string; attachments: readonly string[] },
): MenuItem[] {
  const items: MenuItem[] = [
    { label: "Terminal", run: () => worktreeShell(app, projectName, tree.id) },
    { label: "Project", run: () => projectWorktrees(app, projectName) },
  ];
  if (tree.id !== "main") {
    items.push({
      label: "Remove",
      // The daemon refuses to remove an attached worktree; the click does nothing.
      disabled: tree.attachments.length > 0,
      tip: tree.attachments.length ? `Attached: ${tree.attachments.join(", ")}` : undefined,
      run: () =>
        confirmDialog(
          `Remove worktree '${tree.name}'? This removes managed files. It unregisters unmanaged files without deleting them.`,
          () => void app.services.projects.removeWorktree(projectName, tree.id).catch((error) => fail("Remove", error)),
          true,
        ),
    });
  }
  return items;
}

function editPreset(app: AppContext, kind: "sandbox_presets" | "app_presets", name: string): void {
  presetRequest.set({ kind, name });
  openSettings(app, kind === "sandbox_presets" ? "sandbox" : "apps");
}

function removePreset(
  app: AppContext,
  kind: "sandbox_presets" | "app_presets",
  name: string,
  source: string | undefined,
): void {
  const message =
    source === "override" ? "Reset this user override and return to the system preset?" : "Remove this user preset?";
  confirmDialog(
    message,
    () => {
      const {
        hub,
        services: {
          launchCatalog: { presets },
        },
      } = app;
      void hub
        .call("preset", "DELETE", { params: { kind, name } })
        .then(() => presets.refresh())
        .catch((error) => fail(source === "override" ? "Reset" : "Remove", error));
    },
    true,
  );
}

/** The row's ⋯ / right-click menu; presets have none. */
export function rowMenu(app: AppContext, target: LibraryTarget): MenuItem[] {
  switch (target.kind) {
    case "item":
      return itemMenu(app, target.item);
    case "template":
      return templateMenu(app, target.template);
    case "project":
      return projectMenu(app, target.project);
    case "worktree":
      return worktreeMenu(app, target.project, target.tree);
    default:
      return [];
  }
}

/** The details pane's primary button (`LibraryRowTarget.DetailsActions`). */
export function primaryAction(app: AppContext, target: LibraryTarget): void {
  switch (target.kind) {
    case "item":
      if (target.item.kind === "timer" || runnable(target.item)) runItem(app, target.item);
      else editLibraryItem(target.item);
      return;
    case "template":
      openAgentFromTemplate(target.template);
      return;
    case "project":
      editProject(target.project);
      return;
    case "worktree":
      worktreeShell(app, target.project, target.tree.id);
      return;
    case "sandbox":
      editPreset(app, "sandbox_presets", target.preset.name ?? "");
      return;
    case "app":
      editPreset(app, "app_presets", target.preset.name ?? "");
      return;
  }
}

export function secondaryAction(app: AppContext, target: LibraryTarget): void {
  switch (target.kind) {
    case "item":
      if (target.item.kind === "timer" || runnable(target.item)) editLibraryItem(target.item);
      else if ((target.item.kind ?? "prompt") === "prompt") {
        void writeClipboard(app.hub.transport.kind, "clipboard", target.item.text ?? "").catch((error) =>
          fail("Copy text", error),
        );
      }
      return;
    case "template":
      openTemplateEditor(target.template);
      return;
    case "project":
      editProject(target.project, undefined, "worktrees");
      return;
    case "worktree":
      projectWorktrees(app, target.project);
      return;
    case "sandbox":
      removePreset(app, "sandbox_presets", target.preset.name ?? "", target.preset.source);
      return;
    case "app":
      removePreset(app, "app_presets", target.preset.name ?? "", target.preset.source);
      return;
  }
}

export function openRowMenu(app: AppContext, target: LibraryTarget, at?: { x: number; y: number }): void {
  const items = rowMenu(app, target);
  if (!items.length) return;
  if (at) openMenu(at.x, at.y, items);
  else menuAtPointer(items);
}
