//! Workspace store: the layout tree, focused pane, sidebar tab and their persistence.
//!
//! Framework-free; the UI adapts the values to signals. `layout.ts` owns tree
//! operations; this store owns which tree is current, focus rules and saving.
//! Pane structure is cached in this browser; the device overlay owns selection.

import { object, type PreferencesService, readLocal, writeLocal } from "../app/services/preferences";
import { Value } from "../hub/value";
import {
  activate,
  addTab,
  closePane,
  findPane,
  findView,
  groups,
  type LayoutNode,
  movePane,
  neighbor,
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
  /** Leave focus where it is. */
  background?: boolean;
}

interface DeviceLayout {
  active: Record<string, string>;
  focused: string | null;
  sidebarTab: string;
  sidebarVisible: boolean;
  sidebarTabOpen: boolean;
}

export class Workspace {
  readonly layout = new Value<LayoutNode | null>(null);
  readonly focused = new Value<string | null>(null);
  /** Tab shown in the lower sidebar pane (Files, Git, Search, Tasks, Library). */
  readonly sidebarTab = new Value<string>("files");
  /** The whole sidebar column (tree and tab pane); Ctrl+B. */
  readonly sidebarVisible = new Value(true);
  /** The lower tab pane below the always-on tree; F2–F6 toggle it. */
  readonly sidebarTabOpen = new Value(true);
  /** Bumped when keyboard focus should move into the focused pane's content. */
  readonly focusRequest = new Value(0);
  /** The command palette is open; global chords other than its toggle are suspended. */
  readonly paletteOpen = new Value(false);
  readonly dirtyPanes = new Value<ReadonlySet<string>>(new Set());
  readonly #closeGuards = new Map<string, (close: () => void) => void>();

  #overlay: DeviceLayout = {
    active: {},
    focused: null,
    sidebarTab: "files",
    sidebarVisible: true,
    sidebarTabOpen: true,
  };

  constructor(
    readonly knownView: (view: string) => boolean,
    private readonly preferences?: PreferencesService,
  ) {}

  restore(): void {
    const saved = object(readLocal(STORAGE_KEY));
    const layout = parseLayout(saved.layout, this.knownView);
    this.#applyOverlay(this.preferences?.layers.get().device.workspace ?? saved.overlay);
    this.#applyLayout(layout);
    this.preferences?.layers.subscribe(({ device }) => {
      if (device.workspace !== undefined && this.#applyOverlay(device.workspace)) {
        this.#applyLayout(this.layout.get());
      }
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
        if (!options.background) this.focus(existing.id);
        return existing.id;
      }
    }
    const ref = pane(view, props);
    const focused = this.focused.get();
    const host = root && focused ? findPane(root, focused)?.group.id : undefined;
    const next =
      root && options.side && focused ? splitBeside(root, focused, ref, options.side) : addTab(root, ref, host);
    this.#set(next);
    if (!options.background || !focused) this.focus(ref.id);
    return ref.id;
  }

  /** Replace the props of the focused pane if it shows `view`, else open it. */
  show(view: string, props: Record<string, string>, options: OpenOptions = {}): string {
    const root = this.layout.get();
    const focused = this.focused.get();
    const current = root && focused ? findPane(root, focused)?.pane : undefined;
    if (current && current.view === view && !options.side) {
      // Replace, never merge: the pane now shows something else, and props left from
      // the old one (a pager's reader/intent) would misdescribe it.
      this.#set(replacePane(root!, current.id, view, props));
      this.requestFocus();
      return current.id;
    }
    return this.open(view, props, options);
  }

  close(paneId: string | null = this.focused.get()): void {
    if (!paneId) return;
    const guard = this.#closeGuards.get(paneId);
    if (guard && this.dirtyPanes.get().has(paneId)) guard(() => this.#close(paneId));
    else this.#close(paneId);
  }

  guardClose(paneId: string, guard: (close: () => void) => void): () => void {
    this.#closeGuards.set(paneId, guard);
    return () => {
      // A newer guard for the same pane replaced this one; leave it in place.
      if (this.#closeGuards.get(paneId) === guard) this.#closeGuards.delete(paneId);
    };
  }

  setDirty(paneId: string, dirty: boolean): void {
    const current = this.dirtyPanes.get();
    if (current.has(paneId) === dirty) return;
    const next = new Set(current);
    if (dirty) next.add(paneId);
    else next.delete(paneId);
    this.dirtyPanes.set(next);
  }

  #close(paneId: string): void {
    const root = this.layout.get();
    if (!root) return;
    const found = findPane(root, paneId);
    if (!found) return;
    const next = closePane(root, paneId);
    this.#set(next);
    if (this.focused.get() === paneId) {
      const sameGroup = next ? groups(next).find((g) => g.id === found.group.id) : undefined;
      this.focused.set(sameGroup?.active ?? (next ? groups(next)[0]!.active : null));
      this.#persist();
    }
  }

  focus(paneId: string): void {
    const root = this.layout.get();
    if (!root || !findPane(root, paneId)) return;
    this.#set(activate(root, paneId));
    this.focused.set(paneId);
    this.requestFocus();
    this.#persist();
  }

  requestFocus(): void {
    this.focusRequest.set(this.focusRequest.get() + 1);
  }

  /** Show another view in an existing pane (a preview slot), then focus it. */
  replace(paneId: string, view: string, props: Record<string, string>, options: { background?: boolean } = {}): void {
    const root = this.layout.get();
    if (!root || !findPane(root, paneId)) return;
    this.#set(activate(replacePane(root, paneId, view, props), paneId));
    if (!options.background) this.focus(paneId);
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

  /** Show a tab in the lower pane, keeping it open if it already is. */
  revealSidebarTab(id: string): void {
    if (this.sidebarTab.get() === id && this.sidebarTabOpen.get() && this.sidebarVisible.get()) return;
    this.sidebarTab.set(id);
    this.sidebarTabOpen.set(true);
    this.sidebarVisible.set(true);
    this.#persist();
  }

  /** Show a tab in the lower pane, or close the pane when that tab is already shown. */
  /** Show a tab without toggling it closed: reveals and Find in Files. */
  openSidebarTab(id: string): void {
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
    this.#persist();
  }

  #applyOverlay(value: unknown): boolean {
    const saved = object(value);
    const next = {
      active: Object.fromEntries(
        Object.entries(object(saved.active)).filter((entry): entry is [string, string] => typeof entry[1] === "string"),
      ),
      focused: typeof saved.focused === "string" ? saved.focused : null,
      // The Agents tree is not a tab; older layouts named it here.
      sidebarTab: typeof saved.sidebarTab === "string" && saved.sidebarTab !== "agents" ? saved.sidebarTab : "files",
      sidebarVisible: typeof saved.sidebarVisible === "boolean" ? saved.sidebarVisible : true,
      sidebarTabOpen: typeof saved.sidebarTabOpen === "boolean" ? saved.sidebarTabOpen : saved.sidebarTab !== "agents",
    };
    if (JSON.stringify(next) === JSON.stringify(this.#overlay)) return false;
    this.#overlay = next;
    this.sidebarTab.set(next.sidebarTab);
    this.sidebarVisible.set(next.sidebarVisible);
    this.sidebarTabOpen.set(next.sidebarTabOpen);
    return true;
  }

  #applyLayout(layout: LayoutNode | null): void {
    let next = layout;
    if (next) {
      for (const group of groups(next)) {
        const selected = this.#overlay.active[group.id];
        if (selected && group.panes.some(({ id }) => id === selected)) next = activate(next, selected);
      }
    }
    this.layout.set(next);
    const focused = this.#overlay.focused;
    this.focused.set(next && focused && findPane(next, focused) ? focused : this.#firstPane());
    this.#cache();
  }

  #cache(): void {
    writeLocal(STORAGE_KEY, { layout: this.layout.get(), overlay: this.#overlay });
  }

  #persist(): void {
    const layout = this.layout.get();
    this.#overlay = {
      active: Object.fromEntries(layout ? groups(layout).map((g) => [g.id, g.active]) : []),
      focused: this.focused.get(),
      sidebarTab: this.sidebarTab.get(),
      sidebarVisible: this.sidebarVisible.get(),
      sidebarTabOpen: this.sidebarTabOpen.get(),
    };
    this.preferences?.set("device", "workspace", this.#overlay);
    this.#cache();
  }
}
