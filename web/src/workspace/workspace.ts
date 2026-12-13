//! Workspace store: the layout tree, focused pane, sidebar tab and their persistence.
//!
//! Framework-free; the UI adapts the values to signals. `layout.ts` owns tree
//! operations; this store owns which tree is current, focus rules and saving.
//! Pane structure, active tabs and focus are cached in this browser only, since their
//! IDs name panes of that cached layout; the device overlay owns the sidebar.

import { object, type PreferencesService, readLocal, writeLocal } from "../app/services/preferences";
import { Value } from "../hub/value";
import {
  activate,
  addTab,
  closePane,
  findPane,
  findView,
  type Group,
  groups,
  type LayoutNode,
  movePane,
  neighbor,
  OVERLAY_VIEWS,
  type PaneRef,
  pane,
  parseLayout,
  replacePane,
  resizeSplit,
  type Side,
  splitBeside,
  updateProps,
} from "./layout";

const STORAGE_KEY = "slopworld.workspace.v1";

export interface OpenOptions {
  /** Reuse an existing pane with the same view and these identifying props. */
  reuseBy?: readonly string[];
  /** Split beside the focused pane instead of adding a tab. */
  side?: Side;
}

interface Selection {
  active: Record<string, string>;
  focused: string | null;
}

interface DeviceLayout {
  sidebarTab: string;
  sidebarVisible: boolean;
  sidebarTabOpen: boolean;
}

export class Workspace {
  readonly layout = new Value<LayoutNode | null>(null);
  readonly focused = new Value<string | null>(null);
  /** Tab shown in the lower sidebar pane (Files, Git, Search, Tasks, Library). */
  readonly sidebarTab = new Value<string>("files");
  /** The whole sidebar column (tree and tab pane); the palette's Toggle Sidebar. */
  readonly sidebarVisible = new Value(true);
  /** The lower tab pane below the always-on tree; F2–F6 toggle it. */
  readonly sidebarTabOpen = new Value(true);
  /** Bumped when keyboard focus should move into the focused pane's content. */
  readonly focusRequest = new Value(0);
  /**
   * Set while focus moves between panes without taking text input, so a terminal does
   * not raise the soft keyboard (a pick from the floating sidebar). The next press or
   * key outside the sidebar clears it (`App`).
   */
  readonly quietFocus = new Value(false);
  /** True while a pointer drags the sidebar width. Terminal panes keep their grid until it ends. */
  readonly layoutDragging = new Value(false);
  /** The command palette is open; global chords other than its toggle are suspended. */
  readonly paletteOpen = new Value(false);

  /**
   * Panes holding unsaved work (a dirty editor). Closing one asks its guard, which may
   * refuse and confirm first; replacing one in place never happens: the new view opens
   * in its own tab instead.
   */
  readonly closeGuards = new Map<string, () => boolean>();

  /** Focused panes, most recent last; may name panes since closed. */
  #recent: string[] = [];
  #selection: Selection = { active: {}, focused: null };
  #overlay: DeviceLayout = {
    sidebarTab: "files",
    sidebarVisible: true,
    sidebarTabOpen: true,
  };

  constructor(
    readonly knownView: (view: string) => boolean,
    private readonly preferences?: PreferencesService,
  ) {
    this.focused.subscribe((id) => {
      if (id) this.#recent = [...this.#recent.filter((each) => each !== id), id];
    });
  }

  restore(): void {
    const saved = object(readLocal(STORAGE_KEY));
    const layout = parseLayout(saved.layout, this.knownView);
    this.#selection = parseSelection(saved.overlay);
    this.#applyOverlay(this.preferences?.layers.get().device.workspace ?? saved.overlay);
    this.#applyLayout(layout);
    this.preferences?.layers.subscribe(({ device }) => {
      if (device.workspace !== undefined) this.#applyOverlay(device.workspace);
    });
  }

  // ---- panes -------------------------------------------------------------------

  open(view: string, props: Record<string, string> = {}, options: OpenOptions = {}): string {
    const root = this.layout.get();
    if (root && options.reuseBy) {
      const match = Object.fromEntries(options.reuseBy.map((k) => [k, props[k] ?? ""]));
      const existing = findView(root, view, match);
      if (existing) {
        this.#set(updateProps(activate(root, existing.id), existing.id, props));
        this.focus(existing.id);
        return existing.id;
      }
    }
    const ref = pane(view, props);
    const focused = this.focused.get();
    const host = root && focused ? findPane(root, focused)?.group.id : undefined;
    const next =
      root && options.side && focused ? splitBeside(root, focused, ref, options.side) : addTab(root, ref, host);
    this.#set(next);
    this.focus(ref.id);
    return ref.id;
  }

  /** Replace the props of the focused pane if it shows `view`, else open it. */
  show(view: string, props: Record<string, string>, options: OpenOptions = {}): string {
    const root = this.layout.get();
    const focused = this.focused.get();
    const current = root && focused ? findPane(root, focused)?.pane : undefined;
    if (current && current.view === view && !options.side && !this.closeGuards.has(current.id)) {
      // Replace, never merge: the pane now shows something else, and props left from
      // the old one (an editor's intent) would misdescribe it.
      this.#set(replacePane(root!, current.id, view, props));
      this.requestFocus();
      return current.id;
    }
    return this.open(view, props, options);
  }

  close(paneId: string | null = this.focused.get()): void {
    if (!paneId) return;
    const root = this.layout.get();
    if (!root) return;
    const found = findPane(root, paneId);
    if (!found) return;
    if (this.closeGuards.get(paneId)?.() === false) return;
    this.#recent = this.#recent.filter((id) => id !== paneId);
    const closed = closePane(root, paneId);
    const focused = this.focused.get() === paneId;
    const successor = closed && this.#successor(closed, found, focused);
    const next = closed && successor ? activate(closed, successor) : closed;
    // Focus moves first: `#set` sends a focus left on the closed pane to the first group.
    if (focused) this.focused.set(successor ?? (next ? groups(next)[0]!.active : null));
    this.#set(next);
  }

  /** The pane to show after a close: the last one used for an overlay view, else the group's neighbor. */
  #successor(layout: LayoutNode, closed: { group: Group; pane: PaneRef }, focused: boolean): string | undefined {
    if (focused && OVERLAY_VIEWS.has(closed.pane.view)) {
      const last = this.#recent.filter((id) => findPane(layout, id)).at(-1);
      if (last) return last;
    }
    const group = groups(layout).find((each) => each.id === closed.group.id);
    const neighbor = group?.panes.find((each) => each.id === group.active);
    if (!group || !neighbor) return undefined;
    // An overlay left behind this pane has no row, so it must not surface by itself.
    if (closed.group.active !== closed.pane.id || !OVERLAY_VIEWS.has(neighbor.view)) return neighbor.id;
    const listed = group.panes.filter((each) => !OVERLAY_VIEWS.has(each.view)).map((each) => each.id);
    return this.#recent.filter((id) => listed.includes(id)).at(-1) ?? listed.at(-1) ?? neighbor.id;
  }

  focus(paneId: string): void {
    const root = this.layout.get();
    if (!root || !findPane(root, paneId)) return;
    this.#set(activate(root, paneId));
    this.focused.set(paneId);
    this.requestFocus();
    this.#cache();
  }

  requestFocus(): void {
    this.focusRequest.set(this.focusRequest.get() + 1);
  }

  /** Show another view in an existing pane (a preview slot), then focus it. Returns the pane shown. */
  replace(paneId: string, view: string, props: Record<string, string>): string {
    const root = this.layout.get();
    if (!root || !findPane(root, paneId)) return paneId;
    if (this.closeGuards.has(paneId)) return this.open(view, props);
    this.#set(activate(replacePane(root, paneId, view, props), paneId));
    this.focus(paneId);
    return paneId;
  }

  setProps(paneId: string, props: Record<string, string>): void {
    const root = this.layout.get();
    if (root) this.#set(updateProps(root, paneId, props));
  }

  focusDirection(side: Side): void {
    const root = this.layout.get();
    const focused = this.focused.get();
    if (!root || !focused) return;
    const from = findPane(root, focused)?.group.id;
    const to = from ? neighbor(root, from, side) : null;
    const target = to ? groups(root).find((g) => g.id === to) : undefined;
    if (target) this.focus(target.active);
  }

  /** Cycle tabs inside the focused group. */
  cycleTab(step: 1 | -1): void {
    const root = this.layout.get();
    const focused = this.focused.get();
    if (!root || !focused) return;
    const g = findPane(root, focused)?.group;
    if (!g || g.panes.length < 2) return;
    const index = g.panes.findIndex((p) => p.id === focused);
    this.focus(g.panes[(index + step + g.panes.length) % g.panes.length]!.id);
  }

  splitFocused(side: Side): void {
    const root = this.layout.get();
    const focused = this.focused.get();
    if (!root || !focused) return;
    const current = findPane(root, focused)?.pane;
    if (!current) return;
    this.open(current.view, { ...current.props }, { side });
  }

  move(paneId: string, groupId: string, side?: Side): void {
    const root = this.layout.get();
    if (!root) return;
    this.#set(movePane(root, paneId, groupId, side));
    this.focus(paneId);
  }

  resize(splitId: string, sizes: readonly number[]): void {
    const root = this.layout.get();
    if (root) this.#set(resizeSplit(root, splitId, sizes));
  }

  focusedPane(): PaneRef | null {
    const root = this.layout.get();
    const focused = this.focused.get();
    return (root && focused && findPane(root, focused)?.pane) || null;
  }

  // ---- sidebar -----------------------------------------------------------------

  revealSidebarTab(id: string): void {
    if (this.sidebarTab.get() === id && this.sidebarTabOpen.get() && this.sidebarVisible.get()) return;
    this.sidebarTab.set(id);
    this.sidebarTabOpen.set(true);
    this.sidebarVisible.set(true);
    this.#persist();
  }

  /** The tab button and its key: a second press closes the open tab. */
  showSidebarTab(id: string): void {
    if (this.sidebarTab.get() === id && this.sidebarTabOpen.get() && this.sidebarVisible.get()) {
      this.sidebarTabOpen.set(false);
    } else {
      this.sidebarTab.set(id);
      this.sidebarTabOpen.set(true);
      this.sidebarVisible.set(true);
    }
    this.#persist();
  }

  /** Bumped when keyboard focus should move into the open sidebar tab (F2–F6). */
  readonly tabFocusRequest = new Value(0);

  /**
   * F2–F6: show or hide the tab like its button, and focus it when shown. Only the key
   * takes focus; a click on the button leaves the terminal focused.
   */
  toggleSidebarTabByKey(id: string): void {
    this.showSidebarTab(id);
    if (this.sidebarTabOpen.get()) this.tabFocusRequest.set(this.tabFocusRequest.get() + 1);
  }

  /** Bumped when keyboard focus should move to the sidebar tree (F1). */
  readonly treeFocusRequest = new Value(0);

  focusTree(): void {
    if (!this.sidebarVisible.get()) this.sidebarVisible.set(true);
    this.treeFocusRequest.set(this.treeFocusRequest.get() + 1);
    this.#persist();
  }

  toggleSidebar(): void {
    this.sidebarVisible.set(!this.sidebarVisible.get());
    this.#persist();
  }

  resetSidebarVisibility(): void {
    const { sidebarVisible: _, ...overlay } = object(this.preferences?.layers.get().device.workspace);
    if (this.preferences) this.preferences.set("device", "workspace", overlay);
    else if (!this.sidebarVisible.get()) this.toggleSidebar();
  }

  // ---- internals ---------------------------------------------------------------

  #firstPane(): string | null {
    const root = this.layout.get();
    return root ? groups(root)[0]!.active : null;
  }

  #set(layout: LayoutNode | null): void {
    this.layout.set(layout);
    const focused = this.focused.get();
    if (!layout) this.focused.set(null);
    else if (!focused || !findPane(layout, focused)) this.focused.set(this.#firstPane());
    this.#cache();
  }

  #applyOverlay(value: unknown): void {
    const saved = object(value);
    const next = {
      // The Agents tree is not a tab; older layouts named it here.
      sidebarTab: typeof saved.sidebarTab === "string" && saved.sidebarTab !== "agents" ? saved.sidebarTab : "files",
      sidebarVisible: typeof saved.sidebarVisible === "boolean" ? saved.sidebarVisible : true,
      sidebarTabOpen: typeof saved.sidebarTabOpen === "boolean" ? saved.sidebarTabOpen : saved.sidebarTab !== "agents",
    };
    this.#overlay = next;
    this.sidebarTab.set(next.sidebarTab);
    this.sidebarVisible.set(next.sidebarVisible);
    this.sidebarTabOpen.set(next.sidebarTabOpen);
  }

  #applyLayout(layout: LayoutNode | null): void {
    let next = layout;
    if (next) {
      for (const group of groups(next)) {
        const selected = this.#selection.active[group.id];
        if (selected && group.panes.some(({ id }) => id === selected)) next = activate(next, selected);
      }
    }
    this.layout.set(next);
    const focused = this.#selection.focused;
    this.focused.set(next && focused && findPane(next, focused) ? focused : this.#firstPane());
    this.#cache();
  }

  /** Saves the layout and its selection in this browser; selection changes stop here. */
  #cache(): void {
    const layout = this.layout.get();
    this.#selection = {
      active: Object.fromEntries(layout ? groups(layout).map((g) => [g.id, g.active]) : []),
      focused: this.focused.get(),
    };
    writeLocal(STORAGE_KEY, { layout, overlay: { ...this.#overlay, ...this.#selection } });
  }

  #persist(): void {
    this.#overlay = {
      sidebarTab: this.sidebarTab.get(),
      sidebarVisible: this.sidebarVisible.get(),
      sidebarTabOpen: this.sidebarTabOpen.get(),
    };
    this.preferences?.set("device", "workspace", this.#overlay);
    this.#cache();
  }
}

function parseSelection(value: unknown): Selection {
  const saved = object(value);
  return {
    active: Object.fromEntries(
      Object.entries(object(saved.active)).filter((entry): entry is [string, string] => typeof entry[1] === "string"),
    ),
    focused: typeof saved.focused === "string" ? saved.focused : null,
  };
}
