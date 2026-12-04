//! Workspace tree: the always-on sidebar pane holding every session and open pane.
//!
//! Rows come from `tree/policy.ts`; this file only renders them and routes input.
//! It replaces both the mod's Agents tab and the workspace tab strips: terminals are
//! session rows, every other pane is a row in the Open section. Project headers fold
//! on click and open the project menu on right-click. Session rows open on click
//! (Ctrl for a new pane), middle-click closes an open one, and the mod's session keys
//! (T, S, R, E, D, L, Delete) apply while the tree has focus. Pane rows show on
//! click, pin on double-click and close on middle-click or Delete. Drag any row onto
//! a pane group to stack it there or split beside it.

import { createMemo, createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { currentApp, useApp, type AppContext } from "../../app/context";
import { visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { Status } from "../../ui/kit/Fields";
import { openMenu, type MenuItem } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { readerRowMenu } from "../../views/files/FileMenu";
import { pinFileView } from "../../views/readers/targets";
import { viewDefinition } from "../../views/registry";
import { PANE_MIME, SESSION_MIME } from "../../workspace/drag";
import { groups } from "../../workspace/layout";
import { openHostShell, openTrashDialog } from "../../views/agents/SessionDialogs";
import {
  openSession as openSessionWith,
  removeSession as removeSessionWith,
  runSessionKey,
  sessionMenuItems,
} from "../../views/agents/sessionActions";
import { openWorkerDialog } from "../../views/agents/TaskDialogs";
import { deleteProjectDialog, editProject } from "../../views/projects/ProjectsView";
import { foldedIds, setFolded } from "../tree/folds";
import { flatten, type FlatRow, type ProjectNode, type SectionNode, type SessionNode, type ViewNode } from "../tree/nodes";
import { workspaceTree } from "../tree/policy";
import "./agents-tree.css";
import { Icon } from "../../ui/kit/Icon";

export function openSession(name: string, newTab: boolean): void {
  openSessionWith(currentApp(), name, newTab);
}

export function removeSession(app: AppContext, session: SessionView): void {
  removeSessionWith(app, session);
}

// ---- presentation ------------------------------------------------------------

/** Age of the current state, as the mod prints it: <1m, 12m, 3h, 2d. */
export function stateAge(session: SessionView, now: number): string {
  if (!session.runtime?.alive) return "";
  const since = Number(session.runtime.stateSince ?? 0n);
  if (since <= 0) return "";
  const seconds = Math.floor((now - since) / 1000);
  if (seconds < 0) return "";
  if (seconds < 60) return "<1m";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h`;
  return `${Math.floor(seconds / 86400)}d`;
}

/** Autostart, resume, host network, persistent /tmp. */
export function indicators(session: SessionView): string {
  const launch = session.launch;
  if (!launch) return "";
  return (launch.autostart ? "a" : "") + (launch.autoResume ? "r" : "")
    + (launch.network === "host" ? "h" : "") + (launch.persistentTmp ? "t" : "");
}

/** Summary line: the fixed label, else the terminal title while running. */
function summary(session: SessionView): string {
  if (session.label.trim()) return session.label.trim();
  if (!session.runtime?.alive) return "";
  return (session.runtime.title ?? "").trim();
}

const stateNames = { down: "down", idle: "idle", working: "working" } as const;

// One shared minute clock keeps every age label current without per-row timers.
const [now, setNow] = createSignal(Date.now());
let clockStarted = false;
function useMinuteClock(): () => number {
  if (!clockStarted) {
    clockStarted = true;
    setInterval(() => setNow(Date.now()), 30_000);
  }
  return now;
}

// ---- menus -------------------------------------------------------------------

function projectMenu(app: AppContext, node: ProjectNode, x: number, y: number): void {
  const entry = app.services.projects.catalog.value.get()?.find(({ project }) => project.name === node.project);
  if (!entry) return;
  const sessions = app.services.sessions.catalog.value.get() ?? [];
  const configured = sessions.filter((s) => s.project === node.project && !s.ephemeral && !s.host).length;
  const worktrees = entry.worktrees.filter((tree) => tree.id !== "main").length;
  const blockers = [
    configured ? `${configured} configured session${configured === 1 ? "" : "s"}` : "",
    worktrees ? `${worktrees} worktree${worktrees === 1 ? "" : "s"}` : "",
  ].filter(Boolean);
  const items: MenuItem[] = [
    { label: "Edit", run: () => editProject(entry.project) },
    { label: "Worktrees", run: () => editProject(entry.project, undefined, "worktrees") },
    { label: "Duplicate", run: () => editProject(entry.project, undefined, "general", true) },
    { label: "Terminal (host)", run: () => openHostShell(app, node.project) },
    { label: "Spawn worker", run: () => openWorkerDialog(node.project) },
    { separator: true, label: "" },
    {
      label: blockers.length ? `Delete (${blockers.join(", ")})` : "Delete",
      disabled: blockers.length > 0,
      danger: true,
      run: () => deleteProjectDialog(entry.project),
    },
  ];
  openMenu(x, y, items);
}

// ---- tree --------------------------------------------------------------------

/** Pane ids showing each session's terminal. */
function terminalPanes(app: AppContext, name: string): string[] {
  const layout = app.workspace.layout.get();
  if (!layout) return [];
  return groups(layout).flatMap(({ panes }) =>
    panes.filter((pane) => pane.view === "terminal" && pane.props.session === name).map(({ id }) => id));
}

export function AgentsTree() {
  const app = useApp();
  const catalog = app.services.sessions.catalog;
  const sessions = useValue(catalog.value);
  const projects = useValue(app.services.projects.catalog.value);
  const projectFilter = useValue(app.services.projects.projectFilter);
  const error = useValue(catalog.error);
  const loading = useValue(catalog.loading);
  const layout = useValue(app.workspace.layout);
  const focusedPane = useValue(app.workspace.focused);
  const layers = useValue(app.services.preferences.layers);
  const clock = useMinuteClock();
  const [cursor, setCursor] = createSignal<string>();

  const tree = createMemo(() => {
    sessions();
    projects();
    projectFilter();
    layers();
    return workspaceTree(layout(), app.sidebar.agentInput());
  });
  const openSessions = createMemo(() => {
    const names = new Set<string>();
    const root = layout();
    if (root) for (const { panes } of groups(root)) for (const pane of panes) {
      if (pane.view === "terminal" && pane.props.session) names.add(pane.props.session);
    }
    return names;
  });
  const folded = createMemo(() => foldedIds(layers().device));
  const rows = createMemo(() => flatten(tree(), folded()));
  const projectIds = createMemo(() => tree().flatMap((node) => node.kind === "project" || node.kind === "section" ? [node.id] : []));
  const allFolded = () => projectIds().length > 0 && projectIds().every((id) => folded().has(id));

  const current = () => {
    layout();
    focusedPane();
    return app.sidebar.focusedSession();
  };
  /** Keyboard target: the moved cursor, else the focused pane's row. */
  const target = (): FlatRow | undefined => {
    const focusedId = focusedPane();
    const id = cursor() ?? (current() ? `session:${current()}` : focusedId ? `pane:${focusedId}` : undefined);
    return rows().find(({ node }) => node.id === id) ?? rows()[0];
  };

  const toggleFold = (node: ProjectNode | SessionNode | SectionNode) => setFolded(app.services.preferences, [node.id], !folded().has(node.id));
  const sessionOf = (row: FlatRow | undefined) => row?.node.kind === "session" ? row.node.session : undefined;

  const move = (step: number) => {
    const list = rows();
    if (!list.length) return;
    const index = list.findIndex(({ node }) => node.id === target()?.node.id);
    const next = list[Math.max(0, Math.min(list.length - 1, index + step))]!;
    setCursor(next.node.id);
    document.getElementById(rowDomId(next.node.id))?.scrollIntoView({ block: "nearest" });
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const row = target();
    switch (event.key) {
      case "ArrowDown": move(1); break;
      case "ArrowUp": move(-1); break;
      case "Home": move(-Infinity); break;
      case "End": move(Infinity); break;
      case "ArrowLeft":
      case "ArrowRight":
        if ((row?.node.kind === "project" || row?.node.kind === "section")
          && folded().has(row.node.id) !== (event.key === "ArrowLeft")) toggleFold(row.node);
        break;
      case "Enter":
        if (row?.node.kind === "project" || row?.node.kind === "section") toggleFold(row.node);
        else if (row?.node.kind === "session") openSession(row.node.name, false);
        else if (row?.node.kind === "view") app.workspace.focus(row.node.paneId);
        break;
      default: {
        if (row?.node.kind === "view") {
          if (event.key !== "Delete") return;
          app.workspace.close(row.node.paneId);
          break;
        }
        const session = sessionOf(row);
        if (!session || !runSessionKey(app, session, event.key)) return;
      }
    }
    event.preventDefault();
    event.stopPropagation();
  };

  let list!: HTMLUListElement;
  onSettled(() => {
    // Keep the keyboard cursor in step with pane focus, like the mod's selection.
    const offFocus = app.workspace.focused.subscribe(() => setCursor(undefined));
    const offTree = app.workspace.treeFocusRequest.subscribe(() => list.focus());
    return () => { offFocus(); offTree(); };
  });

  return (
    <div class="agent-sidebar tree-sidebar">
      <header class="tree-title">
        <span>Workspace</span>
        <span class="tree-title-actions">
          <button type="button" class="tree-title-button" disabled={projectIds().length === 0}
            title={allFolded() ? "Unfold all" : "Fold all"} aria-label={allFolded() ? "Unfold all" : "Fold all"}
            onClick={() => setFolded(app.services.preferences, projectIds(), !allFolded())}><Icon slot={allFolded() ? "expand_all" : "collapse_all"} /></button>
          <button type="button" class="tree-title-button" title="Agent trash" aria-label="Trash" onClick={openTrashDialog}><Icon slot="trash" /></button>
        </span>
      </header>
      <Status busy={loading() && !sessions()} error={error()} />
      <Show when={sessions() && rows().length === 0}>
        <p class="agent-empty">No sessions</p>
      </Show>
      <ul ref={list} class="node-tree" role="tree" aria-label="Agents" tabindex="0"
        aria-activedescendant={target() ? rowDomId(target()!.node.id) : undefined}
        onKeyDown={onKeyDown}>
        <For each={rows()} keyed={(row) => row.node.id}>{(row) => (
          <Switch>
            <Match when={row().node.kind === "project"}>
              <ProjectHead row={row()} node={row().node as ProjectNode}
                cursor={target()?.node.id === row().node.id}
                onToggle={() => { setCursor(row().node.id); toggleFold(row().node as ProjectNode); }} />
            </Match>
            <Match when={row().node.kind === "section"}>
              <SectionHead row={row()} node={row().node as SectionNode}
                cursor={target()?.node.id === row().node.id}
                onToggle={() => { setCursor(row().node.id); toggleFold(row().node as SectionNode); }} />
            </Match>
            <Match when={row().node.kind === "view"}>
              <ViewRow node={row().node as ViewNode} current={focusedPane() === (row().node as ViewNode).paneId}
                cursor={target()?.node.id === row().node.id} onPick={() => setCursor(row().node.id)} />
            </Match>
            <Match when={row().node.kind === "session"}>
              <SessionRow row={row()} node={row().node as SessionNode} now={clock()}
                open={openSessions().has((row().node as SessionNode).name)}
                selected={current() === (row().node as SessionNode).name}
                cursor={target()?.node.id === row().node.id}
                indicators={layers().device.agentIndicators !== false}
                onPick={() => setCursor(row().node.id)} />
            </Match>
          </Switch>
        )}</For>
      </ul>
    </div>
  );
}

const rowDomId = (id: string) => `tree-row-${id.replace(/[^A-Za-z0-9_-]/g, (c) => `_${c.charCodeAt(0).toString(16)}`)}`;

function ProjectHead(props: { row: FlatRow; node: ProjectNode; cursor: boolean; onToggle: () => void }) {
  const app = useApp();
  const label = () => props.node.project || "no project";
  return (
    <li id={rowDomId(props.node.id)} role="treeitem" aria-expanded={props.row.folded ? "false" : "true"}
      class={["tree-head", { cursor: props.cursor }]}
      title={props.node.project ? `${label()}\n\nClick to fold, right-click for the project.` : "Workers whose project has gone.\n\nClick to fold."}
      onClick={props.onToggle}
      onContextMenu={(event) => {
        event.preventDefault();
        if (props.node.project) projectMenu(app, props.node, event.clientX, event.clientY);
      }}>
      <span class="tree-arrow" aria-hidden="true"><Icon slot={props.row.folded ? "chevron_right" : "chevron_down"} /></span>
      <span class="tree-head-label">{label()}</span>
      <span class="tree-head-count" title={`${props.node.active} working of ${props.node.total} agents`}>
        {props.node.active}/{props.node.total}
      </span>
    </li>
  );
}

function SessionRow(props: {
  row: FlatRow; node: SessionNode; now: number; open: boolean; selected: boolean; cursor: boolean;
  indicators: boolean; onPick: () => void;
}) {
  const app = useApp();
  const session = () => props.node.session;
  const state = () => visibleAgentState(session());
  const age = () => stateAge(session(), props.now);
  const name = () => session().name + (session().worktreeName ? ` · ${session().worktreeName}` : "");
  const menu = (x: number, y: number) => openMenu(x, y, sessionMenuItems(app, session()));
  const hostTone = () => !session().runtime?.alive ? "down" : session().runtime?.processRunning ? "busy" : "quiet";

  return (
    <li id={rowDomId(props.node.id)} role="treeitem" aria-selected={props.selected ? "true" : "false"}
      data-session={session().name}
      class={["tree-row", `role-${props.node.role}`, state(), { open: props.open, selected: props.selected, cursor: props.cursor }]}
      style={{ "--depth": String(props.row.depth) }}
      onClick={(event) => { props.onPick(); openSession(session().name, event.ctrlKey || event.metaKey); }}
      draggable="true"
      onDragStart={(event) => {
        // An open session moves its pane; a closed one opens where it is dropped.
        const pane = terminalPanes(app, session().name)[0];
        if (pane) event.dataTransfer?.setData(PANE_MIME, pane);
        else event.dataTransfer?.setData(SESSION_MIME, session().name);
      }}
      onMouseDown={(event) => { if (event.button === 1) event.preventDefault(); }}
      onAuxClick={(event) => {
        if (event.button !== 1) return;
        // Like closing a tab: middle-click closes the session's panes, the session keeps running.
        const panes = terminalPanes(app, session().name);
        if (panes.length) panes.forEach((id) => app.workspace.close(id));
        else openSession(session().name, true);
      }}
      onContextMenu={(event) => { event.preventDefault(); props.onPick(); menu(event.clientX, event.clientY); }}>
      <Switch>
        <Match when={props.node.role === "agent"}>
          <span class={["tree-badge", state()]} title={stateNames[state()]} aria-label={stateNames[state()]} />
          <span class="tree-text">
            <span class="tree-line">
              <span class="tree-name">{name()}</span>
              <Show when={session().runtime?.bell}>
                <span class="agent-attention" title="Terminal bell" role="img" aria-label="Terminal bell"><Icon slot="bell" /></span>
              </Show>
              <Show when={age()}>
                <span class="tree-age" title={`${stateNames[state()]} for ${age()}`}>{age()}</span>
              </Show>
            </span>
            <span class="tree-line tree-sub">
              <span class="tree-summary" title={summary(session())}>{summary(session())}</span>
              <Show when={props.indicators && indicators(session())}>
                <span class="tree-indicators" title={"[a]utostart\n[r]esume on start\n[h]ost networking\n[t]mp persistent"}>
                  {indicators(session())}
                </span>
              </Show>
            </span>
          </span>
        </Match>
        <Match when={props.node.role === "worker"}>
          <span class="tree-mark" title="Task worker session"><Icon slot="person" /></span>
          <span class="tree-line tree-text" title={session().worker?.taskId ? `Worker task ${session().worker!.taskId}\nParent: ${session().worker!.parent}` : undefined}>
            <span class="tree-name">{name()}</span>
            <Show when={age()}><span class="tree-age" title={`${stateNames[state()]} for ${age()}`}>{age()}</span></Show>
          </span>
        </Match>
        <Match when={true}>
          <span class={["tree-mark", { host: session().host }]} title={session().host ? (session().project ? `Host session in ${session().project}` : "Host session") : "Errand"}>
            <Icon slot={session().host ? "terminal" : "agents"} />
          </span>
          <span class="tree-line tree-text">
            <span class={["tree-name", session().host ? hostTone() : ""]}>{summary(session()) || session().name}</span>
            <Show when={summary(session()) && summary(session()) !== session().name}>
              <span class="tree-context">{session().name}</span>
            </Show>
            <Show when={session().runtime?.bell}>
              <span class="agent-attention" title="Terminal bell" role="img" aria-label="Terminal bell"><Icon slot="bell" /></span>
            </Show>
          </span>
        </Match>
      </Switch>
      <button type="button" class="agent-more" aria-label={`Actions for ${session().name}`}
        onClick={(event) => {
          event.stopPropagation();
          props.onPick();
          const anchor = event.currentTarget.getBoundingClientRect();
          menu(anchor.left, anchor.bottom);
        }}><Icon slot="ellipsis" /></button>
    </li>
  );
}

function SectionHead(props: { row: FlatRow; node: SectionNode; cursor: boolean; onToggle: () => void }) {
  return (
    <li id={rowDomId(props.node.id)} role="treeitem" aria-expanded={props.row.folded ? "false" : "true"}
      class={["tree-head", "tree-section", { cursor: props.cursor }]}
      title="Open panes other than terminals. Click to fold (F9)." onClick={props.onToggle}>
      <span class="tree-arrow" aria-hidden="true"><Icon slot={props.row.folded ? "chevron_right" : "chevron_down"} /></span>
      <span class="tree-head-label">{props.node.label}</span>
      <span class="tree-head-count">{props.node.children.length}</span>
    </li>
  );
}

function ViewRow(props: { node: ViewNode; current: boolean; cursor: boolean; onPick: () => void }) {
  const app = useApp();
  const scopes = useValue(app.services.projects.scopes);
  const definition = () => viewDefinition(props.node.view);
  const title = () => definition()?.title(props.node.props) ?? props.node.view;
  const preview = () => props.node.collection !== null && !props.node.pinned;
  /** Native readers and host pager/editor terminals name a checkout file. */
  const isFileView = () => props.node.view === "reader" || (props.node.view === "terminal" && !!props.node.props.reader);
  const context = () => {
    if (!isFileView()) return "";
    return scopes().find(({ key }) => key === props.node.props.scope)?.label ?? "";
  };
  const menu = (x: number, y: number) => {
    const scope = scopes().find(({ key }) => key === props.node.props.scope);
    if (isFileView() && scope && props.node.props.path) {
      const line = Number(props.node.props.line) || undefined;
      const collection = props.node.collection === "search" ? "search" : "files";
      // A native Markdown preview offers its source in the pager.
      const nativeSource = props.node.view === "reader";
      openMenu(x, y, readerRowMenu(app, { scope, path: props.node.props.path }, { line, collection, nativeSource }));
      return;
    }
    openMenu(x, y, [
      { label: "Show", run: () => app.workspace.focus(props.node.paneId) },
      ...(props.node.collection ? [{ label: "Keep open", disabled: props.node.pinned, run: () => pinFileView(app, props.node.paneId) }] : []),
      { label: "Close", run: () => app.workspace.close(props.node.paneId) },
    ]);
  };
  return (
    <li id={rowDomId(props.node.id)} role="treeitem" data-pane={props.node.paneId}
      class={["tree-row", "role-view", { preview: preview(), shown: props.node.shown, current: props.current, cursor: props.cursor }]}
      title={`${definition()?.tooltip?.(props.node.props) ?? title()}${props.node.collection ? props.node.pinned
        ? "\n\nPinned. Middle-click to close."
        : "\n\nPreview. Double-click to keep it open. Middle-click to close." : ""}`}
      onClick={() => { props.onPick(); app.workspace.focus(props.node.paneId); }}
      onDblClick={() => { if (props.node.collection) pinFileView(app, props.node.paneId); }}
      draggable="true"
      onDragStart={(event) => event.dataTransfer?.setData(PANE_MIME, props.node.paneId)}
      onMouseDown={(event) => { if (event.button === 1) event.preventDefault(); }}
      onAuxClick={(event) => { if (event.button === 1) app.workspace.close(props.node.paneId); }}
      onContextMenu={(event) => { event.preventDefault(); props.onPick(); menu(event.clientX, event.clientY); }}>
      <span class="tree-mark" aria-hidden="true"><Icon slot={definition()?.icon ?? "dot"} /></span>
      <span class="tree-line tree-text">
        <span class="tree-name">{title()}</span>
        <Show when={context()}><span class="tree-context">{context()}</span></Show>
      </span>
      <button type="button" class="agent-more" aria-label={`Close ${title()}`}
        onClick={(event) => { event.stopPropagation(); app.workspace.close(props.node.paneId); }}><Icon slot="cross" /></button>
    </li>
  );
}
