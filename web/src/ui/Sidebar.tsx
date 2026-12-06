//! Sidebar column: the always-on workspace tree on top, a draggable divider, the tab
//! pane, and the row of tab buttons beneath it, which stays at the bottom whether or
//! not a page is open. F1 focuses the tree; F2–F6 show or hide the tab pane; the
//! palette's Toggle Sidebar hides the whole column. The tab row starts with the +
//! (Add) button.
//! On narrow screens the column floats over the workspace and a bookmark on its edge
//! folds and unfolds it.

import { Dynamic } from "@solidjs/web";
import { createMemo, createSignal, For, Show } from "solid-js";
import { useApp } from "../app/context";
import { creationEntries, creationMenu } from "../app/creation";
import { AgentsTree } from "../sidebar/agents/AgentsTree";
import { sidebarTab, sidebarTabs } from "../sidebar/registry";
import { clampFraction, setTreeFraction, treeFraction } from "../sidebar/tree/folds";
import { Icon } from "./kit/Icon";
import { openMenu } from "./kit/overlay";
import { useValue } from "./reactive";
import { SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, sidebarWidth } from "./themes/themes";

export function Sidebar() {
  const app = useApp();
  const tab = useValue(app.workspace.sidebarTab);
  const tabOpen = useValue(app.workspace.sidebarTabOpen);
  const layers = useValue(app.services.preferences.layers);
  // Both drags preview locally and save once on release: a preference write republishes
  // every layer to the whole app, and a width change resizes every terminal pane.
  const [previewFraction, setPreviewFraction] = createSignal<number>();
  const fraction = createMemo(() => previewFraction() ?? treeFraction(layers().device));
  const dragging = () => previewFraction() !== undefined;
  let column!: HTMLElement;
  const [previewWidth, setPreviewWidth] = createSignal<number>();
  const onRight = () => layers().device.sidebarSide === "right";
  const width = () => previewWidth() ?? sidebarWidth(layers().device.sidebarWidth);
  const saveWidth = (next: number) => app.services.preferences.set("device", "sidebarWidth", next);
  let resize: { id: number; x: number; width: number; direction: number } | undefined;

  const startResize = (event: PointerEvent & { currentTarget: HTMLElement }) => {
    if (event.button !== 0 || resize) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    resize = { id: event.pointerId, x: event.clientX, width: width(), direction: onRight() ? -1 : 1 };
    setPreviewWidth(width());
    app.workspace.layoutDragging.set(true);
  };
  const widthAt = (x: number) => sidebarWidth(resize!.width + (x - resize!.x) * resize!.direction);
  const stopResize = (event: PointerEvent, commit: boolean) => {
    if (!resize || event.pointerId !== resize.id) return;
    const next = widthAt(event.clientX);
    if (commit && next !== resize.width) saveWidth(next);
    resize = undefined;
    setPreviewWidth(undefined);
    app.workspace.layoutDragging.set(false);
  };
  const resizeByKey = (event: KeyboardEvent) => {
    const sign = onRight() ? -1 : 1;
    const delta = event.key === "ArrowLeft" ? -10 : event.key === "ArrowRight" ? 10 : 0;
    if (event.key === "Enter") {
      event.preventDefault();
      app.services.preferences.reset("device", "sidebarWidth");
      return;
    }
    if (!delta && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    saveWidth(
      event.key === "Home"
        ? SIDEBAR_MIN_WIDTH
        : event.key === "End"
          ? SIDEBAR_MAX_WIDTH
          : sidebarWidth(width() + delta * sign),
    );
  };

  const startDrag = (event: PointerEvent) => {
    event.preventDefault();
    const handle = event.currentTarget as HTMLElement;
    handle.setPointerCapture(event.pointerId);
    const height = Math.max(1, column.getBoundingClientRect().height);
    const startFraction = fraction();
    const startY = event.clientY;
    setPreviewFraction(startFraction);
    const onMove = (move: PointerEvent) =>
      setPreviewFraction(clampFraction(startFraction + (move.clientY - startY) / height));
    const onUp = (up: PointerEvent) => {
      const next = previewFraction();
      if (up.type === "pointerup" && next !== undefined && next !== startFraction)
        setTreeFraction(app.services.preferences, next);
      setPreviewFraction(undefined);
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
    <aside class="sidebar" ref={column} style={previewWidth() === undefined ? undefined : { width: `${width()}px` }}>
      <div
        class={["sidebar-width-handle", { dragging: previewWidth() !== undefined }]}
        role="separator"
        tabindex="0"
        aria-orientation="vertical"
        aria-label="Resize sidebar"
        aria-valuemin={SIDEBAR_MIN_WIDTH}
        aria-valuemax={SIDEBAR_MAX_WIDTH}
        aria-valuenow={width()}
        title="Resize sidebar · double-click or press Enter to reset"
        onDblClick={() => app.services.preferences.reset("device", "sidebarWidth")}
        onPointerDown={startResize}
        onPointerMove={(event) => {
          if (event.pointerId === resize?.id) setPreviewWidth(widthAt(event.clientX));
        }}
        onPointerUp={(event) => stopResize(event, true)}
        onPointerCancel={(event) => stopResize(event, false)}
        onLostPointerCapture={(event) => stopResize(event, false)}
        onKeyDown={resizeByKey}
      />
      <SidebarBookmark open />
      <section
        class="sidebar-tree"
        aria-label="Workspace tree"
        style={tabOpen() ? { flex: `0 0 ${fraction() * 100}%` } : { flex: "1 1 0" }}
      >
        <AgentsTree />
      </section>
      <Show when={tabOpen()}>
        <div
          class={["sidebar-divider", { dragging: dragging() }]}
          role="separator"
          aria-orientation="horizontal"
          aria-label="Resize workspace tree"
          onPointerDown={startDrag}
        />
      </Show>
      <Show when={tabOpen()}>
        <section class="sidebar-pane" aria-label={sidebarTab(tab()).title}>
          <header class="sidebar-title">
            <span>{sidebarTab(tab()).title}</span>
            <Show when={sidebarTab(tab()).actions}>
              {(actions) => (
                <span class="sidebar-title-actions">
                  <Dynamic component={actions()} />
                </span>
              )}
            </Show>
          </header>
          <div class="sidebar-content">
            <Dynamic component={sidebarTab(tab()).component} />
          </div>
        </section>
      </Show>
      <nav class="sidebar-tabs" aria-label="Sidebar tabs">
        <button
          type="button"
          class="sidebar-tab sidebar-add"
          aria-label="Add"
          title="Add"
          aria-haspopup="menu"
          onClick={addMenu}
        >
          <Icon slot="add" />
        </button>
        <span class="sidebar-tabs-separator" aria-hidden="true" />
        <For each={sidebarTabs()} keyed={(t) => t.id}>
          {(t) => (
            <button
              type="button"
              class={["sidebar-tab", { active: tabOpen() && tab() === t().id }]}
              title={t().key ? `${t().title} (${t().key})` : t().title}
              aria-label={t().title}
              aria-expanded={tabOpen() && tab() === t().id ? "true" : "false"}
              onClick={() => app.workspace.showSidebarTab(t().id)}
            >
              <Icon slot={t().icon} />
            </button>
          )}
        </For>
      </nav>
    </aside>
  );
}

/** The edge tab that folds the floating sidebar; CSS shows it on narrow screens only. */
export function SidebarBookmark(props: { open: boolean }) {
  const app = useApp();
  return (
    <button
      type="button"
      class={["sidebar-bookmark", { open: props.open }]}
      aria-label={props.open ? "Fold sidebar" : "Unfold sidebar"}
      aria-expanded={props.open ? "true" : "false"}
      title={props.open ? "Fold sidebar" : "Unfold sidebar"}
      onClick={() => app.workspace.toggleSidebar()}
    >
      <Icon slot="chevron_right" />
    </button>
  );
}
