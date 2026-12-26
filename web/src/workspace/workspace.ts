//! Workspace store: the layout tree, focused pane, sidebar visibility and their persistence.
//!
//! Framework-free; the UI adapts the values to signals. `layout.ts` owns tree
//! operations; this store owns which tree is current, focus rules and saving.
//! Pane structure, active tabs and focus are cached in this browser only, since their
//! IDs name panes of that cached layout; the device overlay owns the sidebar.

import { object, type PreferencesService, readLocal, writeLocal } from "../app/services/preferences";
import { Value } from "../hub/value";
import { narrowScreen } from "../platform/narrow";
import {
  activate,
  addTab,
  closePane,
  findPane,
  findView,
  type Group,
  groups,
  ITEM_VIEWS,
  inCode,
  isScreen,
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
}

interface Selection {
  active: Record<string, string>;
  focused: string | null;
}

interface DeviceLayout {
  sidebarVisible: boolean;
}

export class Workspace {
  readonly layout = new Value<LayoutNode | null>(null);
  readonly focused = new Value<string | null>(null);
  /** The sidebar column, which holds the agent list; the palette's Toggle Sidebar. */
  readonly sidebarVisible = new Value(true);
  /** The agent list covers a narrow screen. Not saved: a phone opens on its last pane. */
  readonly agentsOpen = new Value(false);
  /** Panes with edits not saved yet, for the marks on Code and its Open list. */
  readonly unsaved = new Value<ReadonlySet<string>>(new Set());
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
  #overlay: DeviceLayout = { sidebarVisible: true };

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
    // One pane per item screen: the next run or flow takes the last one's place.
    const item =
      root && ITEM_VIEWS.has(view)
        ? groups(root)
            .flatMap(({ panes }) => panes)
            .find((each) => each.view === view && !this.closeGuards.has(each.id))
        : undefined;
    if (item) return this.replace(item.id, view, props);
    const ref = pane(view, props);
    const focused = this.focused.get();
    const host = root && focused ? findPane(root, focused)?.group.id : undefined;
    const next =
      root && options.side && focused && !isScreen(ref)
        ? splitBeside(root, focused, ref, options.side)
        : addTab(root, ref, host);
    this.#set(next);
    this.focus(ref.id);
    return ref.id;
  }

  /**
   * Replace the props of the focused pane if it shows `view`, else open it. A session that is
   * already open is focused, and one picked from a screen or a file takes the last terminal.
   */
  show(view: string, props: Record<string, string>, options: OpenOptions = {}): string {
    const root = this.layout.get();
    const open =
      root && view === "terminal" && !options.side ? findView(root, view, { session: props.session ?? "" }) : null;
    if (open) {
      this.focus(open.id);
      return open.id;
    }
    const focused = this.focused.get();
    let current = root && focused ? findPane(root, focused)?.pane : undefined;
    if (root && view === "terminal" && current?.view !== view) current = this.lastPane((each) => each.view === view);
    if (current && current.view === view && !options.side && !this.closeGuards.has(current.id)) {
      // Replace, never merge: the pane now shows something else, and props left from
      // the old one (an editor's intent) would misdescribe it.
      this.#set(replacePane(root!, current.id, view, props));
      if (current.id === focused) this.requestFocus();
      else this.focus(current.id);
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
    const shown = closed && successor ? findPane(closed, successor)?.pane : undefined;
    // Only a close that takes focus out of a screen puts the groups back: closed from its Open
    // list, a file in another group must not take the screen away.
    const leaving = focused && shown && !isScreen(shown);
    const next = closed && shown ? activate(leaving ? this.#withoutScreens(closed) : closed, shown.id) : closed;
    // Focus moves first: `#set` sends a focus left on the closed pane to the first group.
    if (focused) this.focused.set(successor ?? (next ? groups(next)[0]!.active : null));
    this.#set(next);
  }

  /** Close every pane of `view` whose subject is gone, except those holding unsaved work. */
  closeShowing(view: string, gone: (props: PaneRef["props"]) => boolean): void {
    const root = this.layout.get();
    if (!root) return;
    for (const each of groups(root).flatMap(({ panes }) => panes))
      if (each.view === view && gone(each.props) && !this.closeGuards.has(each.id)) this.close(each.id);
  }

  /** The pane to show after a close: the last one used for a screen, else the group's neighbor. */
  #successor(layout: LayoutNode, closed: { group: Group; pane: PaneRef }, focused: boolean): string | undefined {
    if (focused && isScreen(closed.pane)) {
      const open = this.#recent.flatMap((id) => findPane(layout, id)?.pane ?? []);
      // Closing a file stays in Code while Code has another pane.
      const last = (inCode(closed.pane) && closed.pane.view !== "browse" && open.filter(inCode).at(-1)) || open.at(-1);
      if (last) return last.id;
    }
    const group = groups(layout).find((each) => each.id === closed.group.id);
    const neighbor = group?.panes.find((each) => each.id === group.active);
    if (!group || !neighbor) return undefined;
    // A screen left behind this pane must not surface by itself.
    if (closed.group.active !== closed.pane.id || !isScreen(neighbor)) return neighbor.id;
    const listed = group.panes.filter((each) => !isScreen(each)).map((each) => each.id);
    return this.#recent.filter((id) => listed.includes(id)).at(-1) ?? listed.at(-1) ?? neighbor.id;
  }

  focus(paneId: string): void {
    const root = this.layout.get();
    const found = root && findPane(root, paneId);
    if (!found) return;
    this.#set(activate(isScreen(found.pane) ? root : this.#withoutScreens(root), paneId));
    this.focused.set(paneId);
    this.requestFocus();
    this.#cache();
  }

  /**
   * Groups showing a screen go back to the pane they showed before it: the user left the
   * screen for a pane, which may be in another group. A group left with only screens, whose
   * file was closed meanwhile, joins another so it takes no room.
   */
  #withoutScreens(root: LayoutNode): LayoutNode {
    let next = root;
    const kept = groups(root).find(({ panes }) => !panes.every(isScreen));
    if (!kept) return root;
    for (const { panes } of groups(root))
      if (panes.every(isScreen)) for (const each of panes) next = movePane(next, each.id, kept.id);
    for (const group of groups(next)) {
      const active = group.panes.find(({ id }) => id === group.active);
      if (!active || !isScreen(active)) continue;
      const rest = group.panes.filter((each) => !isScreen(each)).map(({ id }) => id);
      const back = this.#recent.filter((id) => rest.includes(id)).at(-1) ?? rest.at(-1);
      if (back) next = activate(next, back);
    }
    return next;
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

  /** A screen covers the workspace, so it has no side to show a second copy on. */
  canSplit(): boolean {
    const current = this.focusedPane();
    return !!current && !isScreen(current);
  }

  splitFocused(side: Side): void {
    const current = this.focusedPane();
    if (!current || !this.canSplit()) return;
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

  /** The last pane used that `matches`, else any open one that does. */
  lastPane(matches: (pane: PaneRef) => boolean): PaneRef | undefined {
    const root = this.layout.get();
    if (!root) return undefined;
    const used = this.#recent.flatMap((id) => findPane(root, id)?.pane ?? []).filter(matches);
    return (
      used.at(-1) ??
      groups(root)
        .flatMap(({ panes }) => panes)
        .find(matches)
    );
  }

  setUnsaved(paneId: string, unsaved: boolean): void {
    if (this.unsaved.get().has(paneId) === unsaved) return;
    const next = new Set(this.unsaved.get());
    if (unsaved) next.add(paneId);
    else next.delete(paneId);
    this.unsaved.set(next);
  }

  focusedPane(): PaneRef | null {
    const root = this.layout.get();
    const focused = this.focused.get();
    return (root && focused && findPane(root, focused)?.pane) || null;
  }

  // ---- sidebar -----------------------------------------------------------------

  /** Bumped when keyboard focus should move into the open screen's list or search field. */
  readonly screenFocusRequest = new Value<{ readonly search: boolean; readonly at: number }>({ search: false, at: 0 });

  requestScreenFocus(search = false): void {
    this.screenFocusRequest.set({ search, at: Date.now() });
  }

  /** Set when keyboard focus should move to the sidebar tree (F1), which may not be drawn yet. */
  readonly treeFocusRequest = new Value<{ readonly at: number }>({ at: 0 });

  focusTree(): void {
    this.treeFocusRequest.set({ at: Date.now() });
    this.revealAgents();
  }

  /** Show the agent list: over a narrow screen, else as the sidebar column. */
  revealAgents(): void {
    if (narrowScreen.get()) this.agentsOpen.set(true);
    else if (!this.sidebarVisible.get()) this.toggleSidebar();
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
      sidebarVisible: typeof saved.sidebarVisible === "boolean" ? saved.sidebarVisible : true,
    };
    this.#overlay = next;
    this.sidebarVisible.set(next.sidebarVisible);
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
    this.#overlay = { sidebarVisible: this.sidebarVisible.get() };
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
