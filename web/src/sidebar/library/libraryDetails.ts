//! What the Library says about one row, without rendering: its labelled facts, the text it
//! holds, its button labels and its hover text. `LibraryDetails.tsx` draws them.

import type {
  AgentPermissions,
  AgentTemplate,
  CommandPreset,
  LibraryItem,
  Mount,
  Project,
  SandboxPreset,
  SandboxSwitch,
  WorkerPolicy,
} from "../../protocol/gen/slopworld_pb";
import { DEFAULT_BOARD_ACCESS, flowScopes, permissionFields, scopes } from "../../views/agents/permissionFields";
import { limitFields, limitKeys } from "../../views/agents/sessionDraft";
import { sandboxLists } from "../../views/settings/pages/sandboxLists";
import { presetWarning } from "../../views/settings/presetWarnings";
import { type LibraryRow, type LibraryTarget, runnable } from "./libraryModel";

export interface Fact {
  readonly label: string;
  /** One line each. */
  readonly values: readonly string[];
  /** Paths, commands and variables. */
  readonly code?: boolean;
  readonly tone?: "danger" | "warn" | "host-control";
}

/** The presets reply: what a row's names stand for. Empty until it loads. */
interface DetailsCatalog {
  readonly presets: readonly SandboxPreset[];
  readonly switches: readonly SandboxSwitch[];
}

/** The text an entry holds, whole. */
interface EntryContent {
  readonly label: string;
  readonly text: string;
  readonly syntax: "markdown" | "shell";
}

export interface RowDetails {
  readonly title: string;
  readonly kind: string;
  readonly description?: string;
  readonly facts: readonly Fact[];
  readonly content?: EntryContent;
  readonly primary: string;
  readonly secondary?: string;
  /** A ⋯ button opens the row menu. */
  readonly more: boolean;
}

type Values = string | undefined | readonly string[];

/** A fact, or nothing when it has no value. */
function fact(label: string, values: Values, style: Pick<Fact, "code" | "tone"> = {}): Fact[] {
  const kept = (typeof values === "string" ? [values] : (values ?? [])).filter(Boolean);
  return kept.length ? [{ label, values: kept, ...style }] : [];
}
const code = (label: string, values: Values) => fact(label, values, { code: true });

function content(label: string, text: string | undefined, syntax: EntryContent["syntax"]): EntryContent | undefined {
  return text?.trim() ? { label, text, syntax } : undefined;
}

const FILE_MODES: Record<string, string> = {
  show_result: "Show result",
  open_terminal: "Open terminal",
  nothing: "Nothing",
};
const NETWORKS: Record<string, string> = { none: "No network", private: "Private network", host: "Host network" };
const MOUNT_MODES: Record<string, string> = { ro: "read-only", cache: "cache", hide: "hidden" };

const sourceName = (source: string | undefined) => (source === "override" ? "user override" : "user");
const assignments = (values: Readonly<Record<string, string>>) =>
  Object.entries(values).map(([key, value]) => `${key}=${value}`);

function itemDetails(item: LibraryItem): RowDetails {
  const title = item.name ?? "";
  if (item.kind === "fa")
    return {
      title,
      kind: "File action",
      facts: [
        ...fact("Runs on", "The daemon's host"),
        ...fact("Afterwards", FILE_MODES[item.mode ?? ""] ?? "Ask every time"),
      ],
      content: content("Command", item.command, "shell"),
      primary: "Edit",
      more: true,
    };
  const shell = item.kind === "shell";
  const text = shell ? content("Command", item.text, "shell") : content("Prompt", item.text, "markdown");
  const kind = shell ? "Shell script" : "Prompt";
  if (!runnable(item))
    return { title, kind, facts: fact("Project", item.project), content: text, primary: "Edit", more: true };
  const ask = item.link === "ask";
  return {
    title,
    kind,
    facts: [
      ...fact("Runs in", ask ? "A project you choose" : item.link === "temp" ? "A temporary project" : item.project),
      ...fact("Runs with", item.host ? "Host" : item.agentTemplate || "Not configured"),
      ...code(shell ? "Shell" : "Agent command", item.command),
    ],
    content: text,
    primary: ask ? "Choose a project" : "Run",
    secondary: "Edit",
    more: true,
  };
}

/** Permissions other than what an agent gets by default, under the editor's names. */
function permissionLines(permissions: AgentPermissions | undefined): string[] {
  if (!permissions) return [];
  const label = (choices: readonly { value: string; label: string }[], value: string) =>
    choices.find((choice) => choice.value === value)?.label ?? value;
  const board = permissions.boardAccess || DEFAULT_BOARD_ACCESS;
  const others = permissions.visibleBoards.length;
  const flows = permissions.flows || "deny";
  return [
    ...(board === DEFAULT_BOARD_ACCESS ? [] : [`Board access: ${board[0]!.toUpperCase()}${board.slice(1)}`]),
    ...(permissions.ownProjectBoard === false ? ["Does not see its project's board"] : []),
    ...(others ? [`Sees ${others} other board${others === 1 ? "" : "s"}`] : []),
    ...permissionFields.flatMap(({ key, label: name, fallback }) => {
      const value = permissions[key] || fallback;
      return value === fallback ? [] : [`${name}: ${label(scopes, value)}`];
    }),
    ...(permissions.worktrees ? ["Manage worktrees"] : []),
    ...(permissions.land ? ["Land worktrees (moves the base branch)"] : []),
    ...(flows === "deny" ? [] : [`Flows: ${label(flowScopes, flows)}`]),
  ];
}

function workerLines(workers: WorkerPolicy | undefined): string[] {
  if (!workers?.enabled) return [];
  const templates = (workers.allTemplates ?? true) ? ["Any template"] : workers.templates;
  return [
    ...(templates.length ? templates : ["No template"]),
    ...(workers.recursive ? ["Workers can spawn workers"] : []),
  ];
}

function templateDetails(template: AgentTemplate, catalog: DetailsCatalog): RowDetails {
  const defaults = template.defaults;
  const { dns, limits } = defaults ?? {};
  const permissions = permissionLines(defaults?.permissions);
  const allow = Object.entries(defaults?.allow ?? {});
  const switchLabel = (id: string) => catalog.switches.find((each) => each.id === id)?.label ?? id;
  const switched = (on: boolean) => allow.flatMap(([id, value]) => (value === on ? [switchLabel(id)] : []));
  return {
    title: template.name,
    kind: "Agent template",
    description: template.description,
    facts: [
      ...fact("Command", defaults?.command || (defaults?.cmd?.trim() ? "Custom command" : "Daemon default")),
      ...code("Command line", defaults?.cmd?.trim()),
      ...code("Arguments", defaults?.args?.trim()),
      ...fact("Profile", defaults?.profile),
      ...fact("Initial prompt", defaults?.initialPrompt),
      ...fact("Sandbox presets", defaults?.sandbox),
      ...fact("Access allowed", switched(true)),
      ...fact("Access denied", switched(false)),
      ...fact("Network", NETWORKS[defaults?.network ?? ""] ?? defaults?.network),
      ...fact("DNS servers", dns?.mode === "servers" ? dns.servers : undefined),
      ...fact(
        "Limits",
        limitKeys.flatMap((key) => (limits?.[key] === undefined ? [] : [`${limitFields[key]}: ${limits[key]}`])),
      ),
      ...fact("Options", [
        defaults?.autostart ? "Starts with the daemon" : "",
        defaults?.autoResume ? "Resumes the last conversation" : "",
        defaults?.persistentTmp ? "Keeps /tmp" : "",
      ]),
      ...fact("Permissions", permissions.length ? permissions : "Default"),
      ...fact("Workers", workerLines(defaults?.workers)),
    ],
    primary: "Create agent",
    secondary: "Edit",
    more: true,
  };
}

/** A path without empty or `.` segments. */
function normal(path: string): string {
  const parts = path
    .split("/")
    .filter((part) => part && part !== ".")
    .join("/");
  return path.startsWith("/") ? `/${parts}` : parts;
}

/** Mounts beside the project directory itself, one line each. */
export function sharedMounts(project: Project): string[] {
  const dir = normal(project.dir ?? "");
  const primary = (mount: Mount) =>
    !!dir && normal(mount.from) === dir && (normal(mount.to) === dir || normal(mount.to) === "");
  return project.mounts
    .filter((mount) => !primary(mount))
    .map(({ from, to, mode }) => {
      const path = !from || !to || from === to ? to || from : `${from} → ${to}`;
      return MOUNT_MODES[mode] ? `${path} (${MOUNT_MODES[mode]})` : path;
    });
}

function projectDetails(project: Project): RowDetails {
  return {
    title: project.name ?? "",
    kind: project.temp ? "Temporary project" : "Project",
    facts: [
      ...code("Directory", project.dir),
      ...code("Worktrees in", project.worktreeRoot),
      ...code("Shared mounts", sharedMounts(project)),
      ...code(
        "Checks",
        project.checks.map(({ name, command }) => `${name}: ${command}`),
      ),
    ],
    content: content("Instructions", project.instructions, "markdown"),
    primary: "Edit",
    secondary: "Worktrees",
    more: true,
  };
}

function worktreeDetails({ project, tree }: Extract<LibraryTarget, { kind: "worktree" }>): RowDetails {
  return {
    title: tree.id === "main" ? "main" : tree.name || tree.id,
    kind: "Worktree",
    facts: [
      ...fact("Error", tree.error, { tone: "danger" }),
      ...fact("Project", project),
      ...fact("Phase", tree.phase || "unknown"),
      ...code("Branch", tree.branch || "detached"),
      ...code("Base", tree.base),
      ...code("HEAD", tree.head),
      ...code("Path", tree.path),
      ...fact("Attached", tree.attachments),
    ],
    primary: "Terminal",
    secondary: "Project",
    more: true,
  };
}

function sandboxDetails(preset: SandboxPreset, catalog: DetailsCatalog): RowDetails {
  // With what the presets it requires bring along, as Settings warns about it.
  const warning = presetWarning(preset, catalog.presets);
  return {
    title: preset.name ?? "",
    kind: `Sandbox preset · ${sourceName(preset.source)}`,
    description: preset.description,
    facts: [
      ...fact("Warning", warning.details.split("\n"), { tone: warning.tone }),
      ...fact("Exposes", [
        preset.tmux ? "SlopWorld tmux socket" : "",
        preset.daemonConfig ? "SlopWorld daemon config (read-only)" : "",
      ]),
      ...sandboxLists.flatMap(([key, label]) =>
        key === "requires" ? fact(label, preset[key]) : code(label, preset[key]),
      ),
      ...code("Paths from the agent's profile", preset.profile),
      ...code("Environment overrides", assignments(preset.setenv)),
    ],
    primary: "Edit",
    secondary: preset.source === "override" ? "Reset" : "Remove",
    more: false,
  };
}

function appDetails(preset: CommandPreset): RowDetails {
  return {
    title: preset.name ?? "",
    kind: `App preset · ${sourceName(preset.source)}`,
    description: preset.description,
    facts: [
      ...fact("Kind", preset.kind || "agent"),
      ...fact("Sandbox presets", preset.sandbox),
      ...fact(
        "Features",
        preset.features.map(({ name, enabled }) => (enabled === false ? `${name} (off)` : name)),
      ),
    ],
    // The line that runs, with the enabled features in it.
    content: content("Command", preset.launchCmd || preset.cmd, "shell"),
    primary: "Edit",
    secondary: preset.source === "override" ? "Reset" : "Remove",
    more: false,
  };
}

const NO_CATALOG: DetailsCatalog = { presets: [], switches: [] };

export function rowDetails(target: LibraryTarget, catalog = NO_CATALOG): RowDetails {
  switch (target.kind) {
    case "item":
      return itemDetails(target.item);
    case "template":
      return templateDetails(target.template, catalog);
    case "project":
      return projectDetails(target.project);
    case "worktree":
      return worktreeDetails(target);
    case "sandbox":
      return sandboxDetails(target.preset, catalog);
    case "app":
      return appDetails(target.preset);
  }
}

/** The first line of a text, marked when cut. */
export function firstLine(text: string): string {
  const value = text.replace(/\r/g, "").trim();
  const nl = value.indexOf("\n");
  return nl < 0 ? value : `${value.slice(0, nl)} ...`;
}

/** Row hover text: what the entry is and where its text starts; the pane has the rest. */
export function rowTooltip(row: LibraryRow): string {
  const { target } = row;
  if (target.kind === "project") return `${target.project.name}  -  ${target.project.dir}`;
  if (target.kind === "worktree") return `${row.label}\n${target.tree.path}`;
  const { title, kind, description, facts, content } = rowDetails(target);
  return [
    title,
    kind,
    ...(description ? [firstLine(description)] : []),
    ...(target.kind === "item" ? facts.map(({ label, values }) => `${label}: ${values.join(", ")}`) : []),
    ...(content ? [firstLine(content.text)] : []),
  ].join("\n");
}

/** Menus exist for every row but presets. */
export const hasMenu = (target: LibraryTarget): boolean => target.kind !== "sandbox" && target.kind !== "app";
