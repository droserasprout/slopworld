//! Sidebar column: the always-on workspace tree on top, a draggable divider, and the
//! tab pane below with a horizontal row of tab buttons (mod `SidebarFilesSplitGeometry`,
//! with the tree in the upper slot). F1 focuses the tree; F2–F6 show or hide the tab
//! pane; Ctrl+B hides the whole column. The + Add bar sits at the bottom.

import { createMemo, createSignal, For, Show } from "solid-js";
import { Dynamic } from "@solidjs/web";
import { useApp } from "../app/context";
import { creationEntries, creationMenu } from "../app/creation";
import { AgentsTree } from "../sidebar/agents/AgentsTree";
import { sidebarTab, sidebarTabs } from "../sidebar/registry";
import { clampFraction, setTreeFraction, treeFraction } from "../sidebar/tree/folds";
import { openMenu } from "./kit/overlay";
import { useValue } from "./reactive";

export function Sidebar() {
  const app = useApp();
  const tab = useValue(app.workspace.sidebarTab);
  const tabOpen = useValue(app.workspace.sidebarTabOpen);
  const layers = useValue(app.services.preferences.layers);
  const fraction = createMemo(() => treeFraction(layers().device));
  const [dragging, setDragging] = createSignal(false);
  let column!: HTMLElement;

  const startDrag = (event: PointerEvent) => {
    event.preventDefault();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    setDragging(true);
    const rect = column.getBoundingClientRect();
    const onMove = (move: PointerEvent) =>
      setTreeFraction(app.services.preferences, clampFraction((move.clientY - rect.top) / Math.max(1, rect.height)));
    const onUp = () => {
      setDragging(false);
      handle.removeEventListener("pointermove", onMove);
      handle.removeEventListener("pointerup", onUp);
      handle.removeEventListener("pointercancel", onUp);
    };
    handle.addEventListener("pointermove", onMove);
    handle.addEventListener("pointerup", onUp);
    handle.addEventListener("pointercancel", onUp);
  };

  const addMenu = (event: MouseEvent) => {
    const anchor = (event.currentTarget as HTMLElement).getBoundingClientRect();
    openMenu(anchor.left, anchor.top - 4, creationMenu(creationEntries(app)));
  };

  return (
    <aside class="sidebar" ref={column}>
      <section class="sidebar-tree" aria-label="Workspace tree"
        style={tabOpen() ? { flex: `0 0 ${fraction() * 100}%` } : { flex: "1 1 0" }}>
        <AgentsTree />
      </section>
      <Show when={tabOpen()}>
        <div class={["sidebar-divider", { dragging: dragging() }]} role="separator" aria-orientation="horizontal"
          aria-label="Resize workspace tree" onPointerDown={startDrag} />
      </Show>
      <nav class="sidebar-tabs" aria-label="Sidebar tabs">
        <For each={sidebarTabs()} keyed={(t) => t.id}>
          {(t) => (
            <button
              type="button"
              class={["sidebar-tab", { active: tabOpen() && tab() === t().id }]}
              title={t().key ? `${t().title} (${t().key})` : t().title}
              aria-label={t().title}
              aria-expanded={tabOpen() && tab() === t().id ? "true" : "false"}
              onClick={() => app.workspace.showSidebarTab(t().id)}>
              {t().icon}
            </button>
          )}
        </For>
      </nav>
      <Show when={tabOpen()}>
        <section class="sidebar-pane" aria-label={sidebarTab(tab()).title}>
          <header class="sidebar-title">{sidebarTab(tab()).title}</header>
          <div class="sidebar-content">
            <Dynamic component={sidebarTab(tab()).component} />
          </div>
        </section>
      </Show>
      <button type="button" class="sidebar-add" aria-label="Add" title="Add a project, agent, worker, task, library item or host shell"
        onClick={addMenu}>+ Add</button>
    </aside>
  );
}
