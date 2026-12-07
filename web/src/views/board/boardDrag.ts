//! Pointer gestures on the board: a press on a
//! card or a list header becomes a click, or a drag once the mouse travels a few
//! pixels (touch: after a short hold, so a swipe still scrolls). While dragging, the
//! controller finds the insertion point from the rendered lists, scrolls the board
//! and the list under the pointer near their edges, and Escape cancels. Framework
//! free: the view renders `state` and commits what `drop` returns.

import { Value } from "../../hub/value";

export type DragKind = "card" | "column";

export interface DragState {
  readonly kind: DragKind;
  readonly id: string;
  /** Every card that moves: the grabbed one, or the selection it belongs to, in board order. */
  readonly group: readonly string[];
  /** Pointer position and the grab offset inside the dragged element. */
  readonly x: number;
  readonly y: number;
  readonly offsetX: number;
  readonly offsetY: number;
  readonly width: number;
  readonly height: number;
  /** Where it would land: the list, and the visible item it goes before (empty appends). */
  readonly column: string | null;
  readonly before: string | null;
}

export interface DragDrop {
  readonly kind: DragKind;
  readonly id: string;
  readonly group: readonly string[];
  readonly column: string;
  readonly before: string;
}

const MOUSE_SLOP = 5;
const TOUCH_SLOP = 8;
const TOUCH_HOLD_MS = 300;
const EDGE = 48;
const EDGE_SPEED = 900;

interface Press {
  readonly kind: DragKind;
  readonly id: string;
  readonly element: HTMLElement;
  readonly pointer: number;
  readonly touch: boolean;
  readonly startX: number;
  readonly startY: number;
  held: boolean;
  timer?: ReturnType<typeof setTimeout>;
}

export class BoardDrag {
  readonly state = new Value<DragState | null>(null);
  #press: Press | null = null;
  #frame = 0;
  #lastFrame = 0;
  #detach: (() => void) | null = null;
  #justDropped = false;

  constructor(
    private readonly lists: () => HTMLElement | undefined,
    /** `toggle`: Ctrl (Cmd on macOS) was held, which adds or removes the card from the selection. */
    private readonly onClick: (kind: DragKind, id: string, toggle: boolean) => void,
    private readonly onDrop: (drop: DragDrop) => void,
    /** The cards that travel with a grabbed card; just the card by default. */
    private readonly group: (kind: DragKind, id: string) => readonly string[] = (_kind, id) => [id],
  ) {}

  get active(): boolean {
    return this.state.get() !== null;
  }

  /** A click right after a drag ends belongs to the drag, not to what lies under it. */
  suppressClick(): boolean {
    return this.active || this.#justDropped;
  }

  /** Start tracking a press; `draggable` false keeps it a click (read-only boards). */
  press(event: PointerEvent, kind: DragKind, id: string, element: HTMLElement, draggable: boolean): void {
    if (event.button !== 0 || this.#press || this.active) return;
    const touch = event.pointerType === "touch";
    const press: Press = {
      kind,
      id,
      element,
      pointer: event.pointerId,
      touch,
      startX: event.clientX,
      startY: event.clientY,
      held: false,
    };
    this.#press = press;
    if (touch && draggable)
      press.timer = setTimeout(() => {
        press.held = true;
        this.#begin(press.startX, press.startY);
      }, TOUCH_HOLD_MS);

    const move = (e: PointerEvent) => {
      if (e.pointerId !== press.pointer) return;
      if (this.active) {
        this.#move(e.clientX, e.clientY);
        return;
      }
      const distance = Math.hypot(e.clientX - press.startX, e.clientY - press.startY);
      if (touch) {
        // A swipe before the hold ends is a scroll, not a drag or a tap.
        if (!press.held && distance > TOUCH_SLOP) this.#release();
      } else if (draggable && distance > MOUSE_SLOP) {
        this.#begin(press.startX, press.startY);
        this.#move(e.clientX, e.clientY);
      }
    };
    const up = (e: PointerEvent) => {
      if (e.pointerId !== press.pointer) return;
      const dragging = this.active;
      if (dragging) this.#finish(e.clientX, e.clientY);
      this.#release();
      if (!dragging && !press.held) this.onClick(kind, id, e.ctrlKey || e.metaKey);
    };
    const cancel = (e: PointerEvent) => {
      if (e.pointerId === press.pointer) this.cancel();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || !this.active) return;
      e.preventDefault();
      e.stopPropagation();
      this.cancel();
    };
    // The pressed item leaves its slot once dragged, and its touches keep targeting it
    // there: a listener on the board would no longer hear them.
    const touchMove = (e: TouchEvent) => {
      if (this.active) e.preventDefault();
    };
    if (touch) element.addEventListener("touchmove", touchMove, { passive: false });
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    this.#detach = () => {
      element.removeEventListener("touchmove", touchMove);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
    };
  }

  /**
   * Keep the board still under a touch drag: the finger moves the card alone. A
   * blocking listener must cover the board before the touch starts, or the browser
   * pans without waiting for the press's own listener to cancel the move.
   */
  holdTouch(element: HTMLElement): () => void {
    const touchMove = (e: TouchEvent) => {
      if (this.active) e.preventDefault();
    };
    element.addEventListener("touchmove", touchMove, { passive: false });
    return () => element.removeEventListener("touchmove", touchMove);
  }

  /** Drop the gesture without moving anything. */
  cancel(): void {
    this.#release();
  }

  /** The dragged item vanished or the board changed under it. */
  invalidate(exists: (kind: DragKind, id: string) => boolean): boolean {
    const state = this.state.get();
    if (!state || exists(state.kind, state.id)) return false;
    this.cancel();
    return true;
  }

  #begin(x: number, y: number): void {
    const press = this.#press;
    if (!press) return;
    const box = press.element.getBoundingClientRect();
    this.state.set({
      kind: press.kind,
      id: press.id,
      group: press.kind === "card" ? this.group(press.kind, press.id) : [press.id],
      x,
      y,
      offsetX: x - box.left,
      offsetY: y - box.top,
      width: box.width,
      height: box.height,
      column: null,
      before: null,
    });
    this.#retarget();
    this.#lastFrame = performance.now();
    this.#frame = requestAnimationFrame((now) => this.#scroll(now));
  }

  #move(x: number, y: number): void {
    const state = this.state.get();
    if (!state) return;
    this.state.set({ ...state, x, y });
    this.#retarget();
  }

  #finish(x: number, y: number): void {
    this.#move(x, y);
    const state = this.state.get();
    if (!state?.column || state.before === null) return;
    this.onDrop({ kind: state.kind, id: state.id, group: state.group, column: state.column, before: state.before });
  }

  #release(): void {
    const press = this.#press;
    if (press?.timer) clearTimeout(press.timer);
    this.#press = null;
    this.#detach?.();
    this.#detach = null;
    cancelAnimationFrame(this.#frame);
    // The click that ends a drag is dispatched with its pointerup, before any timer runs.
    if (this.active) {
      this.#justDropped = true;
      setTimeout(() => {
        this.#justDropped = false;
      });
    }
    this.state.set(null);
  }

  /** Find the insertion point from the rendered lists; the dragged item is not among them. */
  #retarget(): void {
    const state = this.state.get();
    const lists = this.lists();
    if (!state || !lists) return;
    // The view hides the dragged item, but the DOM may not have caught up yet.
    const columns = [...lists.querySelectorAll<HTMLElement>("[data-column]")].filter(
      (column) => state.kind !== "column" || column.dataset.column !== state.id,
    );
    if (state.kind === "column") {
      const after = columns.filter((column) => {
        const box = column.getBoundingClientRect();
        return box.left + box.width / 2 < state.x;
      }).length;
      this.state.set({ ...state, column: state.id, before: columns[after]?.dataset.column ?? "" });
      return;
    }
    const column = nearest(columns, state.x);
    if (!column) {
      this.state.set({ ...state, column: null, before: null });
      return;
    }
    const cards = [...column.querySelectorAll<HTMLElement>("[data-card]")].filter(
      (card) => !state.group.includes(card.dataset.card!),
    );
    const at = cards.filter((card) => {
      const box = card.getBoundingClientRect();
      return box.top + box.height / 2 < state.y;
    }).length;
    this.state.set({ ...state, column: column.dataset.column!, before: cards[at]?.dataset.card ?? "" });
  }

  /** Edge auto-scroll: the board sideways, and the list under the pointer up and down. */
  #scroll(now: number): void {
    const state = this.state.get();
    const lists = this.lists();
    if (!state || !lists) return;
    const step = Math.min(0.05, (now - this.#lastFrame) / 1000) * EDGE_SPEED;
    this.#lastFrame = now;
    let moved = scrollEdge(lists, state.x, "x", step);
    if (state.kind === "card" && state.column) {
      const body = lists.querySelector<HTMLElement>(`[data-column="${CSS.escape(state.column)}"] [data-cards]`);
      if (body) moved = scrollEdge(body, state.y, "y", step) || moved;
    }
    if (moved) this.#retarget();
    this.#frame = requestAnimationFrame((next) => this.#scroll(next));
  }
}

function nearest(columns: readonly HTMLElement[], x: number): HTMLElement | undefined {
  let best: HTMLElement | undefined;
  let distance = Infinity;
  for (const column of columns) {
    const box = column.getBoundingClientRect();
    const d = x < box.left ? box.left - x : x > box.right ? x - box.right : 0;
    if (d < distance) {
      distance = d;
      best = column;
    }
  }
  return best;
}

function scrollEdge(element: HTMLElement, at: number, axis: "x" | "y", step: number): boolean {
  const box = element.getBoundingClientRect();
  const start = axis === "x" ? box.left : box.top;
  const end = axis === "x" ? box.right : box.bottom;
  const direction = at < start + EDGE ? -1 : at > end - EDGE ? 1 : 0;
  if (!direction) return false;
  const before = axis === "x" ? element.scrollLeft : element.scrollTop;
  if (axis === "x") element.scrollLeft += direction * step;
  else element.scrollTop += direction * step;
  return (axis === "x" ? element.scrollLeft : element.scrollTop) !== before;
}
