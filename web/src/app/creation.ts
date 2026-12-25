//! What can be created: the New menu, which works in one project, and the tree behind the
//! palette's Add… command and the Library. Each surface adapts entries to its own navigation.

import type { SessionView } from "../protocol/gen/slopworld_pb";
import { openPaletteAt } from "../ui/CommandPalette";
import type { IconSlot } from "../ui/kit/Icon";
import { type MenuItem, openMenuUnder } from "../ui/kit/overlay";
import { permissionLevel } from "../views/agents/agentPermissions";
import { openHostShell } from "../views/agents/SessionDialogs";
import {
  openAgentFromTemplate,
  openNewAgent,
  openSessionEditor,
  openTemplateEditor,
} from "../views/agents/SessionEditor";
import { openWorkerDialog } from "../views/agents/TaskDialogs";
import { editLibraryItem, libraryKinds } from "../views/library/LibraryEditor";
import { editProject } from "../views/projects/ProjectsView";
import { openSettings } from "../views/settings/SettingsView";
import type { Command } from "../workspace/commands";
import type { AppContext } from "./context";

export interface CreationEntry {
  readonly label: string;
  readonly detail?: string;
  readonly separator?: boolean;
  readonly icon?: IconSlot;
  /** The entry's key while the New menu is open. */
  readonly chord?: string;
  readonly enabled?: () => boolean;
  readonly children?: () => CreationEntry[];
  run?(): void;
}

const byName = (a: { name: string }, b: { name: string }) =>
  a.name.localeCompare(b.name, undefined, { sensitivity: "base" });

/** The shown projects, by name. */
function shownProjects(app: AppContext): { name: string; dir: string | undefined }[] {
  const { projects } = app.services;
  const visible = projects.projectVisibility();
  return (projects.catalog.value.get() ?? [])
    .flatMap(({ project }) => (project.name && visible(project.name) ? [{ name: project.name, dir: project.dir }] : []))
    .sort(byName);
}

const templatesByName = (app: AppContext) => [...(app.services.launchCatalog.templates.value.get() ?? [])].sort(byName);

/** The focused agent, or the parent of a focused worker. */
function focusedAgent(app: AppContext): SessionView | undefined {
  const { sessions } = app.services;
  const session = sessions.find(app.sidebar.focusedSession() ?? "");
  return session?.worker?.enabled ? sessions.find(session.worker.parent) : session;
}

/** Where New starts: the focused session's project, else the first shown one; "" is none. */
export function currentProject(app: AppContext): string {
  const names = shownProjects(app).map(({ name }) => name);
  const focused = app.services.sessions.find(app.sidebar.focusedSession() ?? "")?.project;
  return focused && names.includes(focused) ? focused : (names[0] ?? "");
}

/** New's agents in `project`: one per template, then a custom one. */
export function agentEntries(app: AppContext, project: string): CreationEntry[] {
  const templates = templatesByName(app).map(
    (template, index): CreationEntry => ({
      label: template.name,
      detail: template.description,
      icon: "agents",
      chord: index < 9 ? String(index + 1) : undefined,
      run: () => openNewAgent(project, template),
    }),
  );
  if (templates.length) templates.push({ label: "", separator: true });
  return [...templates, { label: "Custom…", icon: "edit", chord: "C", run: () => openNewAgent(project) }];
}

/** What New makes in `project`. */
export function newEntries(app: AppContext, project: string): CreationEntry[] {
  const lead = focusedAgent(app);
  // An agent that may not spawn workers would leave the dialog without a template to pick.
  const parent =
    lead && !lead.host && lead.project === project && permissionLevel(lead.launch?.permissions, "spawn") !== "deny"
      ? lead.name
      : undefined;
  return [
    { label: "Agent", icon: "agents", chord: "A", children: () => agentEntries(app, project) },
    {
      label: "Worker",
      detail: parent ? `for ${parent}` : project && `in ${project}`,
      icon: "person",
      chord: "W",
      enabled: () => !!project,
      run: () => openWorkerDialog(project, parent),
    },
    {
      label: "Host shell",
      detail: `in ${project || "~"}`,
      icon: "terminal",
      chord: "S",
      run: () => openHostShell(app, project),
    },
    { label: "Project…", icon: "projects", chord: "P", run: () => editProject() },
    { label: "", separator: true },
    { label: "Library item or preset", icon: "library", children: () => libraryAndPresets(app) },
  ];
}

function libraryAndPresets(app: AppContext): CreationEntry[] {
  return [
    ...libraryCreationEntries(),
    { label: "", separator: true },
    { label: "Sandbox preset", run: () => openSettings(app, "sandbox", true) },
    { label: "Command preset", run: () => openSettings(app, "apps", true) },
  ];
}

/** The agent list's New button, where Alt+N opens the menu. */
export const NEW_BUTTON_ID = "sidebar-new";

/** Where New can make things: the shown projects, then none. */
export function projectChoices(app: AppContext): { label: string; detail?: string; project: string }[] {
  return [
    ...shownProjects(app).map(({ name, dir }) => ({ label: name, detail: dir, project: name })),
    { label: "~", detail: "no project", project: "" },
  ];
}

/** The New menu under `anchor`; its first row moves it to another project, or to none. */
export function openNewMenu(app: AppContext, anchor: Element, project = currentProject(app)): void {
  openMenuUnder(
    anchor,
    () => [
      {
        label: `New in ${project || "~"}`,
        icon: "projects",
        chord: "Tab",
        children: () =>
          projectChoices(app).map((place) => ({
            label: place.label,
            detail: place.detail,
            checked: place.project === project,
            run: () => openNewMenu(app, anchor, place.project),
          })),
      },
      { label: "", separator: true },
      ...creationMenu(newEntries(app, project)),
    ],
    { sheet: () => "New" },
  );
}

/** New from a key or the palette: under the button, or as a palette level while it is hidden. */
function openNew(app: AppContext): void {
  const button = document.getElementById(NEW_BUTTON_ID);
  if (button) openNewMenu(app, button);
  else
    openPaletteAt(app, {
      title: `New in ${currentProject(app) || "~"}`,
      entries: () => newEntries(app, currentProject(app)),
    });
}

export const newCommand = (app: AppContext): Command => ({
  id: "workspace.new",
  title: "New…",
  label: "New…",
  category: "Create",
  keys: ["Alt+N"],
  run: () => openNew(app),
});

export function creationEntries(app: AppContext): CreationEntry[] {
  return [
    { label: "Project", run: () => editProject() },
    {
      label: "Agent",
      children: () => {
        const templates: CreationEntry[] = templatesByName(app).map((template) => ({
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
        const list = shownProjects(app);
        if (!list.length) return [{ label: "(no projects)", enabled: () => false }];
        return list.map((project) => ({
          label: project.name,
          detail: project.dir ?? "",
          run: () => openWorkerDialog(project.name),
        }));
      },
    },
    { label: "Library", children: libraryCreationEntries },
    { label: "Sandbox preset", run: () => openSettings(app, "sandbox", true) },
    { label: "Command preset", run: () => openSettings(app, "apps", true) },
    {
      label: "Host shell",
      children: () => [
        { label: "~", detail: "home", run: () => openHostShell(app, "") },
        ...shownProjects(app).map((project) => ({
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
    icon: entry.icon,
    chord: entry.chord,
    separator: entry.separator,
    disabled: entry.enabled ? !entry.enabled() : false,
    children: entry.children ? () => creationMenu(entry.children!()) : undefined,
    run: entry.run,
  }));
}
