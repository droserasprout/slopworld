//! Library rows without rendering: catalog entries grouped by type in
//! section order, filtered by search, type and the Library's own project filter,
//! with each row's detail lines and button labels. `LibraryTab.tsx` draws them and
//! `libraryActions.ts` performs the actions.

import type {
  AgentTemplate,
  CommandPreset,
  LibraryItem,
  Mount,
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
  timers: "Timers",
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

/** The project key for entries without a project (`Sidebar.NoProject`). */
export const NO_PROJECT = "(no project)";

/** Manifest icon slots a row draws. */
export type RowIcon = "agents" | "terminal" | "files" | "library" | "git" | "shield";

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

/** Shell scripts always run; prompts run with the host or an agent template (`LibraryItemInfo.Runnable`). */
export function runnable(item: LibraryItem): boolean {
  return (
    item.kind === "shell" || ((item.kind ?? "prompt") === "prompt" && (!!item.host || !!item.agentTemplate?.trim()))
  );
}

export function itemCategory(item: LibraryItem): Category {
  return item.kind === "shell"
    ? CATEGORY.shell
    : item.kind === "timer"
      ? CATEGORY.timers
      : item.kind === "fa"
        ? CATEGORY.fileActions
        : CATEGORY.prompts;
}

const contains = (value: string | undefined, query: string) =>
  (value ?? "").toLowerCase().includes(query.toLowerCase());
const matchesAny = (query: string, ...values: (string | undefined)[]) =>
  !query || values.some((value) => contains(value, query));
const byName = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });
/** Ordinal (code unit) comparison for Library entries. */
const ordinal = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

export function passesProject(filter: FilterSelection<string>, project: string | undefined): boolean {
  return filter.contains(project || NO_PROJECT);
}

/** `All`, `No projects`, the one name, or `N projects`. */
export function projectFilterLabel(filter: FilterSelection<string>): string {
  if (filter.allSelected) return "All";
  const selected = [...filter.selected];
  return selected.length === 0 ? "No projects" : selected.length === 1 ? selected[0]! : `${selected.length} projects`;
}

export function treeName(tree: Worktree): string {
  return tree.id === "main" ? "main" : tree.name || tree.id;
}

export function presetLabel(name: string | undefined, source: string | undefined): string {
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
  // matches names and content (`LibraryView.EnsureRows` uses the untrimmed query).
  const textMatch = (name: string, text: string | undefined) =>
    contains(name, input.query) || contains(text, input.query);
  for (const item of input.items) {
    if (!item.name || (item.project && !passesProject(input.projectFilter, item.project))) continue;
    const category = itemCategory(item);
    if ((input.kind && input.kind !== category) || !textMatch(item.name, item.text)) continue;
    const icon: RowIcon = item.kind === "shell" ? "terminal" : item.kind === "fa" ? "files" : "library";
    add(category, { key: `item:${item.name}`, label: item.name, icon, target: { kind: "item", item } });
  }
  for (const template of input.templates) {
    if (!kindOn(CATEGORY.templates) || !textMatch(template.name, template.description)) continue;
    add(CATEGORY.templates, {
      key: `template:${template.name}`,
      label: template.name,
      icon: "agents",
      target: { kind: "template", template },
    });
  }

  const projects = input.projects
    .filter(({ project }) => project.name && passesProject(input.projectFilter, project.name))
    .sort((a, b) => byName(a.project.name!, b.project.name!));
  if (kindOn(CATEGORY.projects)) {
    for (const { project } of projects) {
      if (!matchesAny(query, CATEGORY.projects, project.name, project.dir)) continue;
      add(CATEGORY.projects, {
        key: `action:project:${project.name}`,
        label: project.name!,
        icon: "files",
        target: { kind: "project", project },
      });
    }
  }
  if (kindOn(CATEGORY.worktrees)) {
    for (const { project, worktrees } of projects) {
      const sorted = [...worktrees].sort(
        (a, b) => (a.id === "main" ? 0 : 1) - (b.id === "main" ? 0 : 1) || byName(a.name, b.name),
      );
      for (const tree of sorted) {
        if (!matchesAny(query, CATEGORY.worktrees, project.name, treeName(tree), tree.path, tree.branch)) continue;
        add(CATEGORY.worktrees, {
          key: `action:worktree:${project.name}:${tree.id}`,
          label: `${project.name}  ·  ${treeName(tree)}`,
          icon: "git",
          target: { kind: "worktree", project: project.name!, tree },
        });
      }
    }
  }
  if (kindOn(CATEGORY.sandboxPresets)) {
    for (const preset of [...input.sandboxPresets]
      .filter(({ source }) => source !== "system")
      .sort((a, b) => byName(a.name ?? "", b.name ?? ""))) {
      if (!matchesAny(query, CATEGORY.sandboxPresets, preset.name, preset.description)) continue;
      add(CATEGORY.sandboxPresets, {
        key: `action:sandbox:${preset.name}`,
        label: presetLabel(preset.name, preset.source),
        icon: "shield",
        target: { kind: "sandbox", preset },
      });
    }
  }
  if (kindOn(CATEGORY.appPresets)) {
    for (const preset of [...input.appPresets]
      .filter(({ source }) => source !== "system")
      .sort((a, b) => byName(a.name ?? "", b.name ?? ""))) {
      if (!matchesAny(query, CATEGORY.appPresets, preset.name, preset.description, preset.cmd)) continue;
      add(CATEGORY.appPresets, {
        key: `action:app:${preset.name}`,
        label: presetLabel(preset.name, preset.source),
        icon: "terminal",
        target: { kind: "app", preset },
      });
    }
  }

  return CATEGORY_ORDER.flatMap((key) => {
    const list = rows.get(key);
    if (!list?.length) return [];
    // Library entries and templates sort by name; catalog sections keep their order.
    const first = list[0]!.target.kind;
    if (first === "item" || first === "template") list.sort((a, b) => ordinal(a.label, b.label));
    return [{ key, rows: list }];
  });
}

// ---- details ---------------------------------------------------------------------

/** The first line of a text, marked when cut (`LibraryView.OneLine`). */
export function firstLine(text: string | undefined): string {
  const value = (text ?? "").replace(/\r/g, "");
  const nl = value.indexOf("\n");
  return nl < 0 ? value : `${value.slice(0, nl)} ...`;
}

const KIND_NAMES: Record<string, string> = { shell: "Shell", timer: "Timer", fa: "File Action" };
const TRIGGERS: Record<string, string> = {
  calendar: "Calendar",
  startup: "After daemon startup",
  active: "After activation",
  interval: "Repeat interval",
};
const ACTIONS: Record<string, string> = { prompt: "Prompt", worker: "Worker", shell: "Shell script" };
const FILE_MODES: Record<string, string> = {
  show_result: "Show result",
  open_terminal: "Open terminal",
  nothing: "Nothing",
};

/** Where an errand runs, in the few words a row has (`LibraryView.Where`). */
export function where(item: LibraryItem): string {
  return item.link === "temp"
    ? "a temporary project"
    : item.link === "ask"
      ? "a project you choose at run time"
      : item.project || "no project";
}

export interface RowDetails {
  readonly lines: readonly string[];
  readonly tooltip: string;
  readonly primary: string;
  readonly secondary?: string;
  /** A ⋯ button opens the row menu. */
  readonly more: boolean;
}

function itemSummary(item: LibraryItem, stamp: (seconds: bigint) => string): string[] {
  const lines = [item.name ?? "", KIND_NAMES[item.kind ?? ""] ?? "Prompt"];
  const timer = item.kind === "timer" ? item.timer : undefined;
  if (timer) {
    lines.push(
      `${timer.enabled ? "Enabled" : "Paused"} · ${TRIGGERS[timer.trigger] ?? "Choose a trigger"} · ${timer.schedule}` +
        (timer.trigger === "calendar" ? ` ${timer.timezone}` : ""),
    );
    lines.push(
      `${ACTIONS[timer.action] ?? "Choose an action"}: ${timer.action === "shell" ? timer.shell : timer.prompt}`,
    );
    if (timer.action === "worker") lines.push(`${timer.template} · ${timer.project}`);
    const status = item.timerStatus;
    if (status) {
      lines.push(`${status.state} · ${status.outcome}`);
      if (status.lastAt > 0n) lines.push(`Last: ${stamp(status.lastAt)}`);
      if (status.nextAt > 0n) lines.push(`Next: ${stamp(status.nextAt)}`);
    }
  }
  if (runnable(item)) {
    lines.push(item.link === "ask" ? "Choose a project when you run this item." : `In: ${where(item)}`);
    lines.push(`Runs with: ${item.host ? "Host" : item.agentTemplate || "Not configured"}`);
  } else if (item.kind === "fa") {
    lines.push(`Host · ${FILE_MODES[item.mode ?? ""] ?? "Ask every time"}`);
  } else if ((item.kind ?? "prompt") === "prompt" && item.project) {
    lines.push(`Project: ${item.project}`);
  }
  return lines;
}

function withContent(lines: string[], content: string | undefined): { lines: string[]; tooltip: string } {
  let tooltip = lines.join("\n");
  if (content) {
    tooltip += `\n\n${content}`;
    lines.push(firstLine(content));
  }
  return { lines, tooltip };
}

function visible(lines: (string | undefined)[]): { lines: string[]; tooltip: string } {
  const kept = lines.filter((line): line is string => !!line);
  return { lines: kept, tooltip: kept.join("\n") };
}

/** Extra mounts beside the project directory itself (`ProjectInfo.IsPrimaryMount`). */
export function projectSummary(project: Project): string {
  const normal = (path: string) => {
    const parts = path
      .split("/")
      .filter((part) => part && part !== ".")
      .join("/");
    return path.startsWith("/") ? `/${parts}` : parts;
  };
  const dir = normal(project.dir ?? "");
  const primary = (mount: Mount) =>
    !!dir && normal(mount.from) === dir && (normal(mount.to) === dir || normal(mount.to) === "");
  const extras = project.mounts.filter((mount) => !primary(mount)).length;
  return [project.temp ? "temporary" : "", extras === 0 ? "no extra mounts" : `${extras} shared mounts`]
    .filter(Boolean)
    .join(", ");
}

const sourceName = (source: string | undefined) => (source === "override" ? "user override" : "user");

export function rowDetails(target: LibraryTarget, stamp: (seconds: bigint) => string): RowDetails {
  switch (target.kind) {
    case "item": {
      const { item } = target;
      const { lines, tooltip } = withContent(itemSummary(item, stamp), item.kind === "fa" ? item.command : item.text);
      if (item.kind === "timer") return { lines, tooltip, primary: "Run now", secondary: "Edit", more: true };
      const run = runnable(item);
      return {
        lines,
        tooltip,
        more: true,
        primary: run ? (item.link === "ask" ? "Choose a project" : "Run") : "Edit",
        secondary: run ? "Edit" : (item.kind ?? "prompt") === "prompt" ? "Copy text" : undefined,
      };
    }
    case "template": {
      const { lines, tooltip } = withContent([target.template.name, "Agent template"], target.template.description);
      return { lines, tooltip, primary: "Create agent", secondary: "Edit", more: true };
    }
    case "project": {
      const { project } = target;
      return {
        ...visible([project.name, "Project", project.dir, projectSummary(project)]),
        primary: "Edit",
        secondary: "Worktrees",
        more: true,
      };
    }
    case "worktree": {
      const { tree } = target;
      return {
        ...visible([
          tree.id === "main" ? "main" : tree.name,
          `Worktree · ${target.project}`,
          `Phase: ${tree.phase || "unknown"}`,
          `Branch: ${tree.branch || "detached"}`,
          tree.path,
          tree.head ? `HEAD: ${tree.head}` : "",
          tree.attachments.length ? `Attached: ${tree.attachments.join(", ")}` : "",
          tree.error,
        ]),
        primary: "Terminal",
        secondary: "Project",
        more: true,
      };
    }
    case "sandbox": {
      const { preset } = target;
      return {
        ...visible(sandboxDetails(preset)),
        primary: "Edit",
        secondary: preset.source === "override" ? "Reset" : "Remove",
        more: false,
      };
    }
    case "app": {
      const { preset } = target;
      return {
        ...visible([
          preset.name,
          `App preset · ${sourceName(preset.source)}`,
          preset.description,
          `Kind: ${preset.kind || "agent"}`,
          preset.cmd ? `Command: ${preset.cmd}` : "",
          preset.sandbox.length ? `Sandbox: ${preset.sandbox.join(", ")}` : "",
        ]),
        primary: "Edit",
        secondary: preset.source === "override" ? "Reset" : "Remove",
        more: false,
      };
    }
  }
}

function sandboxDetails(preset: SandboxPreset): string[] {
  // Every path and variable the preset asks for (`PresetInfo.Gives`).
  const gives = [
    ...(preset.tmux ? ["SlopWorld tmux socket"] : []),
    ...(preset.daemonConfig ? ["SlopWorld daemon config (read-only)"] : []),
    ...preset.ro,
    ...preset.rw,
    ...preset.cache,
    ...preset.dev,
    ...preset.shared,
    ...preset.private,
    ...preset.env,
    ...Object.entries(preset.setenv).map(([key, value]) => `${key}=${value}`),
  ];
  return [
    preset.name ?? "",
    `Sandbox preset · ${sourceName(preset.source)}`,
    preset.description ?? "",
    preset.requires.length ? `Requires: ${preset.requires.join(", ")}` : "",
    gives.length ? `Provides: ${gives.join(", ")}` : "",
  ];
}

/** Row hover text: the summary plus the content's first line (`LibraryView.RowFor`). */
export function rowTooltip(row: LibraryRow, stamp: (seconds: bigint) => string): string {
  const { target } = row;
  switch (target.kind) {
    case "item": {
      const lines = itemSummary(target.item, stamp);
      const content = target.item.kind === "fa" ? target.item.command : target.item.text;
      return [...lines, ...(content ? [firstLine(content)] : [])].join("\n");
    }
    case "template":
      return [
        target.template.name,
        "Agent template",
        ...(target.template.description ? [firstLine(target.template.description)] : []),
      ].join("\n");
    case "project":
      return `${target.project.name}  -  ${target.project.dir}`;
    case "worktree":
      return `${row.label}\n${target.tree.path}`;
    default:
      return rowDetails(target, stamp).tooltip;
  }
}

/** Menus exist for every row but presets (`LibraryRowTarget.HasMenu`). */
export const hasMenu = (target: LibraryTarget): boolean => target.kind !== "sandbox" && target.kind !== "app";
