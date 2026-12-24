//! Touch long-press opens SlopWorld's menus where they are bound to `contextmenu`.
//!
//! iOS Safari never fires `contextmenu` for a touch long-press, so the agent rows, screen lists and
//! the names in the top bar and pane headers, whose menus open only from that event, had none on an iPhone.
//! A held, still touch inside `TOUCH_MENU_SCOPE` dispatches a `contextmenu` at the press
//! point, so every row keeps a single menu handler. The terminal and the board have
//! their own touch gestures and stay outside the scope. `contextMenu.ts` owns which
//! targets keep the browser's own menu; those are left alone here too.

import { nativeContextMenuAllowed } from "./contextMenu";

export const TOUCH_MENU_HOLD_MS = 450;
/** Movement beyond this many CSS pixels is a scroll or a drag, not a hold. */
const TOUCH_MENU_SLOP_PX = 8;
/** How long after the held press ends its trailing click is still swallowed. */
const TRAILING_CLICK_MS = 700;
export const TOUCH_MENU_SCOPE =
  ".sidebar, .topbar-context, .pane-head, .reader-path, .code-column, .library-list, .tasks-list, .runs-list, .flows-list";

export interface PressClock {
  set(run: () => void, ms: number): number;
  clear(id: number): void;
}

interface Press<T> {
  id: number;
  target: T;
  x: number;
  y: number;
  timer: number;
}

/**
 * One touch at a time: a press that stays within the slop for the hold time opens the
 * menu once. After that, until the next press or shortly after it ends, `held` is true
 * and the press's own click, native `contextmenu` (Android) and drag must be swallowed.
 */
export class TouchMenuPress<T> {
  readonly #clock: PressClock;
  readonly #open: (target: T, x: number, y: number) => void;
  #press: Press<T> | null = null;
  #held = false;
  #release = 0;

  constructor(clock: PressClock, open: (target: T, x: number, y: number) => void) {
    this.#clock = clock;
    this.#open = open;
  }

  get held(): boolean {
    return this.#held;
  }

  /** What the unfinished hold was pressed on, if one is pending. */
  get pending(): T | null {
    return this.#press?.target ?? null;
  }

  /** A new press of any kind; `target` null when it is not one this recogniser handles. */
  down(id: number, target: T | null, x: number, y: number): void {
    this.reset();
    if (target === null) return;
    const press: Press<T> = { id, target, x, y, timer: 0 };
    press.timer = this.#clock.set(() => {
      if (this.#press !== press) return;
      this.#press = null;
      this.#held = true;
      this.#open(press.target, press.x, press.y);
    }, TOUCH_MENU_HOLD_MS);
    this.#press = press;
  }

  move(id: number, x: number, y: number): void {
    const press = this.#press;
    if (!press || press.id !== id) return;
    if (Math.hypot(x - press.x, y - press.y) > TOUCH_MENU_SLOP_PX) this.#cancel();
  }

  /** The pointer lifted or the browser took it (scroll, drag): an unfinished hold is dropped. */
  end(id: number): void {
    if (this.#press?.id === id) this.#cancel();
    if (this.#held && !this.#release)
      this.#release = this.#clock.set(() => {
        this.#release = 0;
        this.#held = false;
      }, TRAILING_CLICK_MS);
  }

  /** Something else moved the view (a scroll): no hold can complete now. */
  cancel(): void {
    this.#cancel();
  }

  reset(): void {
    this.#cancel();
    if (this.#release) this.#clock.clear(this.#release);
    this.#release = 0;
    this.#held = false;
  }

  #cancel(): void {
    if (this.#press) this.#clock.clear(this.#press.timer);
    this.#press = null;
  }
}

const windowClock: PressClock = {
  set: (run, ms) => window.setTimeout(run, ms),
  clear: (id) => window.clearTimeout(id),
};

function holdTarget(event: PointerEvent): Element | null {
  if (event.pointerType !== "touch" || !event.isPrimary || event.button !== 0) return null;
  const target = event.target instanceof Element ? event.target : null;
  if (!target?.closest(TOUCH_MENU_SCOPE) || nativeContextMenuAllowed(target)) return null;
  return target;
}

/** Installs the recogniser on the window, ahead of the page's own capture listeners. */
export function installTouchMenus(): void {
  const press = new TouchMenuPress<Element>(windowClock, (target, x, y) => {
    navigator.vibrate?.(10);
    const init = { bubbles: true, cancelable: true, composed: true, button: 2, clientX: x, clientY: y };
    target.dispatchEvent(new MouseEvent("contextmenu", init));
  });
  const capture = { capture: true };
  window.addEventListener("pointerdown", (e) => press.down(e.pointerId, holdTarget(e), e.clientX, e.clientY), capture);
  window.addEventListener("pointermove", (e) => press.move(e.pointerId, e.clientX, e.clientY), capture);
  window.addEventListener("pointerup", (e) => press.end(e.pointerId), capture);
  window.addEventListener("pointercancel", (e) => press.end(e.pointerId), capture);
  // Only a scroll that moves the pressed row (the page, or a list around it) ends the hold;
  // a terminal or ticker scrolling elsewhere does not.
  window.addEventListener(
    "scroll",
    (e) => {
      const row = press.pending;
      const scroller = e.target;
      if (row && (scroller instanceof Document || (scroller instanceof Node && scroller.contains(row)))) press.cancel();
    },
    capture,
  );
  // After a hold opened a menu, the same press must not also act as a tap (open the
  // session, fold the floating sidebar), open the native menu, or start a row drag.
  // Before it, a native menu (Android) or a drag that came first wins the press.
  const swallow = (e: Event) => {
    if (!e.isTrusted) return;
    if (!press.held) {
      if (e.type !== "click") press.cancel();
      return;
    }
    e.preventDefault();
    e.stopImmediatePropagation();
  };
  for (const type of ["click", "contextmenu", "dragstart"]) window.addEventListener(type, swallow, capture);
}
