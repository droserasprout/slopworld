//! Sidebar model: binds the node policy to live catalogs, the workspace and fold
//! state, and owns keyboard navigation over the result.
//!
//! Framework-free. Components read the same inputs through signals and call the
//! pure policy themselves; commands call `agentRows()`/`openFiles()` on demand.
//! Navigation follows the mod's `WorkspaceNavigation`: sessions and open files keep
//! separate cursors, and returning to a group resumes at its last target.

import { scopeKey } from "../../app/services/projects";
import type { Services } from "../../app/services";
import { matchesStatus, parseAgentStatus } from "../agents/agentModel";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import type { Workspace } from "../../workspace/workspace";
import { foldedIds, setFolded } from "./folds";
import { flatten, OPEN_SECTION, sessionOrder, type FlatRow, type ViewNode } from "./nodes";
import { openViewNodes, workspaceTree, type AgentTreeInput } from "./policy";

export function statusFilter(device: Readonly<Record<string, unknown>>): (session: SessionView) => boolean {
  const mask = parseAgentStatus(device.sidebarAgentStatus);
  return (session) => matchesStatus(mask, session);
}

export class Navigation {
  #session: string | undefined;
  #file: string | undefined;

  remember(id: string, file: boolean): void {
    if (!id) return;
    if (file) this.#file = id;
    else this.#session = id;
  }

  last(file: boolean): string | undefined {
    return file ? this.#file : this.#session;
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
  #files: ReadonlySet<string>;

  constructor(private readonly services: Services, private readonly workspace: Workspace) {
    this.#files = new Set(this.openFiles().map(({ paneId }) => paneId));
    workspace.focused.subscribe(() => this.#rememberFocus());
    workspace.layout.subscribe(() => this.#followOpenFiles());
  }

  agentInput(): AgentTreeInput {
    const projects = this.services.projects;
    const ids = new Map(projects.catalog.value.get()?.map(({ project }) => [project.name, project.id]));
    const selection = projects.selection.get();
    const selected = selection && new Set(selection);
    const status = statusFilter(this.services.preferences.layers.get().device);
    return {
      sessions: this.services.sessions.catalog.value.get() ?? [],
      projects: (this.services.projects.catalog.value.get() ?? []).map(({ project }) => project.name ?? ""),
      projectVisible: this.services.projects.projectVisibility(),
      visible: (session) => {
        const id = ids.get(session.project);
        return status(session) && (!id || !selected || selected.has(scopeKey(id, session.worktree || "main")));
      },
    };
  }

  /** Visible tree rows: the Open section, then sessions and projects. */
  agentRows(): FlatRow[] {
    const tree = workspaceTree(this.workspace.layout.get(), this.agentInput(), this.workspace.sidebarTab.get() === "agents");
    return flatten(tree, foldedIds(this.services.preferences.layers.get().device));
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

  // Opening a pane unfolds the Open section so the new row is visible (the mod
  // revealed its open-files pane the same way). Folding by hand keeps panes open.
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
