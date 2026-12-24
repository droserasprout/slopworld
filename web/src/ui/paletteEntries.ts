//! What the palette lists besides commands and files: its scopes, picked by the first
//! character of the query, and the entries of each. All, without a query, is a short home:
//! the focused agent's actions, who needs you, what to create and where to go.

import type { AppContext } from "../app/context";
import { agentEntries, type CreationEntry, currentProject, newEntries, projectChoices } from "../app/creation";
import type { SessionView } from "../protocol/gen/slopworld_pb";
import { rowSummary } from "../sidebar/agents/agentModel";
import { pickFromSidebar } from "../sidebar/floating";
import { ATTENTION_SECTION } from "../sidebar/tree/nodes";
import { openSession, sessionMenuItems } from "../views/agents/sessionActions";
import { openJukeboxMenu } from "../views/jukebox/jukeboxMenu";
import { openSettings } from "../views/settings/SettingsView";
import type { CommandChoice } from "../workspace/commands";
import type { IconSlot } from "./kit/Icon";
import { SCREEN_LINKS, screenOf } from "./shell/screenNav";

type ScopeId = "all" | "agents" | "new" | "commands" | "files";

export interface PaletteScope {
  readonly id: ScopeId;
  /** The query's first character that picks the scope; "" for All. */
  readonly prefix: string;
  readonly label: string;
}

const ALL: PaletteScope = { id: "all", prefix: "", label: "All" };
export const SCOPES: readonly PaletteScope[] = [
  ALL,
  { id: "agents", prefix: "@", label: "Agents" },
  { id: "new", prefix: "+", label: "New" },
  { id: "commands", prefix: ">", label: "Commands" },
  { id: "files", prefix: "/", label: "Files" },
];

/** A query's scope, and what is left to look for in it. */
export function parseQuery(query: string): { scope: PaletteScope; filter: string } {
  const text = query.trimStart();
  const scope = SCOPES.find(({ prefix }) => prefix && text.startsWith(prefix)) ?? ALL;
  return { scope, filter: text.slice(scope.prefix.length).trim() };
}

/** The same query in another scope. */
export const inScope = (query: string, scope: PaletteScope) => scope.prefix + parseQuery(query).filter;

export interface PaletteEntry extends CommandChoice {
  readonly key: string;
  readonly group: string;
  readonly icon?: IconSlot;
  /** Drawn as the session's face and state. */
  readonly session?: SessionView;
  /** The command whose chord the row shows. */
  readonly command?: string;
}

function sessionEntry(app: AppContext, session: SessionView, group: string): PaletteEntry {
  const { hub } = app;
  return {
    key: `session:${group}:${session.name}`,
    group,
    label: session.name,
    detail: rowSummary(session, hub.health.get()?.hostname ?? "", hub.listedTitles.get().get(session.name)),
    session: session.host ? undefined : session,
    icon: session.host ? "terminal" : undefined,
    run: () => pickFromSidebar(app, () => openSession(app, session.name, false)),
  };
}

/** Every session: the agent list's in its order, then those its filters hide. */
export function sessionEntries(app: AppContext): PaletteEntry[] {
  const sessions = app.hub.sessions.get();
  const place = new Map(app.sidebar.sessionOrder().map((name, at) => [name, at]));
  const at = ({ name }: SessionView) => place.get(name) ?? place.size;
  return [...sessions].sort((a, b) => at(a) - at(b)).map((each) => sessionEntry(app, each, each.project || "~"));
}

/** What the focused session's menu does, but for opening and removing it. */
export function focusedSessionEntries(app: AppContext): PaletteEntry[] {
  const session = app.services.sessions.find(app.sidebar.focusedSession() ?? "");
  if (!session) return [];
  return sessionMenuItems(app, session)
    .filter(({ label, separator, disabled }) => !separator && !disabled && label !== "Terminal" && label !== "Remove")
    .map((item) => ({
      key: `action:${item.label}`,
      group: session.name,
      label: item.label,
      icon: item.icon,
      run: item.onKey ?? item.run,
    }));
}

/**
 * New, in the project the New menu would start in; its last row picks another. A search also
 * looks through the `agents`, which are otherwise a level below Agent.
 */
export function creationEntriesHere(app: AppContext, agents = false): PaletteEntry[] {
  const project = currentProject(app);
  const group = `New in ${project || "~"}`;
  const rows = (entries: CreationEntry[], prefix: string): PaletteEntry[] =>
    entries
      .filter(({ separator }) => !separator)
      .map(({ chord: _, ...entry }) => ({ ...entry, key: `${prefix}:${entry.label}`, group }));
  return [
    ...rows(newEntries(app, project), "new"),
    ...(agents ? rows(agentEntries(app, project), "new-agent") : []),
    {
      key: "new:elsewhere",
      group,
      label: "In another project",
      icon: "projects",
      children: () =>
        projectChoices(app).map(({ label, detail, project }) => ({
          label,
          detail,
          children: () => newEntries(app, project),
        })),
    },
  ];
}

/** Places to go: the screens but the shown one, then what the bars open. */
function placeEntries(app: AppContext, narrow: boolean): PaletteEntry[] {
  const group = "Go to";
  const shown = screenOf(app.workspace.focusedPane());
  const { device } = app.services.preferences.layers.get();
  const go = (label: string, icon: IconSlot, run: () => void, command?: string): PaletteEntry => ({
    key: `go:${label}`,
    group,
    label,
    icon,
    command,
    run,
  });
  const listed = SCREEN_LINKS.filter(({ id }) => id !== shown && (id !== "board" || device.statusbarBoard !== false));
  // A phone's bar has the other three; the box is the way to these.
  const screens = narrow ? listed.filter(({ id }) => id === "code" || id === "library") : listed;
  return [
    ...screens.map(({ title, icon, command }) => go(title, icon, () => void app.commands.run(command), command)),
    go("Tasks", "inbox", () => app.workspace.open("tasks", {}, { reuseBy: [] }), "sidebar.tasks"),
    ...(narrow ? [go("Usage", "usage", () => openSettings(app, "usage"))] : []),
    go("Jukebox", "music", () => openJukeboxMenu(app, undefined, { x: innerWidth / 2, y: 40 })),
    go("Settings", "gear", () => openSettings(app)),
  ];
}

/** Left for a query: the home is a glance, not the whole menu. */
const RARE_ACTIONS: readonly string[] = ["Duplicate", "Storage"];

/** All without a query, in two parts: recent commands go between them. */
export function homeEntries(app: AppContext, narrow: boolean): { first: PaletteEntry[]; last: PaletteEntry[] } {
  const waiting = app.sidebar.agentTree
    .get()
    .flatMap((node) => (node.kind === "section" && node.id === ATTENTION_SECTION ? node.children : []))
    .flatMap((node) => (node.kind === "session" ? [sessionEntry(app, node.session, "Needs you")] : []));
  const created = creationEntriesHere(app).filter(({ enabled }) => !enabled || enabled());
  return {
    first: [
      ...focusedSessionEntries(app).filter(({ label }) => !RARE_ACTIONS.includes(label)),
      ...waiting,
      ...created.filter(({ label }) => ["Agent", "Worker", "Host shell"].includes(label)),
    ],
    last: placeEntries(app, narrow),
  };
}
