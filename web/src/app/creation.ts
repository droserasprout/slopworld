//! Creation tree shared by the sidebar + menu and the palette's Add… command
//! (mod `CreationActions`). Each surface adapts entries to its own navigation.

import { openShellDialog, openHostShell } from "../views/agents/SessionDialogs";
import { openSessionEditor } from "../views/agents/SessionEditor";
import { openAssignmentDialog, openWorkerDialog } from "../views/agents/TaskDialogs";
import { editLibraryItem } from "../views/library/LibraryEditor";
import { editProject } from "../views/projects/ProjectsView";
import type { MenuItem } from "../ui/kit/overlay";
import type { AppContext } from "./context";

export interface CreationEntry {
  readonly label: string;
  readonly detail?: string;
  readonly enabled?: () => boolean;
  readonly children?: () => CreationEntry[];
  run?(): void;
}

export function creationEntries(app: AppContext): CreationEntry[] {
  const projects = () => (app.services.projects.catalog.value.get() ?? [])
    .map(({ project }) => project)
    .filter((project) => project.name)
    .sort((a, b) => a.name!.localeCompare(b.name!, undefined, { sensitivity: "base" }));
  const sessions = () => app.services.sessions.catalog.value.get() ?? [];
  return [
    { label: "Project", run: () => editProject() },
    { label: "Agent", run: () => openSessionEditor() },
    {
      label: "Worker",
      children: () => {
        const list = projects();
        if (!list.length) return [{ label: "(no projects)", enabled: () => false }];
        return list.map((project) => ({
          label: project.name!, detail: project.dir ?? "", run: () => openWorkerDialog(project.name!),
        }));
      },
    },
    {
      label: "Task",
      enabled: () => sessions().some((s) => !s.host && !s.ephemeral && !!s.runtime?.alive),
      run: () => openAssignmentDialog(),
    },
    { label: "Library item", run: () => editLibraryItem() },
    {
      label: "Host shell",
      children: () => [
        { label: "~", detail: "home", run: () => openHostShell(app, "") },
        ...projects().map((project) => ({
          label: project.name!, detail: project.dir ?? "", run: () => openHostShell(app, project.name!),
        })),
        { label: "In a worktree…", run: () => openShellDialog() },
      ],
    },
  ];
}

export function creationMenu(entries: readonly CreationEntry[]): MenuItem[] {
  return entries.map((entry) => ({
    label: entry.label,
    detail: entry.detail,
    disabled: entry.enabled ? !entry.enabled() : false,
    children: entry.children ? () => creationMenu(entry.children!()) : undefined,
    run: entry.run,
  }));
}
