//! Library rows without rendering: catalog entries grouped by type in
//! section order, filtered by search, type and the Library's own project filter.
//! `libraryDetails.ts` describes one row, `LibraryView.tsx` draws them and
//! `libraryActions.ts` performs the actions.

import type {
  AgentTemplate,
  CommandPreset,
  LibraryItem,
  Project,
  SandboxPreset,
  Worktree,
} from "../../protocol/gen/slopworld_pb";
import type { FilterSelection } from "../filterSelection";

export const CATEGORY = {
  templates: "Agent templates",
  prompts: "Prompts",
  shell: "Shell scripts",
  fileActions: "File actions",
  projects: "Projects",
  worktrees: "Worktrees",
  sandboxPresets: "Sandbox presets",
  appPresets: "App presets",
} as const;
export type Category = (typeof CATEGORY)[keyof typeof CATEGORY];
export const CATEGORY_ORDER: readonly Category[] = Object.values(CATEGORY);
/** Sections that list catalog objects rather than Library entries; Fold all folds them too. */
export const MAIN_CATEGORIES: readonly Category[] = [
  CATEGORY.projects,
  CATEGORY.worktrees,
  CATEGORY.sandboxPresets,
  CATEGORY.appPresets,
];

/** The project key for entries without a project. */
export const NO_PROJECT = "(no project)";

/** Manifest icon slots a row draws. */
type RowIcon = "agents" | "terminal" | "files" | "library" | "git" | "shield";

/** What a row stands for; actions resolve against this snapshot, not a later lookup. */
export type LibraryTarget =
  | { readonly kind: "item"; readonly item: LibraryItem }
  | { readonly kind: "template"; readonly template: AgentTemplate }
  | { readonly kind: "project"; readonly project: Project }
  | { readonly kind: "worktree"; readonly project: string; readonly tree: Worktree }
  | { readonly kind: "sandbox"; readonly preset: SandboxPreset }
  | { readonly kind: "app"; readonly preset: CommandPreset };

export interface LibraryRow {
  readonly key: string;
  readonly label: string;
  readonly icon: RowIcon;
  readonly target: LibraryTarget;
}

export interface LibrarySection {
  readonly key: Category;
  readonly rows: readonly LibraryRow[];
}

export interface LibraryInputs {
  readonly items: readonly LibraryItem[];
  readonly templates: readonly AgentTemplate[];
  /** Projects with their worktree lists, as the project catalog carries them. */
  readonly projects: readonly { readonly project: Project; readonly worktrees: readonly Worktree[] }[];
  readonly sandboxPresets: readonly SandboxPreset[];
  readonly appPresets: readonly CommandPreset[];
  readonly query: string;
  /** "" for all types, otherwise a category. */
  readonly kind: string;
  readonly projectFilter: FilterSelection<string>;
}

/** Shell scripts always run; prompts run with the host or an agent template. */
export function runnable(item: LibraryItem): boolean {
  return (
    item.kind === "shell" || ((item.kind ?? "prompt") === "prompt" && (!!item.host || !!item.agentTemplate?.trim()))
  );
}

function itemCategory(item: LibraryItem): Category {
  return item.kind === "shell" ? CATEGORY.shell : item.kind === "fa" ? CATEGORY.fileActions : CATEGORY.prompts;
}

const contains = (value: string | undefined, query: string) =>
  (value ?? "").toLowerCase().includes(query.toLowerCase());
const matchesAny = (query: string, ...values: (string | undefined)[]) =>
  !query || values.some((value) => contains(value, query));
const byName = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });
/** Ordinal (code unit) comparison for Library entries. */
const ordinal = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

function passesProject(filter: FilterSelection<string>, project: string | undefined): boolean {
  return filter.contains(project || NO_PROJECT);
}

/** `All`, `No projects`, the one name, or `N projects`. */
export function projectFilterLabel(filter: FilterSelection<string>): string {
  if (filter.allSelected) return "All";
  const selected = [...filter.selected];
  return selected.length === 0 ? "No projects" : selected.length === 1 ? selected[0]! : `${selected.length} projects`;
}

function treeName(tree: Worktree): string {
  return tree.id === "main" ? "main" : tree.name || tree.id;
}

function presetLabel(name: string | undefined, source: string | undefined): string {
  return (name ?? "") + (source === "override" ? "  (override)" : "");
}

export function buildSections(input: LibraryInputs): LibrarySection[] {
  const query = input.query.trim();
  const kindOn = (category: Category) => !input.kind || input.kind === category;
  const rows = new Map<Category, LibraryRow[]>();
  const add = (category: Category, row: LibraryRow) => {
    const list = rows.get(category);
    if (list) list.push(row);
    else rows.set(category, [row]);
  };

  // Global entries stay; project entries follow the Library's own filter. Search
  // matches names and content with the untrimmed query.
  const textMatch = (name: string, text: string | undefined) =>
    contains(name, input.query) || contains(text, input.query);
  for (const item of [...input.items].sort((a, b) => ordinal(a.name ?? "", b.name ?? ""))) {
    if (!item.name || (item.project && !passesProject(input.projectFilter, item.project))) continue;
    const category = itemCategory(item);
    if (!kindOn(category) || !textMatch(item.name, item.text)) continue;
    const icon: RowIcon = item.kind === "shell" ? "terminal" : item.kind === "fa" ? "files" : "library";
    add(category, { key: `item:${item.name}`, label: item.name, icon, target: { kind: "item", item } });
  }
  for (const template of [...input.templates].sort((a, b) => ordinal(a.name, b.name))) {
    if (!kindOn(CATEGORY.templates) || !textMatch(template.name, template.description)) continue;
    add(CATEGORY.templates, {
      key: `template:${template.name}`,
      label: template.name,
      icon: "agents",
      target: { kind: "template", template },
    });
  }

  // Catalog sections keep the catalog's order; their search also matches the section's name.
  const catalog = <T>(
    category: Category,
    entries: readonly T[],
    texts: (entry: T) => (string | undefined)[],
    row: (entry: T) => LibraryRow,
  ) => {
    if (!kindOn(category)) return;
    for (const entry of entries) if (matchesAny(query, category, ...texts(entry))) add(category, row(entry));
  };
  const projects = input.projects
    .filter(({ project }) => project.name && passesProject(input.projectFilter, project.name))
    .sort((a, b) => byName(a.project.name!, b.project.name!));
  catalog(
    CATEGORY.projects,
    projects.map(({ project }) => project),
    (project) => [project.name, project.dir],
    (project) => ({
      key: `action:project:${project.name}`,
      label: project.name!,
      icon: "files",
      target: { kind: "project", project },
    }),
  );
  catalog(
    CATEGORY.worktrees,
    projects.flatMap(({ project, worktrees }) =>
      [...worktrees]
        .sort((a, b) => (a.id === "main" ? 0 : 1) - (b.id === "main" ? 0 : 1) || byName(a.name, b.name))
        .map((tree) => ({ project: project.name!, tree })),
    ),
    ({ project, tree }) => [project, treeName(tree), tree.path, tree.branch],
    ({ project, tree }) => ({
      key: `action:worktree:${project}:${tree.id}`,
      label: `${project}  ·  ${treeName(tree)}`,
      icon: "git",
      target: { kind: "worktree", project, tree },
    }),
  );
  catalog(
    CATEGORY.sandboxPresets,
    userPresets(input.sandboxPresets),
    (preset) => [preset.name, preset.description],
    (preset) => ({
      key: `action:sandbox:${preset.name}`,
      label: presetLabel(preset.name, preset.source),
      icon: "shield",
      target: { kind: "sandbox", preset },
    }),
  );
  catalog(
    CATEGORY.appPresets,
    userPresets(input.appPresets),
    (preset) => [preset.name, preset.description, preset.cmd],
    (preset) => ({
      key: `action:app:${preset.name}`,
      label: presetLabel(preset.name, preset.source),
      icon: "terminal",
      target: { kind: "app", preset },
    }),
  );

  return CATEGORY_ORDER.flatMap((key) => {
    const list = rows.get(key);
    return list?.length ? [{ key, rows: list }] : [];
  });
}

/** The presets a user wrote or overrode, by name; built-in ones are reached elsewhere. */
function userPresets<T extends { readonly name?: string; readonly source?: string }>(presets: readonly T[]): T[] {
  return presets.filter(({ source }) => source !== "system").sort((a, b) => byName(a.name ?? "", b.name ?? ""));
}
