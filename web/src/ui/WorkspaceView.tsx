//! Renders the layout tree: splits with drag handles, pane groups, and pane views.
//! Groups have no tab strip or header: the sidebar tree lists every pane and the top
//! bar names the focused one. Drop a tree row on a group to stack it there, or near
//! an edge to split beside it.
//!
//! Nodes are keyed by ID so a layout edit keeps unaffected panes mounted. Hidden
//! tabs stay mounted (terminals keep their subscription and scroll position).

import { For, Show, type Accessor } from "solid-js";
import { Dynamic } from "@solidjs/web";
import { useApp } from "../app/context";
import { viewDefinition } from "../views/registry";
import { type Group, type LayoutNode, type PaneRef, type Side, type Split } from "../workspace/layout";
import { isPaneDrag, PANE_MIME, SESSION_MIME } from "../workspace/drag";
import { useValue } from "./reactive";


export function WorkspaceView() {
  const app = useApp();
  const layout = useValue(app.workspace.layout);
  return (
    <div class="workspace-root">
      <Show when={layout()} fallback={<EmptyWorkspace />}>
        <For each={[layout()!]} keyed={(n) => n.id}>
          {(node) => <NodeView node={node} />}
        </For>
      </Show>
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
        <p class="muted">Pick a session in the sidebar, or press Ctrl+` for commands.</p>
      </Show>
    </div>
  );
}

function NodeView(props: { node: Accessor<LayoutNode> }) {
  return (
    <Show
      when={props.node().kind === "split"}
      fallback={<GroupView group={props.node as Accessor<Group>} />}>
      <SplitView split={props.node as Accessor<Split>} />
    </Show>
  );
}

function SplitView(props: { split: Accessor<Split> }) {
  const app = useApp();
  let container!: HTMLDivElement;

  const startDrag = (index: number, e: PointerEvent) => {
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const split = props.split();
    const row = split.direction === "row";
    const box = container.getBoundingClientRect();
    const total = row ? box.width : box.height;
    const start = row ? e.clientX : e.clientY;
    const initial = [...split.sizes];
    const pair = initial[index]! + initial[index + 1]!;
    const min = Math.min(0.05, pair / 2);
    const move = (ev: PointerEvent) => {
      const delta = ((row ? ev.clientX : ev.clientY) - start) / total;
      const left = Math.max(min, Math.min(pair - min, initial[index]! + delta));
      const sizes = [...initial];
      sizes[index] = left;
      sizes[index + 1] = pair - left;
      app.workspace.resize(split.id, sizes);
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  };

  return (
    <div ref={container} class={["split", props.split().direction]}>
      <For each={props.split().children} keyed={(c) => c.id}>
        {(child, index) => (
          <>
            <Show when={index() > 0}>
              <div class="split-handle" onPointerDown={(e) => startDrag(index() - 1, e)} />
            </Show>
            <div class="split-cell" style={{ flex: `${props.split().sizes[index()] ?? 1} 1 0` }}>
              <NodeView node={child} />
            </div>
          </>
        )}
      </For>
    </div>
  );
}

function GroupView(props: { group: Accessor<Group> }) {
  const app = useApp();
  const focused = useValue(app.workspace.focused);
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
        }}>
        <For each={props.group().panes} keyed={(p) => p.id}>
          {(pane) => (
            <PaneHost
              pane={pane}
              visible={() => props.group().active === pane().id}
              focused={() => focused() === pane().id}
            />
          )}
        </For>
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
      }}>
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
