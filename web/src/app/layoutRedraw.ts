//! Repaint request after workspace layout changes (`Sidebar.LayoutChanged`).
//!
//! The client sends `Redraw` once the new layout is in place: after the sidebar is shown
//! or hidden, moved to the other side, dragged to a new width, or the density changes.
//! The daemon then nudges alternate-screen applications to repaint.

import type { AppContext } from "./context";

export function watchLayoutRedraw(app: AppContext): () => void {
  const {
    workspace,
    hub,
    services: { preferences },
  } = app;
  let frame = 0;
  // Two frames: the layout settles, then the panes have measured and sent their size.
  const schedule = () => {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        frame = 0;
        hub.redraw();
      });
    });
  };
  const layout = () => {
    const { sidebarWidth, sidebarSide, uiDensity } = preferences.layers.get().device;
    return JSON.stringify([sidebarWidth, sidebarSide, uiDensity, workspace.sidebarVisible.get()]);
  };
  let last = layout();
  const changed = () => {
    const next = layout();
    if (next === last) return;
    last = next;
    schedule();
  };
  const offPreferences = preferences.layers.subscribe(changed);
  const offSidebar = workspace.sidebarVisible.subscribe(changed);
  return () => {
    offPreferences();
    offSidebar();
    cancelAnimationFrame(frame);
  };
}
