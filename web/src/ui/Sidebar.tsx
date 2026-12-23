//! The sidebar: the agent list, and buttons that add to it. A narrow screen shows it whole,
//! opened from the bottom bar; `Toggle Sidebar` hides the column on a wide one. F1 focuses it.

import { createSignal } from "solid-js";
import { useApp } from "../app/context";
import { creationEntries, creationMenu } from "../app/creation";
import { AgentsTree } from "../sidebar/agents/AgentsTree";
import { Icon } from "./kit/Icon";
import { type MenuItem, openMenu } from "./kit/overlay";
import { useValue } from "./reactive";
import { SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, sidebarWidth } from "./themes/themes";

export function Sidebar() {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  // The drag previews locally and saves once on release: a preference write republishes
  // every layer to the whole app, and a width change resizes every terminal pane.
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

  const menuAbove = (event: MouseEvent, items: MenuItem[]) => {
    const anchor = (event.currentTarget as HTMLElement).getBoundingClientRect();
    openMenu(anchor.left, anchor.top - 4, items);
  };
  const newAgent = (event: MouseEvent) => {
    const entry = creationEntries(app).find(({ label }) => label === "Agent");
    menuAbove(event, creationMenu(entry?.children?.() ?? []));
  };

  return (
    <aside
      class="sidebar"
      aria-label="Agents"
      style={previewWidth() === undefined ? undefined : { width: `${width()}px` }}
    >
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
      <AgentsTree />
      <footer class="sidebar-foot">
        <button type="button" class="sidebar-new" aria-haspopup="menu" onClick={newAgent}>
          <Icon slot="add" /> New agent
        </button>
        <button
          type="button"
          class="sidebar-add"
          aria-label="Add"
          title="Add a project, a worker, a shell…"
          aria-haspopup="menu"
          onClick={(event) => menuAbove(event, creationMenu(creationEntries(app)))}
        >
          <Icon slot="ellipsis" />
        </button>
      </footer>
    </aside>
  );
}
