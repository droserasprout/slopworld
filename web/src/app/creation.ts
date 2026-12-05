//! Creation tree shared by the sidebar + menu and the palette's Add… command.
//! Each surface adapts entries to its own navigation.

import type { MenuItem } from "../ui/kit/overlay";
import { openHostShell } from "../views/agents/SessionDialogs";
import { openAgentFromTemplate, openSessionEditor, openTemplateEditor } from "../views/agents/SessionEditor";
import { eligibleRecipient, openAssignmentDialog, openWorkerDialog } from "../views/agents/TaskDialogs";
import { editLibraryItem, libraryKinds } from "../views/library/LibraryEditor";
import { editProject } from "../views/projects/ProjectsView";
import { openSettings } from "../views/settings/SettingsView";
import type { AppContext } from "./context";

export interface CreationEntry {
  readonly label: string;
  readonly detail?: string;
  readonly separator?: boolean;
  readonly enabled?: () => boolean;
  readonly children?: () => CreationEntry[];
  run?(): void;
}

export function creationEntries(app: AppContext): CreationEntry[] {
  const projects = () => {
    const { projects } = app.services;
    const visible = projects.projectVisibility();
    return (projects.catalog.value.get() ?? [])
      .flatMap(({ project }) =>
        project.name && visible(project.name) ? [{ name: project.name, dir: project.dir }] : [],
      )
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  };
  const sessions = () => app.services.sessions.catalog.value.get() ?? [];
  return [
    { label: "Project", run: () => editProject() },
    {
      label: "Agent",
      children: () => {
        const templates: CreationEntry[] = [...(app.services.launchCatalog.templates.value.get() ?? [])]
          .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }))
          .map((template) => ({
            label: template.name,
            detail: template.description,
            run: () => openAgentFromTemplate(template),
          }));
        if (templates.length) templates.push({ label: "", separator: true });
        return [...templates, { label: "Custom", run: () => openSessionEditor() }];
      },
    },
    {
      label: "Worker",
      children: () => {
        const list = projects();
        if (!list.length) return [{ label: "(no projects)", enabled: () => false }];
        return list.map((project) => ({
          label: project.name,
          detail: project.dir ?? "",
          run: () => openWorkerDialog(project.name),
        }));
      },
    },
    {
      label: "Task",
      enabled: () => sessions().some(eligibleRecipient),
      run: () => openAssignmentDialog(),
    },
    { label: "Library", children: libraryCreationEntries },
    { label: "Sandbox preset", run: () => openSettings(app, "sandbox", true) },
    { label: "Command preset", run: () => openSettings(app, "apps", true) },
    {
      label: "Host shell",
      children: () => [
        { label: "~", detail: "home", run: () => openHostShell(app, "") },
        ...projects().map((project) => ({
          label: project.name,
          detail: project.dir ?? "",
          run: () => openHostShell(app, project.name),
        })),
      ],
    },
  ];
}

export function libraryCreationEntries(): CreationEntry[] {
  return [
    { label: "Agent template", run: () => openTemplateEditor() },
    ...libraryKinds.map(({ label, value }) => ({
      label,
      run: () => editLibraryItem(undefined, false, undefined, value),
    })),
  ];
}

export function creationMenu(entries: readonly CreationEntry[]): MenuItem[] {
  return entries.map((entry) => ({
    label: entry.label,
    detail: entry.detail,
    separator: entry.separator,
    disabled: entry.enabled ? !entry.enabled() : false,
    children: entry.children ? () => creationMenu(entry.children!()) : undefined,
    run: entry.run,
  }));
}
