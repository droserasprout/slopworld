//! Sidebar model: binds the node policy to live catalogs, the workspace and fold
//! state, and owns keyboard navigation over the result.
//!
//! Framework-free. The Agents tree is published as a value that follows its catalogs,
//! filters and the layout; commands call `agentRows()`/`openFiles()` on demand.
//! Navigation: sessions and open files keep
//! separate cursors, and returning to a group resumes at its last target.

import type { Services } from "../../app/services";
import { Value } from "../../hub/value";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { findView, type PaneRef } from "../../workspace/layout";
import type { Workspace } from "../../workspace/workspace";
import { matchesStatus, parseAgentStatus } from "../agents/agentModel";
import { foldedIds, setFolded } from "./folds";
import { ViewHistory, type ViewLocation } from "./history";
import { type FlatRow, flatten, OPEN_SECTION, sessionOrder, type TreeNode, type ViewNode } from "./nodes";
import { type AgentTreeInput, openViewNodes, workspaceTree } from "./policy";

const IDENTITY: Readonly<Record<string, readonly string[]>> = {
  terminal: ["session"],
  reader: ["scope", "path", "source"],
};

function statusFilter(device: Readonly<Record<string, unknown>>): (session: SessionView) => boolean {
  const mask = parseAgentStatus(device.sidebarAgentStatus);
  return (session) => matchesStatus(mask, session);
}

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
  /** The Open section, then sessions and projects through the status, project and checkout filters. */
  readonly agentTree: Value<readonly TreeNode[]>;
  #files: ReadonlySet<string>;
  #restoring = false;
  /** The pane and contents last visited. */
  #visited = "";

  constructor(
    private readonly services: Services,
    private readonly workspace: Workspace,
  ) {
    this.#files = new Set(this.openFiles().map(({ paneId }) => paneId));
    this.agentTree = new Value<readonly TreeNode[]>(this.#agentTree());
    const sources: readonly { subscribe(listener: () => void): unknown }[] = [
      services.sessions.hub.sessions,
      services.projects.catalog.value,
      services.projects.projectFilter,
      services.preferences.layers,
      workspace.layout,
    ];
    for (const source of sources) source.subscribe(() => this.agentTree.set(this.#agentTree()));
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
    workspace.layout.subscribe(() => this.#followOpenFiles());
    const visitTab = () => {
      if (this.#restoring || !workspace.sidebarTabOpen.get() || !workspace.sidebarVisible.get()) return;
      this.history.visitTab(workspace.sidebarTab.get());
      this.#historyChanged();
    };
    workspace.sidebarTab.subscribe(visitTab);
    workspace.sidebarTabOpen.subscribe(visitTab);
  }

  // ---- view history ---------------------------------------

  /** The sidebar tab a pane belongs to: readers by origin, diffs to Git, terminals to Agents. */
  tabOf(view: string, props: Readonly<Record<string, string>>): string {
    if (view === "task") return "tasks";
    if (view === "code" && props.intent === "diff") return "git";
    if (view === "reader" || view === "code")
      return props.source === "search" ? "search" : props.source === "git" ? "git" : "files";
    return view === "terminal" ? "agents" : "";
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
      else this.workspace.revealSidebarTab(tab);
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
    const tab = this.tabOf(pane.view, pane.props);
    if (!tab) return;
    this.history.visit({ tab, view: pane.view, props: { ...pane.props } });
    this.#historyChanged();
  }

  #restore(location: ViewLocation): void {
    this.#restoring = true;
    try {
      if (location.tab !== "agents") this.workspace.revealSidebarTab(location.tab);
      const props = location.props ?? {};
      // A stale target leaves the tab visible; there is nothing else to show.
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

  /** Reads only the values the constructor subscribes `agentTree` to. */
  #agentTree(): TreeNode[] {
    return workspaceTree(this.workspace.layout.get(), this.#agentInput());
  }

  #agentInput(): AgentTreeInput {
    return {
      sessions: this.services.sessions.list(),
      projects: (this.services.projects.catalog.value.get() ?? []).map(({ project }) => project.name ?? ""),
      projectVisible: this.services.projects.projectVisibility(),
      visible: this.#sessionVisible(),
    };
  }

  #sessionVisible(): (session: SessionView) => boolean {
    return statusFilter(this.services.preferences.layers.get().device);
  }

  /** Visible tree rows: the Open section, then sessions and projects. */
  agentRows(): FlatRow[] {
    return flatten(this.agentTree.get(), foldedIds(this.services.preferences.layers.get().device));
  }

  /** Every open non-terminal pane, in workspace order. */
  openFiles(): ViewNode[] {
    return openViewNodes(this.workspace.layout.get(), false);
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

  /** Alt+Z / Alt+X over visible session rows in tree order. */
  stepSession(direction: 1 | -1): string | undefined {
    const next = this.navigation.select(sessionOrder(this.agentRows()), this.focusedSession(), direction, false);
    if (next) this.workspace.show("terminal", { session: next });
    return next;
  }

  /** Alt+1..9, Alt+0: the nth visible session row. */
  selectPosition(position: number): string | undefined {
    const name = sessionOrder(this.agentRows())[position - 1];
    if (name) this.workspace.show("terminal", { session: name });
    return name;
  }

  /** Alt+A / Alt+S over open (non-terminal) panes in workspace order. */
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
  }

  // Opening a pane unfolds the Open section so the new row is visible.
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
