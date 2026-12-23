//! Renders the layout tree: splits with drag handles, pane groups, and pane views.
//! Groups have no tab strip: the agent list and Code's Open list name every pane, and the
//! top bar the focused one. Terminals sharing a split have a header with the agent's name.
//! Drop a row on a group to stack it there, or near an edge to split beside it.
//!
//! Screens (`isScreen`) are panes of a group too, but draw in a layer over all groups, with
//! the Code column beside its files; the splits below stay as they were.
//!
//! Nodes are keyed by ID and hidden tabs stay mounted. Pane hosts are mapped once per
//! pane ID at the root and moved between groups, so a split or close that rebuilds a
//! group never remounts the panes that stay open.

import { Dynamic, type JSX } from "@solidjs/web";
import {
  type Accessor,
  createContext,
  createMemo,
  createSignal,
  For,
  mapArray,
  onCleanup,
  Show,
  useContext,
} from "solid-js";
import { useApp } from "../app/context";
import { rowSummary } from "../sidebar/agents/agentModel";
import { CodeColumn } from "../views/browse/CodeColumn";
import { viewDefinition } from "../views/registry";
import { isPaneDrag, PANE_MIME, SESSION_MIME } from "../workspace/drag";
import {
  type Group,
  groups,
  inCode,
  isScreen,
  type LayoutNode,
  type PaneRef,
  type Side,
  type Split,
} from "../workspace/layout";
import { AgentFace } from "./faces/AgentFace";
import { Icon } from "./kit/Icon";
import { useValue } from "./reactive";

/** Each open pane's host element by pane ID; groups place them, never create them. */
const PaneHosts = createContext<Accessor<ReadonlyMap<string, JSX.Element>>>();

export function WorkspaceView() {
  const app = useApp();
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  // Map the layout's own pane refs: a layout change that leaves a pane alone keeps its
  // identity, so the view's props do not change.
  const panes = createMemo(() => {
    const root = layout();
    return root ? groups(root).flatMap((g) => g.panes) : [];
  });
  const shown = createMemo(() => {
    const root = layout();
    return new Set(root ? groups(root).map((g) => g.active) : []);
  });
  const mapped = mapArray(
    panes,
    (pane) => (
      <PaneHost
        pane={pane}
        visible={() => shown().has(pane().id) && (!isScreen(pane()) || focused() === pane().id)}
        focused={() => focused() === pane().id}
      />
    ),
    { keyed: (pane) => pane.id },
  );
  const hosts = createMemo(() => {
    const elements = mapped();
    return new Map(panes().map((pane, i) => [pane.id, elements[i]]));
  });
  const screen = createMemo(() => {
    const pane = panes().find(({ id }) => id === focused());
    return pane && isScreen(pane) ? pane : undefined;
  });
  const code = () => !!screen() && inCode(screen()!);
  return (
    <div class="workspace-root">
      <PaneHosts value={hosts}>
        <Show when={layout()} fallback={<EmptyWorkspace />}>
          <For each={[layout()!]} keyed={(n) => n.id}>
            {(node) => <NodeView node={node} />}
          </For>
        </Show>
        <div class={["screen-layer", { open: !!screen(), code: code(), "has-file": screen()?.view !== "browse" }]}>
          <Show when={code()}>
            <CodeColumn />
          </Show>
          <div class="screen-panes">
            {panes()
              .filter(isScreen)
              .map((pane) => hosts().get(pane.id))}
          </div>
        </div>
      </PaneHosts>
    </div>
  );
}

function EmptyWorkspace() {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  return (
    <div class="workspace-empty">
      <p>No panes open.</p>
      <Show when={sessions().length > 0}>
        <p class="muted">Pick an agent, or press Ctrl+` for commands.</p>
      </Show>
    </div>
  );
}

function NodeView(props: { node: Accessor<LayoutNode>; split?: boolean }) {
  return (
    <Show
      when={props.node().kind === "split"}
      fallback={<GroupView group={props.node as Accessor<Group>} split={!!props.split} />}
    >
      <SplitView split={props.node as Accessor<Split>} />
    </Show>
  );
}

// Its own owner so removing the handle mid-drag (either neighbouring pane closes) ends the drag.
function SplitHandle(props: { onDown: (e: PointerEvent) => void; onRemoved: (handle: HTMLElement) => void }) {
  let handle!: HTMLDivElement;
  onCleanup(() => props.onRemoved(handle));
  return <div ref={handle} class="split-handle" onPointerDown={(e) => props.onDown(e)} />;
}

function SplitView(props: { split: Accessor<Split> }) {
  const app = useApp();
  let container!: HTMLDivElement;
  // Sizes shown while a handle is dragged; the layout takes them on release only.
  const [preview, setPreview] = createSignal<readonly number[] | undefined>(undefined);

  // The drag in progress: its handle and how to end it.
  let drag: { handle: HTMLElement; end: (commit: boolean) => void } | undefined;
  // The split unmounts when a drag closes one of two panes; release the terminals.
  onCleanup(() => drag?.end(false));
  // A removed handle loses capture at the document, never at itself: end its drag here.
  const handleRemoved = (handle: HTMLElement) => {
    if (drag?.handle === handle) drag.end(false);
  };

  const startDrag = (index: number, e: PointerEvent) => {
    if (e.button !== 0 || drag) return;
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    const pointer = e.pointerId;
    handle.setPointerCapture(pointer);
    const split = props.split();
    const row = split.direction === "row";
    const box = container.getBoundingClientRect();
    const total = row ? box.width : box.height;
    const start = row ? e.clientX : e.clientY;
    const initial = [...split.sizes];
    const pair = initial[index]! + initial[index + 1]!;
    const min = Math.min(0.05, pair / 2);
    let latest: number[] | undefined;
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointer) return;
      const delta = ((row ? ev.clientX : ev.clientY) - start) / total;
      const left = Math.max(min, Math.min(pair - min, initial[index]! + delta));
      const sizes = [...initial];
      sizes[index] = left;
      sizes[index + 1] = pair - left;
      latest = sizes;
      setPreview(sizes);
    };
    const end = (commit: boolean) => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      handle.removeEventListener("lostpointercapture", up);
      drag = undefined;
      if (commit && latest) app.workspace.resize(split.id, latest);
      setPreview(undefined);
      // Terminals fit once, on release, as for the sidebar drag (SW-334).
      app.workspace.layoutDragging.set(false);
    };
    // pointerup, pointercancel and lostpointercapture all keep the latest sizes.
    const up = (ev: PointerEvent) => {
      if (ev.pointerId === pointer) end(true);
    };
    drag = { handle, end };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
    handle.addEventListener("lostpointercapture", up);
    app.workspace.layoutDragging.set(true);
  };

  return (
    <div ref={container} class={["split", props.split().direction]}>
      <For each={props.split().children} keyed={(c) => c.id}>
        {(child, index) => (
          <>
            <Show when={index() > 0}>
              <SplitHandle onDown={(e) => startDrag(index() - 1, e)} onRemoved={handleRemoved} />
            </Show>
            <div class="split-cell" style={{ flex: `${(preview() ?? props.split().sizes)[index()] ?? 1} 1 0` }}>
              <NodeView node={child} split />
            </div>
          </>
        )}
      </For>
    </div>
  );
}

function GroupView(props: { group: Accessor<Group>; split: boolean }) {
  const app = useApp();
  const hosts = useContext(PaneHosts);
  const focused = useValue(app.workspace.focused);
  const stacked = () => props.group().panes.filter((pane) => !isScreen(pane));
  const terminal = () => stacked().find(({ id, view }) => id === props.group().active && view === "terminal");
  const groupFocused = () => props.group().panes.some((p) => p.id === focused());

  const dropSide = (e: DragEvent, el: HTMLElement): Side | undefined => {
    const box = el.getBoundingClientRect();
    const x = (e.clientX - box.left) / box.width;
    const y = (e.clientY - box.top) / box.height;
    const edge = 0.25;
    if (x < edge) return "left";
    if (x > 1 - edge) return "right";
    if (y < edge) return "up";
    if (y > 1 - edge) return "down";
    return undefined;
  };

  return (
    <section class={["group", { focused: groupFocused() }]}>
      <Show when={props.split && terminal()}>{(pane) => <TerminalHead pane={pane()} />}</Show>
      <div
        class="group-body"
        onDragOver={(e) => {
          if (isPaneDrag(e)) e.preventDefault();
        }}
        onDrop={(e) => {
          const id = e.dataTransfer?.getData(PANE_MIME);
          const session = e.dataTransfer?.getData(SESSION_MIME);
          if (!id && !session) return;
          e.preventDefault();
          const side = dropSide(e, e.currentTarget as HTMLElement);
          if (id) {
            app.workspace.move(id, props.group().id, side);
          } else {
            // Open the dropped session here: stacked in this group, or split beside it.
            app.workspace.focus(props.group().active);
            app.workspace.open("terminal", { session: session! }, side ? { side } : {});
          }
        }}
      >
        {stacked().map((pane) => hosts().get(pane.id))}
      </div>
    </section>
  );
}

function PaneHost(props: { pane: Accessor<PaneRef>; visible: Accessor<boolean>; focused: Accessor<boolean> }) {
  const app = useApp();
  const definition = () => viewDefinition(props.pane().view);
  return (
    <div
      class={["pane-host", { hidden: !props.visible() }]}
      onMouseDown={() => {
        if (!props.focused()) app.workspace.focus(props.pane().id);
      }}
    >
      <Show when={definition()} fallback={<div class="placeholder">Unknown view {props.pane().view}</div>}>
        <Dynamic
          component={definition()!.component}
          pane={props.pane()}
          visible={props.visible}
          focused={props.focused}
        />
      </Show>
    </div>
  );
}

/** A split terminal's agent, by name and title: the top bar names only the focused pane. */
function TerminalHead(props: { pane: PaneRef }) {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const live = useValue(app.hub.terminalTitles);
  const listed = useValue(app.hub.listedTitles);
  const health = useValue(app.hub.health);
  const name = () => props.pane.props.session ?? "";
  const session = () => sessions().find((each) => each.name === name());
  const title = () => {
    const current = session();
    return current ? rowSummary(current, health()?.hostname ?? "", live().get(name()) || listed().get(name())) : "";
  };
  return (
    <header
      class="pane-head"
      draggable="true"
      onDragStart={(event) => event.dataTransfer?.setData(PANE_MIME, props.pane.id)}
      onMouseDown={() => app.workspace.focus(props.pane.id)}
    >
      <Show when={session() && !session()!.host} fallback={<Icon slot="terminal" />}>
        <AgentFace seed={session()!.id || name()} />
      </Show>
      <span class="pane-head-name">{name()}</span>
      <span class="pane-head-title">{title()}</span>
      <button
        type="button"
        class="browse-action"
        aria-label={`Close the ${name()} pane`}
        title="Close this pane; the agent keeps running"
        onClick={() => app.workspace.close(props.pane.id)}
      >
        <Icon slot="cross" class="browse-icon" />
      </button>
    </header>
  );
}
