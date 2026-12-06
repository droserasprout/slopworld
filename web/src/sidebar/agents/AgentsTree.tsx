//! Workspace tree: the always-on sidebar pane holding every session and open pane
//! (F1 focuses it). Terminals are
//! session rows, every other pane is a row in the Open section. Tree policy owns
//! grouping; sessionActions owns the row menu, stopped grid and sidebar keys.

import { createEffect, createMemo, createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import { visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { Status } from "../../ui/kit/Fields";
import { type MenuItem, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import { openHostShell } from "../../views/agents/SessionDialogs";
import {
  confirmStop,
  openSession as openSessionWith,
  removeSession,
  sessionMenuItems,
} from "../../views/agents/sessionActions";
import { runSessionAction } from "../../views/agents/sessionUi";
import { openWorkerDialog } from "../../views/agents/TaskDialogs";
import { readerRowMenu } from "../../views/files/FileMenu";
import { deleteProjectDialog, editProject } from "../../views/projects/ProjectsView";
import { readerStatus, soleMainCheckout } from "../../views/readers/readerStatus";
import { pinFileView } from "../../views/readers/targets";
import { viewDefinition } from "../../views/registry";
import { PANE_MIME, SESSION_MIME } from "../../workspace/drag";
import { groups } from "../../workspace/layout";
import { ProjectFilterButton } from "../ProjectFilterButton";
import { TabAction } from "../TabAction";
import { foldedIds, setFolded } from "../tree/folds";
import {
  type FlatRow,
  flatten,
  type ProjectNode,
  type SectionNode,
  type SessionNode,
  type ViewNode,
} from "../tree/nodes";
import { workspaceTree } from "../tree/policy";
import { allStatuses, parseAgentStatus, processName, rowSummary } from "./agentModel";
import { statusChoices } from "./statusChoices";
import "./agents-tree.css";
import { AgentFace } from "../../ui/faces/AgentFace";
import { Icon } from "../../ui/kit/Icon";

export function openSession(name: string, newTab: boolean): void {
  openSessionWith(currentApp(), name, newTab);
}

// ---- presentation ------------------------------------------------------------

/** Age of the current state: <1m, 12m, 3h, 2d. */
function stateAge(session: SessionView, now: number): string {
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
function indicators(session: SessionView): string {
  const launch = session.launch;
  if (!launch) return "";
  return (
    (launch.autostart ? "a" : "") +
    (launch.autoResume ? "r" : "") +
    (launch.network === "host" ? "h" : "") +
    (launch.persistentTmp ? "t" : "")
  );
}

const stateNames = { down: "down", idle: "idle", working: "working" } as const;

// One shared minute clock keeps every age label current without per-row timers.
// It runs while at least one tree is mounted.
const [now, setNow] = createSignal(Date.now());
let clockUsers = 0;
let clockTimer: ReturnType<typeof setInterval> | undefined;
function useMinuteClock(): () => number {
  onSettled(() => {
    if (clockUsers++ === 0) {
      setNow(Date.now());
      clockTimer = setInterval(() => setNow(Date.now()), 30_000);
    }
    return () => {
      if (--clockUsers === 0) clearInterval(clockTimer);
    };
  });
  return now;
}

// ---- menus -------------------------------------------------------------------

function projectMenu(app: AppContext, node: ProjectNode, x: number, y: number): void {
  const entry = app.services.projects.catalog.value.get()?.find(({ project }) => project.name === node.project);
  if (!entry) return;
  const sessions = app.services.sessions.list();
  const configured = sessions.filter((s) => s.project === node.project && !s.ephemeral && !s.host).length;
  const worktrees = entry.worktrees.filter((tree) => tree.id !== "main").length;
  const blockers = [
    configured ? `${configured} configured session${configured === 1 ? "" : "s"}` : "",
    worktrees ? `${worktrees} worktree${worktrees === 1 ? "" : "s"}` : "",
  ].filter(Boolean);
  const items: MenuItem[] = [
    { label: "Edit", run: () => editProject(entry.project) },
    { label: "Duplicate", run: () => editProject(entry.project, undefined, "general", true) },
    { label: "Terminal (host)", run: () => openHostShell(app, node.project) },
    { label: "Spawn worker", run: () => openWorkerDialog(node.project) },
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
    panes.filter((pane) => pane.view === "terminal" && pane.props.session === name).map(({ id }) => id),
  );
}

export function AgentsTree() {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const sessionsKnown = useValue(app.hub.sessionsKnown);
  const projects = useValue(app.services.projects.catalog.value);
  const projectFilter = useValue(app.services.projects.projectFilter);
  const checkoutChoices = useValue(app.services.projects.choices);
  const layout = useValue(app.workspace.layout);
  const focusedPane = useValue(app.workspace.focused);
  const layers = useValue(app.services.preferences.layers);
  const clock = useMinuteClock();
  const [cursor, setCursor] = createSignal<string>();

  const tree = createMemo(() => {
    sessions();
    projects();
    projectFilter();
    checkoutChoices();
    layers();
    return workspaceTree(layout(), app.sidebar.agentInput());
  });
  const openSessions = createMemo(() => {
    const names = new Set<string>();
    const root = layout();
    if (root)
      for (const { panes } of groups(root))
        for (const pane of panes) {
          if (pane.view === "terminal" && pane.props.session) names.add(pane.props.session);
        }
    return names;
  });
  const folded = createMemo(() => foldedIds(layers().device));
  const rows = createMemo(() => flatten(tree(), folded()));
  const projectIds = createMemo(() => tree().flatMap((node) => (node.kind === "project" ? [node.id] : [])));
  const allFolded = () => projectIds().length > 0 && projectIds().every((id) => folded().has(id));

  const current = () => {
    layout();
    focusedPane();
    return app.sidebar.focusedSession();
  };
  /** Keyboard target: the moved cursor, else the focused pane's row. Every row reads it. */
  const target = createMemo((): FlatRow | undefined => {
    const focusedId = focusedPane();
    const focused = current() ? `session:${current()}` : focusedId ? `pane:${focusedId}` : undefined;
    // A cursor whose row was removed or filtered out falls back to the focused pane,
    // so session keys never act on an unrelated first row.
    const find = (id: string | undefined) => (id === undefined ? undefined : rows().find(({ node }) => node.id === id));
    return find(cursor()) ?? find(focused) ?? rows()[0];
  });

  const toggleFold = (node: ProjectNode | SessionNode | SectionNode) =>
    setFolded(app.services.preferences, [node.id], !folded().has(node.id));
  const sessionOf = (row: FlatRow | undefined) => (row?.node.kind === "session" ? row.node.session : undefined);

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
      case "ArrowDown":
        move(1);
        break;
      case "ArrowUp":
        move(-1);
        break;
      case "Home":
        move(-Infinity);
        break;
      case "End":
        move(Infinity);
        break;
      case "ArrowLeft":
      case "ArrowRight":
        if (
          (row?.node.kind === "project" || row?.node.kind === "section") &&
          folded().has(row.node.id) !== (event.key === "ArrowLeft")
        )
          toggleFold(row.node);
        break;
      case "Enter":
        if (row?.node.kind === "project" || row?.node.kind === "section") toggleFold(row.node);
        else if (row?.node.kind === "session") openSession(row.node.name, false);
        else if (row?.node.kind === "view") showView(app, row.node);
        break;
      default: {
        if (row?.node.kind === "view") {
          if (event.key !== "Delete") return;
          dismissView(app, row.node);
          break;
        }
        // Session keys (T, S, R, E, D, L, Delete) are rebindable Agent commands
        // that the global router runs while the tree has focus.
        return;
      }
    }
    event.preventDefault();
    event.stopPropagation();
  };

  createEffect(
    () => sessionOf(target())?.name,
    (name) => {
      app.sidebar.treeSession.set(name);
    },
  );

  let list!: HTMLUListElement;
  onSettled(() => {
    // Keep the keyboard cursor in step with pane focus.
    const offFocus = app.workspace.focused.subscribe(() => setCursor(undefined));
    const offTree = app.workspace.treeFocusRequest.subscribe(() => list.focus());
    return () => {
      offFocus();
      offTree();
    };
  });

  return (
    <div class="agent-sidebar tree-sidebar">
      <header class="tree-title">
        <ProjectFilterButton />
        <span class="tree-title-actions">
          <TabAction
            icon="filter"
            tip="Filter agents by status."
            active={parseAgentStatus(layers().device.sidebarAgentStatus) !== allStatuses}
            reset={() => app.services.preferences.set("device", "sidebarAgentStatus", "all")}
            run={(anchor) => openMenuUnder(anchor, () => statusChoices(app.services.preferences))}
          />
          <button
            type="button"
            class="tree-title-button"
            disabled={projectIds().length === 0}
            title={allFolded() ? "Unfold all" : "Fold all"}
            aria-label={allFolded() ? "Unfold all" : "Fold all"}
            onClick={() => setFolded(app.services.preferences, projectIds(), !allFolded())}
          >
            <Icon slot={allFolded() ? "expand_all" : "collapse_all"} />
          </button>
        </span>
      </header>
      <Status busy={!sessionsKnown()} />
      <Show when={sessionsKnown() && rows().length === 0}>
        <p class="agent-empty">No sessions</p>
      </Show>
      <ul
        ref={list}
        class="node-tree"
        role="tree"
        aria-label="Agents"
        tabindex="0"
        aria-activedescendant={target() ? rowDomId(target()!.node.id) : undefined}
        onKeyDown={onKeyDown}
      >
        <For each={rows()} keyed={(row) => row.node.id}>
          {(row) => (
            <Switch>
              <Match when={row().node.kind === "project"}>
                <ProjectHead
                  row={row()}
                  node={row().node as ProjectNode}
                  cursor={target()?.node.id === row().node.id}
                  onToggle={() => {
                    setCursor(row().node.id);
                    toggleFold(row().node as ProjectNode);
                  }}
                />
              </Match>
              <Match when={row().node.kind === "section"}>
                <SectionHead
                  row={row()}
                  node={row().node as SectionNode}
                  cursor={target()?.node.id === row().node.id}
                  onToggle={() => {
                    setCursor(row().node.id);
                    toggleFold(row().node as SectionNode);
                  }}
                />
              </Match>
              <Match when={row().node.kind === "view"}>
                <ViewRow
                  node={row().node as ViewNode}
                  current={focusedPane() === (row().node as ViewNode).paneId}
                  cursor={target()?.node.id === row().node.id}
                  onPick={() => setCursor(row().node.id)}
                />
              </Match>
              <Match when={row().node.kind === "session"}>
                <SessionRow
                  row={row()}
                  node={row().node as SessionNode}
                  now={clock()}
                  open={openSessions().has((row().node as SessionNode).name)}
                  selected={current() === (row().node as SessionNode).name}
                  cursor={target()?.node.id === row().node.id}
                  indicators={layers().device.agentIndicators !== false}
                  onPick={() => setCursor(row().node.id)}
                />
              </Match>
            </Switch>
          )}
        </For>
      </ul>
    </div>
  );
}

const rowDomId = (id: string) => `tree-row-${id.replace(/[^A-Za-z0-9_-]/g, (c) => `_${c.charCodeAt(0).toString(16)}`)}`;

function ProjectHead(props: { row: FlatRow; node: ProjectNode; cursor: boolean; onToggle: () => void }) {
  const app = useApp();
  const label = () => props.node.project || "no project";
  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      aria-expanded={props.row.folded ? "false" : "true"}
      class={["tree-head", { cursor: props.cursor }]}
      title={
        props.node.project
          ? `${label()}\n\nClick to fold, right-click for the project.`
          : "Workers whose project has gone.\n\nClick to fold."
      }
      onClick={props.onToggle}
      onContextMenu={(event) => {
        event.preventDefault();
        if (props.node.project) projectMenu(app, props.node, event.clientX, event.clientY);
      }}
    >
      <span class="tree-arrow" aria-hidden="true">
        <Icon slot={props.row.folded ? "chevron_right" : "chevron_down"} />
      </span>
      <span class="tree-head-label">{label()}</span>
      <span class="tree-head-count" title={`${props.node.active} working of ${props.node.total} agents`}>
        {props.node.active}/{props.node.total}
      </span>
    </li>
  );
}

function SessionRow(props: {
  row: FlatRow;
  node: SessionNode;
  now: number;
  open: boolean;
  selected: boolean;
  cursor: boolean;
  indicators: boolean;
  onPick: () => void;
}) {
  const app = useApp();
  const health = useValue(app.hub.health);
  const session = () => props.node.session;
  const summary = () => rowSummary(session(), health()?.hostname ?? "");
  const title = () => summary() || session().name;
  const context = () => processName(session());
  const state = () => visibleAgentState(session());
  const age = () => stateAge(session(), props.now);
  const name = () => session().name + (session().worktreeName ? ` · ${session().worktreeName}` : "");
  const menu = (x: number, y: number) => openMenu(x, y, sessionMenuItems(app, session()));
  const hostTone = () => (!session().runtime?.alive ? "down" : session().runtime?.processRunning ? "busy" : "quiet");

  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      aria-selected={props.selected ? "true" : "false"}
      data-session={session().name}
      aria-level={props.row.depth + (session().project ? 2 : 1)}
      class={[
        "tree-row",
        `role-${props.node.role}`,
        state(),
        { open: props.open, selected: props.selected, cursor: props.cursor },
      ]}
      style={{ "--depth": String(props.row.depth) }}
      onClick={() => {
        props.onPick();
        openSession(session().name, false);
      }}
      draggable="true"
      onDragStart={(event) => {
        // An open session moves its pane; a closed one opens where it is dropped.
        const pane = terminalPanes(app, session().name)[0];
        if (pane) event.dataTransfer?.setData(PANE_MIME, pane);
        else event.dataTransfer?.setData(SESSION_MIME, session().name);
      }}
      onMouseDown={(event) => {
        if (event.button === 1) event.preventDefault();
      }}
      onAuxClick={(event) => {
        if (event.button !== 1) return;
        if (session().runtime?.alive) confirmStop(app, session());
        else removeSession(app, session());
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        props.onPick();
        menu(event.clientX, event.clientY);
      }}
    >
      <Switch>
        <Match when={props.node.role === "agent"}>
          <span class={["tree-badge", state()]} title={stateNames[state()]} aria-label={stateNames[state()]}>
            <AgentFace seed={session().id || session().name} />
          </span>
          <span class="tree-text">
            <span class="tree-line">
              <span class="tree-name">{name()}</span>
              <Show when={session().runtime?.bell}>
                <span class="agent-attention" title="Terminal bell" role="img" aria-label="Terminal bell">
                  <Icon slot="bell" />
                </span>
              </Show>
              <Show when={age()}>
                <span class="tree-age" title={`${stateNames[state()]} for ${age()}`}>
                  {age()}
                </span>
              </Show>
            </span>
            <span class="tree-line tree-sub">
              <span class="tree-summary" title={summary()}>
                {summary()}
              </span>
              <Show when={props.indicators && indicators(session())}>
                <span
                  class="tree-indicators"
                  title={"[a]utostart\n[r]esume on start\n[h]ost networking\n[t]mp persistent"}
                >
                  {indicators(session())}
                </span>
              </Show>
            </span>
          </span>
        </Match>
        <Match when={props.node.role === "worker"}>
          <span class="tree-mark" title="Task worker session">
            <Icon slot="agents" />
          </span>
          <span
            class="tree-line tree-text"
            title={
              session().worker?.taskId
                ? `Worker task ${session().worker!.taskId}\nParent: ${session().worker!.parent}`
                : undefined
            }
          >
            <span class="tree-name">{name()}</span>
            <Show when={age()}>
              <span class="tree-age" title={`${stateNames[state()]} for ${age()}`}>
                {age()}
              </span>
            </Show>
          </span>
        </Match>
        <Match when={true}>
          <span
            class={["tree-mark", { host: session().host }]}
            title={
              session().host ? (session().project ? `Host session in ${session().project}` : "Host session") : "Errand"
            }
          >
            <Icon slot={session().host ? "terminal" : "agents"} />
          </span>
          <span class="tree-line tree-text">
            <span class={["tree-name", session().host ? hostTone() : ""]}>{title()}</span>
            <Show when={context() !== title()}>
              <span class="tree-context">{context()}</span>
            </Show>
            <Show when={session().runtime?.bell}>
              <span class="agent-attention" title="Terminal bell" role="img" aria-label="Terminal bell">
                <Icon slot="bell" />
              </span>
            </Show>
          </span>
        </Match>
      </Switch>
      <button
        type="button"
        class="agent-more"
        aria-label={`Actions for ${session().name}`}
        onClick={(event) => {
          event.stopPropagation();
          props.onPick();
          const anchor = event.currentTarget.getBoundingClientRect();
          menu(anchor.left, anchor.bottom);
        }}
      >
        <Icon slot="ellipsis" />
      </button>
    </li>
  );
}

function SectionHead(props: { row: FlatRow; node: SectionNode; cursor: boolean; onToggle: () => void }) {
  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      aria-expanded={props.row.folded ? "false" : "true"}
      class={["tree-head", "tree-section", { cursor: props.cursor }]}
      title="Open panes other than terminals. Click to fold (F9)."
      onClick={props.onToggle}
    >
      <span class="tree-arrow" aria-hidden="true">
        <Icon slot={props.row.folded ? "chevron_right" : "chevron_down"} />
      </span>
      <span class="tree-head-label">{props.node.label}</span>
      <span class="tree-head-count">{props.node.children.length}</span>
    </li>
  );
}

/** An editor outlives its pane and holds unsaved work: it ends only through Stop editor's confirmation. */
function isEditor(node: ViewNode): boolean {
  return node.view === "terminal" && node.props.intent === "edit";
}

/** Focus a row's pane; an editor listed without one gets a new pane on its session. */
function showView(app: AppContext, node: ViewNode): void {
  if (node.paneId) app.workspace.focus(node.paneId);
  else app.workspace.open(node.view, { ...node.props });
}

/** Close a pane; an editor instead asks to stop its session. */
function dismissView(app: AppContext, node: ViewNode): void {
  if (isEditor(node)) {
    const session = app.hub.sessions.get().find(({ name }) => name === node.props.session);
    if (session?.runtime?.alive) confirmStopEditor(app, session, node.props.path || node.props.session || "");
  } else if (node.paneId) app.workspace.close(node.paneId);
}

function confirmStopEditor(app: AppContext, session: SessionView, file: string): void {
  confirmDialog(
    `Stop editor for '${file}'? Unsaved work will be lost.`,
    () => runSessionAction(app, session, "stop"),
    true,
  );
}

/** A file or pane row's menu, also opened from the top bar. */
export function viewMenuItems(app: AppContext, node: ViewNode, title: string): MenuItem[] {
  const editor = isEditor(node);
  const preview = node.collection !== null && !node.pinned;
  const dismiss = () => dismissView(app, node);
  const scope = app.services.projects.knownScopes.get().find(({ key }) => key === node.props.scope);
  const isFileView = node.view === "reader" || (node.view === "terminal" && !!node.props.reader);
  /** Session controls after the file actions. */
  const sessionTail = (): MenuItem[] => {
    if (!editor) {
      return [
        ...(preview ? [{ label: "Keep open", run: () => pinFileView(app, node.paneId) }] : []),
        { label: "Close", run: dismiss },
      ];
    }
    const session = app.hub.sessions.get().find(({ name }) => name === node.props.session);
    const items: MenuItem[] = [{ label: "Terminal", run: () => showView(app, node) }];
    if (!session) return items;
    if (session.runtime?.alive) {
      items.push({ label: "Stop editor", run: () => confirmStopEditor(app, session, node.props.path || title) });
    } else items.push({ label: "Start", run: () => runSessionAction(app, session, "start") });
    return items;
  };
  if (isFileView && scope && node.props.path) {
    const line = Number(node.props.line) || undefined;
    const collection = node.collection === "search" ? "search" : "files";
    // A native Markdown preview offers its source in the pager.
    const nativeSource = node.view === "reader";
    const items = readerRowMenu(app, { scope, path: node.props.path }, { line, collection, nativeSource });
    if (items.length) items.push({ label: "", separator: true });
    return [...items, ...sessionTail()];
  }
  return [
    { label: "Show", run: () => showView(app, node) },
    ...(node.collection
      ? [{ label: "Keep open", disabled: node.pinned, run: () => pinFileView(app, node.paneId) }]
      : []),
    { label: "Close", run: dismiss },
  ];
}

function ViewRow(props: { node: ViewNode; current: boolean; cursor: boolean; onPick: () => void }) {
  const app = useApp();
  const scopes = useValue(app.services.projects.knownScopes);
  const selected = useValue(app.services.projects.selected);
  const definition = () => viewDefinition(props.node.view);
  /** File readers name their file and show their action. */
  const reader = () => {
    const scope = scopes().find(({ key }) => key === props.node.props.scope);
    return readerStatus(props.node.view, props.node.props, {
      scope,
      soleMain: soleMainCheckout(scope, selected()),
      session: props.node.props.session,
    });
  };
  const title = () => reader()?.title ?? definition()?.title(props.node.props) ?? props.node.view;
  const preview = () => props.node.collection !== null && !props.node.pinned;
  /** Native readers and host pager/editor terminals name a checkout file. */
  const isFileView = () =>
    props.node.view === "reader" || (props.node.view === "terminal" && !!props.node.props.reader);
  const context = () => {
    if (!isFileView()) return "";
    return scopes().find(({ key }) => key === props.node.props.scope)?.label ?? "";
  };
  const editor = () => isEditor(props.node);
  const dismiss = () => dismissView(app, props.node);
  const menu = (x: number, y: number) => openMenu(x, y, viewMenuItems(app, props.node, title()));
  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      data-pane={props.node.paneId}
      class={[
        "tree-row",
        "role-view",
        reader() && `reader-${reader()!.action}`,
        { preview: preview(), shown: props.node.shown, current: props.current, cursor: props.cursor },
      ]}
      title={`${reader()?.tooltip ?? definition()?.tooltip?.(props.node.props) ?? title()}${
        editor()
          ? "\n\nEditor. Middle-click or Delete to stop it."
          : props.node.collection
            ? props.node.pinned
              ? "\n\nPinned. Middle-click to close."
              : "\n\nPreview. Double-click to keep it open. Middle-click to close."
            : ""
      }`}
      onClick={() => {
        props.onPick();
        showView(app, props.node);
      }}
      onDblClick={() => {
        if (props.node.collection && props.node.paneId) pinFileView(app, props.node.paneId);
      }}
      draggable={props.node.paneId ? "true" : "false"}
      onDragStart={(event) => event.dataTransfer?.setData(PANE_MIME, props.node.paneId)}
      onMouseDown={(event) => {
        if (event.button === 1) event.preventDefault();
      }}
      onAuxClick={(event) => {
        if (event.button === 1) dismiss();
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        props.onPick();
        menu(event.clientX, event.clientY);
      }}
    >
      <span class="tree-mark" aria-hidden="true">
        <Icon slot={reader()?.icon ?? definition()?.icon ?? "dot"} />
      </span>
      <span class="tree-line tree-text">
        <span class="tree-name">{title()}</span>
        <Show when={context()}>
          <span class="tree-context">{context()}</span>
        </Show>
      </span>
      <Show when={!editor()}>
        <button
          type="button"
          class="agent-more"
          aria-label={`Close ${title()}`}
          onClick={(event) => {
            event.stopPropagation();
            dismiss();
          }}
        >
          <Icon slot="cross" />
        </button>
      </Show>
    </li>
  );
}
