//! Agent list model: binds the node policy to live catalogs, the workspace and fold
//! state, and owns keyboard navigation over the result.
//!
//! Framework-free. The Agents tree is published as a value that follows its catalogs,
//! filters and the layout; commands call `agentRows()`/`openFiles()` on demand.
//! Navigation: sessions and open files keep
//! separate cursors, and returning to a group resumes at its last target.

import type { Services } from "../../app/services";
import { Value } from "../../hub/value";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { findView, groups, type LayoutNode, type PaneRef } from "../../workspace/layout";
import type { Workspace } from "../../workspace/workspace";
import { matchesStatus, parseAgentStatus, rowSummary } from "../agents/agentModel";
import { foldedIds, setFolded } from "./folds";
import { ViewHistory, type ViewLocation } from "./history";
import {
  type FlatRow,
  flatten,
  numberedSessions,
  OPEN_SECTION,
  type RunNode,
  rollUps,
  type SessionNode,
  sessionOrder,
  type TreeNode,
  type ViewNode,
} from "./nodes";
import { type AgentTreeInput, agentTree, openViewNodes } from "./policy";

const IDENTITY: Readonly<Record<string, readonly string[]>> = {
  terminal: ["session"],
  reader: ["scope", "path", "source"],
  // One pane each, whatever it shows.
  ...Object.fromEntries(
    ["browse", "inbox", "tasks", "board", "flows", "library", "projects", "settings", "help", "jukebox"].map((view) => [
      view,
      [],
    ]),
  ),
};

function statusFilter(device: Readonly<Record<string, unknown>>): (session: SessionView) => boolean {
  const mask = parseAgentStatus(device.sidebarAgentStatus);
  return (session) => matchesStatus(mask, session);
}

/** What Ctrl+F5 and the like open for a history tab without a last target. */
const TAB_SCREENS: Readonly<Record<string, string>> = { code: "browse", tasks: "tasks", library: "library" };

function openSessions(layout: LayoutNode | null): Set<string> {
  const panes = layout ? groups(layout).flatMap((group) => group.panes) : [];
  return new Set(panes.filter(({ view }) => view === "terminal").map(({ props }) => props.session ?? ""));
}

/** Whether `node` or a worker below it is the session `name`. */
const holds = (node: SessionNode | RunNode, name: string): boolean =>
  (node.kind === "session" && node.name === name) || node.children.some((child) => holds(child, name));

/** Pinning a pane does not change what it shows. */
const visitKey = ({ id, view, props }: PaneRef) => JSON.stringify([id, view, { ...props, pinned: undefined }]);

export class Navigation {
  #session: string | undefined;
  /** The session remembered before `#session`. */
  #previousSession: string | undefined;
  #file: string | undefined;

  remember(id: string, file: boolean): void {
    if (!id) return;
    if (file) this.#file = id;
    else if (id !== this.#session) {
      this.#previousSession = this.#session;
      this.#session = id;
    }
  }

  last(file: boolean): string | undefined {
    return file ? this.#file : this.#session;
  }

  /** The session focused before the last one. */
  previousSession(): string | undefined {
    return this.#previousSession;
  }

  /** Next target in `order`; outside the group, resume at the remembered one. */
  select(order: readonly string[], current: string | undefined, direction: 1 | -1, file: boolean): string | undefined {
    if (order.length === 0) return;
    const index = current === undefined ? -1 : order.indexOf(current);
    if (index >= 0) return order[(index + direction + order.length) % order.length];
    const remembered = file ? this.#file : this.#session;
    if (remembered !== undefined && order.includes(remembered)) return remembered;
    return order[direction > 0 ? 0 : order.length - 1];
  }
}

export class SidebarModel {
  readonly navigation = new Navigation();
  readonly history = new ViewHistory();
  /** The session under the tree's keyboard cursor, for the sidebar session keys. */
  readonly treeSession = new Value<string | undefined>(undefined);
  /** Bumped when history moves, so palette availability can follow. */
  readonly historyRevision = new Value(0);
  /** The sidebar's text filter over agent names, terminal titles and projects. */
  readonly filter = new Value("");
  /** The agents that need the user, then sessions and projects through the filters. */
  readonly agentTree: Value<readonly TreeNode[]>;
  /**
   * Fold IDs for `flatten`: the saved ones, and the roll-ups open because the last focused
   * session is in them. Empty while a text filter shows its matches wherever they are.
   */
  readonly folds: Value<ReadonlySet<string>>;
  /** Roll-ups folded by hand over the session in them, until another session has focus. */
  #closed = new Set<string>();
  #followed: string | undefined;
  #files: ReadonlySet<string>;
  /** Sessions with a terminal pane: their rows stay in sight. */
  #openSessions: ReadonlySet<string>;
  #restoring = false;
  /** The pane and contents last visited. */
  #visited = "";

  constructor(
    private readonly services: Services,
    private readonly workspace: Workspace,
  ) {
    this.#files = new Set(this.openFiles().map(({ paneId }) => paneId));
    this.#openSessions = openSessions(workspace.layout.get());
    this.agentTree = new Value<readonly TreeNode[]>(this.#agentTree());
    this.folds = new Value<ReadonlySet<string>>(this.#folds());
    const sources: readonly { subscribe(listener: () => void): unknown }[] = [
      services.sessions.hub.sessions,
      services.projects.catalog.value,
      services.projects.projectFilter,
      services.preferences.layers,
      services.sessions.hub.listedTitles,
      services.notifications.pending,
      services.inbox.inbox.value,
      this.filter,
    ];
    for (const source of sources) source.subscribe(() => this.#refreshTree());
    workspace.focused.subscribe(() => {
      this.#rememberFocus();
      this.#visitFocused();
    });
    // A view shown in the pane that already has focus.
    workspace.focusRequest.subscribe(() => {
      this.#rememberFocus();
      const pane = workspace.focusedPane();
      if (pane && visitKey(pane) !== this.#visited) this.#visitFocused();
    });
    workspace.layout.subscribe(() => {
      this.#followOpenFiles();
      const open = openSessions(workspace.layout.get());
      if (open.size === this.#openSessions.size && [...open].every((name) => this.#openSessions.has(name))) return;
      this.#openSessions = open;
      this.#refreshTree();
    });
  }

  // ---- view history ---------------------------------------

  /** The screen a pane belongs to: files and diffs to Code, terminals to the agent list. */
  tabOf(view: string): string {
    if (view === "terminal") return "agents";
    if (view === "task") return "tasks";
    if (view === "reader" || view === "code") return "code";
    return Object.entries(TAB_SCREENS).find(([, screen]) => screen === view)?.[0] ?? view;
  }

  /** View: Back. */
  back(): boolean {
    const location = this.history.back();
    if (location) this.#restore(location);
    return !!location;
  }

  /** View: Forward. */
  forward(): boolean {
    const location = this.history.forward();
    if (location) this.#restore(location);
    return !!location;
  }

  /** Ctrl+tab key: the tab's latest target, else just the tab. */
  focusLast(tab: string): void {
    const location = this.history.last(tab);
    if (!location) {
      if (tab === "agents") this.workspace.focusTree();
      else if (TAB_SCREENS[tab]) this.workspace.open(TAB_SCREENS[tab], {}, { reuseBy: [] });
      return;
    }
    // Visit the target itself so Back returns to what was visible before.
    this.history.visit(location);
    this.#historyChanged();
    this.#restore(location);
  }

  #visitFocused(): void {
    const pane = this.workspace.focusedPane();
    this.#visited = pane ? visitKey(pane) : "";
    if (this.#restoring || !pane) return;
    this.history.visit({ tab: this.tabOf(pane.view), view: pane.view, props: { ...pane.props } });
    this.#historyChanged();
  }

  #restore(location: ViewLocation): void {
    this.#restoring = true;
    try {
      const props = location.props ?? {};
      const gone = location.view === "terminal" && !this.services.sessions.find(props.session ?? "");
      if (location.view && !gone) this.#reopen(location.view, props);
    } finally {
      this.#restoring = false;
    }
    this.#historyChanged();
  }

  #reopen(view: string, props: Readonly<Record<string, string>>): void {
    const keys = IDENTITY[view] ?? Object.keys(props).filter((key) => key !== "pinned");
    const match = Object.fromEntries(keys.map((key) => [key, props[key] ?? ""]));
    const root = this.workspace.layout.get();
    const existing = root ? findView(root, view, match) : null;
    if (existing) this.workspace.focus(existing.id);
    else if (this.workspace.focusedPane()?.props.pinned === "1") this.workspace.open(view, { ...props });
    else this.workspace.show(view, { ...props });
  }

  #historyChanged(): void {
    this.historyRevision.set(this.historyRevision.get() + 1);
  }

  #refreshTree(): void {
    this.agentTree.set(this.#agentTree());
    this.#refreshFolds();
  }

  #refreshFolds(): void {
    const next = this.#folds();
    const shown = this.folds.get();
    if (next.size !== shown.size || [...next].some((id) => !shown.has(id))) this.folds.set(next);
  }

  #folds(): Set<string> {
    if (this.filter.get().trim()) return new Set();
    const folds = new Set(foldedIds(this.services.preferences.layers.get().device));
    const session = this.navigation.last(false);
    if (session !== undefined)
      for (const node of rollUps(this.agentTree.get()))
        if (holds(node, session) && !this.#closed.has(node.id)) folds.add(node.id);
    return folds;
  }

  /** Fold or unfold a row by hand; a roll-up's saved fold means open. */
  toggleFold(node: TreeNode): void {
    const flipped = this.folds.get().has(node.id);
    if (flipped) this.#closed.add(node.id);
    else this.#closed.delete(node.id);
    setFolded(this.services.preferences, [node.id], !flipped);
    this.#refreshFolds();
  }

  /** Reads only the values the constructor subscribes `agentTree` to. */
  #agentTree(): TreeNode[] {
    return agentTree(this.#agentInput());
  }

  #agentInput(): AgentTreeInput {
    const filtering = this.filter.get().trim() !== "";
    return {
      needsYou: filtering ? undefined : this.#needsYou(),
      foldStopped: filtering ? undefined : { except: this.#openSessions },
      rollUp: !filtering,
      hideEmpty: filtering,
      sessions: this.services.sessions.list(),
      projects: (this.services.projects.catalog.value.get() ?? []).map(({ project }) => project.name ?? ""),
      projectVisible: this.services.projects.projectVisibility(),
      visible: this.#sessionVisible(),
    };
  }

  #sessionVisible(): (session: SessionView) => boolean {
    const status = statusFilter(this.services.preferences.layers.get().device);
    const words = this.filter.get().toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return status;
    const titles = this.services.sessions.hub.listedTitles.get();
    // A search looks past the status filter: the agent asked for may be stopped.
    return (session) => {
      const text = [
        session.name,
        session.project,
        session.worktreeName,
        rowSummary(session, "", titles.get(session.name)),
      ]
        .join(" ")
        .toLowerCase();
      return words.every((word) => text.includes(word));
    };
  }

  /** Sessions with a notice not yet seen or an open question. */
  #needsYou(): ReadonlySet<string> {
    const { notifications, inbox } = this.services;
    return new Set([
      ...notifications.pending.get().map(({ session }) => session),
      ...(inbox.inbox.value.get()?.decisions ?? []).filter(({ state }) => state === "open").map(({ asker }) => asker),
    ]);
  }

  /** Visible rows of the agent list. A text filter shows its matches in folded projects too. */
  agentRows(): FlatRow[] {
    return flatten(this.agentTree.get(), this.folds.get());
  }

  /** Listed sessions in tree order, with the workers of rolled-up rows. */
  sessionOrder(): string[] {
    const tree = this.agentTree.get();
    return sessionOrder(flatten(tree, new Set([...this.folds.get(), ...rollUps(tree).map(({ id }) => id)])));
  }

  /** Every open file, in workspace order. */
  openFiles(): ViewNode[] {
    return openViewNodes(this.workspace.layout.get());
  }

  /** Session shown in the focused pane, if it is a terminal. */
  focusedSession(): string | undefined {
    const pane = this.workspace.focusedPane();
    return pane?.view === "terminal" ? pane.props.session : undefined;
  }

  /**
   * The session a click on `name`'s row shows. The focused session toggles back to the
   * one focused before it, as Alt+Tab does; any other row shows itself.
   */
  pickSession(name: string): string {
    if (name !== this.focusedSession()) return name;
    const previous = this.navigation.previousSession();
    return previous !== undefined && previous !== name && this.services.sessions.find(previous) ? previous : name;
  }

  /** Alt+Z / Alt+X over the listed sessions in tree order; a rolled-up worker's row opens. */
  stepSession(direction: 1 | -1): string | undefined {
    const next = this.navigation.select(this.sessionOrder(), this.focusedSession(), direction, false);
    if (next) this.workspace.show("terminal", { session: next });
    return next;
  }

  /** Alt+1..9, Alt+0: the nth visible session row, not counting workers under another row. */
  selectPosition(position: number): string | undefined {
    const name = numberedSessions(this.agentRows())[position - 1];
    if (name) this.workspace.show("terminal", { session: name });
    return name;
  }

  /** Alt+A / Alt+S over open files in workspace order. */
  stepFile(direction: 1 | -1): string | undefined {
    const order = this.openFiles().map(({ paneId }) => paneId);
    const focused = this.workspace.focused.get() ?? undefined;
    const next = this.navigation.select(order, focused, direction, true);
    if (next) this.workspace.focus(next);
    return next;
  }

  #rememberFocus(): void {
    const pane = this.workspace.focusedPane();
    if (!pane) return;
    if (pane.view === "terminal" && pane.props.session) this.navigation.remember(pane.props.session, false);
    else if (this.openFiles().some(({ paneId }) => paneId === pane.id)) this.navigation.remember(pane.id, true);
    // Another session's workers show with it; this one's may be folded again.
    const session = this.navigation.last(false);
    if (session === this.#followed) return;
    this.#followed = session;
    this.#closed.clear();
    this.#refreshFolds();
  }

  // Opening a file unfolds the Open list so the new row is visible.
  // Folding by hand keeps panes open.
  #followOpenFiles(): void {
    const next = new Set(this.openFiles().map(({ paneId }) => paneId));
    const opened = [...next].some((id) => !this.#files.has(id));
    const preferences = this.services.preferences;
    if (opened && foldedIds(preferences.layers.get().device).has(OPEN_SECTION)) {
      setFolded(preferences, [OPEN_SECTION], false);
    }
    this.#files = next;
  }
}
