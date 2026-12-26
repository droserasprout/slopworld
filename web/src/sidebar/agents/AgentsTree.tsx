//! The agent list: every session by name and terminal title, grouped by project (F1 focuses
//! it), with a text filter. Files, screens and everything else live elsewhere. Tree policy owns
//! grouping; sessionActions owns the row menu, stopped grid and sidebar keys.

import { createEffect, createMemo, createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import { NEW_BUTTON_ID, openNewMenu } from "../../app/creation";
import { visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { useMinuteClock } from "../../ui/clock";
import { Status } from "../../ui/kit/Fields";
import { menuGroups, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { openHostShell } from "../../views/agents/SessionDialogs";
import {
  confirmStop,
  openSessionMenu,
  openSession as openSessionWith,
  removeSession,
} from "../../views/agents/sessionActions";
import { openWorkerDialog } from "../../views/agents/TaskDialogs";
import { openRun } from "../../views/inbox/links";
import { deleteProjectDialog, editProject } from "../../views/projects/ProjectsView";
import { PANE_MIME, SESSION_MIME } from "../../workspace/drag";
import { groups } from "../../workspace/layout";
import { pickFromSidebar, touchScreen } from "../floating";
import { ProjectFilterButton } from "../ProjectFilterButton";
import { TabAction } from "../TabAction";
import { setFolded } from "../tree/folds";
import {
  ATTENTION_SECTION,
  type FlatRow,
  flatten,
  type ProjectNode,
  type RunNode,
  type SectionNode,
  type SessionNode,
  sessionOrder,
  type TreeNode,
} from "../tree/nodes";
import { AttentionMark } from "./AttentionMark";
import { allStatuses, parseAgentStatus, processName, rowSummary, workersLine } from "./agentModel";
import { statusChoices } from "./statusChoices";
import "./agents-tree.css";
import { narrowScreen } from "../../platform/narrow";
import { SessionFace } from "../../ui/faces/SessionFace";
import { Icon } from "../../ui/kit/Icon";
import { HostChip } from "../../ui/topbar/HostChip";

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
  const items = menuGroups(
    [
      { label: "Terminal (host)", icon: "terminal", run: () => openHostShell(app, node.project) },
      { label: "Spawn worker", icon: "person", run: () => openWorkerDialog(node.project) },
    ],
    [
      { label: "Edit", icon: "edit", run: () => editProject(entry.project) },
      {
        label: "Duplicate",
        icon: "open_files",
        run: () => editProject(entry.project, undefined, "general", true),
      },
    ],
    [
      {
        label: blockers.length ? `Delete (${blockers.join(", ")})` : "Delete",
        icon: "trash",
        disabled: blockers.length > 0,
        danger: true,
        run: () => deleteProjectDialog(entry.project),
      },
    ],
  );
  openMenu(x, y, items, { sheet: () => <b>{node.project}</b> });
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
  const sessionsKnown = useValue(app.hub.sessionsKnown);
  const layout = useValue(app.workspace.layout);
  const focusedPane = useValue(app.workspace.focused);
  const layers = useValue(app.services.preferences.layers);
  const clock = useMinuteClock();
  const narrow = useValue(narrowScreen);
  const [cursor, setCursor] = createSignal<string>();

  const tree = useValue(app.sidebar.agentTree);
  const filter = useValue(app.sidebar.filter);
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
  const folded = useValue(app.sidebar.folds);
  const rows = createMemo(() => flatten(tree(), folded()));
  const projectIds = createMemo(() => tree().flatMap((node) => (node.kind === "project" ? [node.id] : [])));
  const allFolded = () => projectIds().length > 0 && projectIds().every((id) => folded().has(id));

  const current = () => {
    layout();
    focusedPane();
    return app.sidebar.focusedSession();
  };
  const target = createMemo((): FlatRow | undefined => {
    const focused = current() ? `session:${current()}` : undefined;
    // A cursor whose row is gone falls back to the focused pane, never the first row.
    const find = (id: string | undefined) => (id === undefined ? undefined : rows().find(({ node }) => node.id === id));
    return find(cursor()) ?? find(focused) ?? rows()[0];
  });

  const toggleFold = (node: TreeNode) => app.sidebar.toggleFold(node);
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
        // An agent or a run folds its workers; an empty project still folds.
        if (
          row &&
          (row.node.kind === "project" || row.node.children.length) &&
          row.folded !== (event.key === "ArrowLeft")
        )
          toggleFold(row.node);
        break;
      case "Enter":
        if (row?.node.kind === "project" || row?.node.kind === "section") toggleFold(row.node);
        else if (row?.node.kind === "session") {
          const { name } = row.node;
          pickFromSidebar(app, () => openSession(name, false));
        } else if (row?.node.kind === "run") {
          const { run } = row.node;
          pickFromSidebar(app, () => openRun(app, run));
        }
        break;
      default:
        // Session keys (T, S, R, E, D, L, Delete) are rebindable Agent commands
        // that the global router runs while the tree has focus.
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  };

  /** Enter opens the first match and clears the filter; Down moves into the list. */
  const onFilterKey = (event: KeyboardEvent) => {
    if (event.key === "Escape" && filter()) app.sidebar.filter.set("");
    else if (event.key === "ArrowDown") list.focus();
    else if (event.key === "Enter") {
      const [first] = sessionOrder(rows());
      if (!first) return;
      app.sidebar.filter.set("");
      pickFromSidebar(app, () => openSession(first, false));
    } else return;
    event.preventDefault();
  };

  createEffect(
    () => sessionOf(target())?.name,
    (name) => {
      app.sidebar.treeSession.set(name);
    },
  );

  let list!: HTMLUListElement;
  let filterField!: HTMLInputElement;
  onSettled(() => {
    // Keep the keyboard cursor in step with pane focus.
    const offFocus = app.workspace.focused.subscribe(() => setCursor(undefined));
    const offTree = app.workspace.treeFocusRequest.subscribe(() => list.focus());
    // On a narrow screen the list opens over the workspace, which then takes no input. Text
    // meant for the pane lands in the filter: on the list its letters would run agent commands.
    // F1 asks for the list itself, and its request came before the list was drawn.
    if (Date.now() - app.workspace.treeFocusRequest.get().at < 500) list.focus();
    else if (narrowScreen.get() && !touchScreen()) filterField.focus();
    return () => {
      offFocus();
      offTree();
    };
  });

  return (
    <div class="agent-sidebar tree-sidebar">
      <header class="tree-title">
        <input
          ref={filterField}
          class="input"
          type="search"
          aria-label="Filter agents"
          placeholder="Filter agents"
          spellcheck={false}
          autocomplete="off"
          value={filter()}
          onInput={(event) => app.sidebar.filter.set(event.currentTarget.value)}
          onKeyDown={onFilterKey}
        />
        <NewButton />
      </header>
      <div class="tree-filters">
        <ProjectFilterButton />
        <Show when={narrow()}>
          <HostChip />
        </Show>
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
      </div>
      <Status busy={!sessionsKnown()} />
      <Show when={sessionsKnown() && rows().length === 0}>
        <p class="agent-empty">{filter().trim() ? `No agent matches "${filter().trim()}"` : "No sessions"}</p>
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
              <Match when={row().node.kind === "run"}>
                <RunHead
                  row={row()}
                  node={row().node as RunNode}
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

/** The one button that creates; Alt+N opens the same menu. */
function NewButton() {
  const app = useApp();
  const chord = () => app.commands.keysFor("workspace.new")[0];
  return (
    <button
      type="button"
      id={NEW_BUTTON_ID}
      class="tree-new"
      aria-haspopup="menu"
      title={`New agent, worker, shell…${chord() ? ` (${chord()})` : ""}`}
      onClick={(event) => openNewMenu(app, event.currentTarget)}
    >
      <Icon slot="add" /> New
    </button>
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
      <Show when={props.node.project}>
        <button
          type="button"
          class="tree-head-new"
          tabindex="-1"
          aria-label={`New in ${label()}`}
          title={`New in ${label()}`}
          aria-haspopup="menu"
          onClick={(event) => {
            event.stopPropagation();
            openNewMenu(app, event.currentTarget, props.node.project);
          }}
        >
          <Icon slot="add" />
        </button>
      </Show>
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
  const listedTitles = useValue(app.hub.listedTitles);
  const session = () => props.node.session;
  const summary = () => rowSummary(session(), health()?.hostname ?? "", listedTitles().get(session().name));
  const title = () => summary() || session().name;
  const context = () => processName(session());
  const state = () => visibleAgentState(session());
  const age = () => stateAge(session(), props.now);
  const name = () => session().name + (session().worktreeName ? ` · ${session().worktreeName}` : "");
  const menu = (x: number, y: number) => openSessionMenu(app, session(), { x, y });
  const hostTone = () => (!session().runtime?.alive ? "down" : session().runtime?.processRunning ? "busy" : "quiet");

  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      aria-selected={props.selected ? "true" : "false"}
      aria-expanded={props.node.children.length ? (props.row.folded ? "false" : "true") : undefined}
      data-session={session().name}
      aria-level={props.row.depth + (session().project ? 2 : 1)}
      class={[
        "tree-row",
        `role-${props.node.role}`,
        state(),
        { open: props.open, selected: props.selected, cursor: props.cursor, nested: props.row.depth > 0 },
      ]}
      style={{ "--depth": String(props.row.depth) }}
      onClick={() => {
        props.onPick();
        // Clicking the focused agent toggles back to the previous one.
        pickFromSidebar(app, () => openSession(app.sidebar.pickSession(session().name), false));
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
        <Match when={props.node.role === "agent" || props.node.role === "worker"}>
          <span class={["tree-badge", state()]} title={stateNames[state()]} aria-label={stateNames[state()]}>
            <SessionFace session={session()} />
          </span>
          <span
            class="tree-text"
            title={
              session().worker?.taskId
                ? `Worker task ${session().worker!.taskId}\nParent: ${session().worker!.parent}`
                : undefined
            }
          >
            <span class="tree-line">
              <span class="tree-name">{name()}</span>
              <AttentionMark session={session()} />
              <Show when={age()}>
                <span class="tree-age" title={`${stateNames[state()]} for ${age()}`}>
                  {age()}
                </span>
              </Show>
            </span>
            <Show when={props.node.role === "agent" || summary()}>
              <span class="tree-line tree-sub">
                <span class="tree-summary" title={summary()}>
                  {summary()}
                </span>
                <Show when={props.indicators && props.node.role === "agent" && indicators(session())}>
                  <span
                    class="tree-indicators"
                    title={"[a]utostart\n[r]esume on start\n[h]ost networking\n[t]mp persistent"}
                  >
                    {indicators(session())}
                  </span>
                </Show>
              </span>
            </Show>
            <WorkersLine row={props.row} node={props.node} />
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
            <AttentionMark session={session()} />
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
      class={[
        "tree-head",
        "tree-section",
        props.node.id === ATTENTION_SECTION ? "tree-attention" : "tree-stopped",
        { cursor: props.cursor },
      ]}
      title={
        props.node.id === ATTENTION_SECTION
          ? "Agents with a question or a notice you have not seen."
          : "Stopped agents of this project. Click to show or hide them."
      }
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

/** A row's workers in one line, by state; a click shows or folds their rows. */
function WorkersLine(props: { row: FlatRow; node: SessionNode | RunNode }) {
  const app = useApp();
  const workers = () => props.node.children.map(({ session }) => session);
  return (
    <Show when={workers().length}>
      <button
        type="button"
        class="tree-workers"
        tabindex="-1"
        title={workers()
          .map((worker) => `${worker.name}: ${stateNames[visibleAgentState(worker)]}`)
          .join("\n")}
        onClick={(event) => {
          event.stopPropagation();
          app.sidebar.toggleFold(props.node);
        }}
      >
        <Icon slot={props.row.folded ? "chevron_right" : "chevron_down"} />
        <span class="tree-worker-marks" aria-hidden="true">
          <For each={workers().slice(0, 6)} keyed={(worker) => worker.name}>
            {(worker) => <i class={visibleAgentState(worker())} />}
          </For>
        </span>
        {workersLine(workers())}
      </button>
    </Show>
  );
}

/** A flow run that spawned workers, above them; opens the run page. */
function RunHead(props: { row: FlatRow; node: RunNode; cursor: boolean; onPick: () => void }) {
  const app = useApp();
  return (
    <li
      id={rowDomId(props.node.id)}
      role="treeitem"
      aria-level={props.row.depth + 2}
      class={["tree-row", "tree-run", { cursor: props.cursor }]}
      style={{ "--depth": String(props.row.depth) }}
      aria-expanded={props.row.folded ? "false" : "true"}
      title={`Flow run ${props.node.label}. Click to open the run.`}
      onClick={() => {
        props.onPick();
        pickFromSidebar(app, () => openRun(app, props.node.run));
      }}
    >
      <Icon slot="flows" />
      <span class="tree-text">
        <span class="tree-run-label">
          {props.node.flow} <span class="tree-run-id">#{props.node.run}</span>
        </span>
        <WorkersLine row={props.row} node={props.node} />
      </span>
    </li>
  );
}
