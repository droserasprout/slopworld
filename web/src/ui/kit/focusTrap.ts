//! Which elements of a modal dialog take part in Tab, and where Tab goes at its edges.
//! `Dialogs.tsx` owns the frame and its key handling; this module only decides.

/** Candidates for keyboard focus; `isTabbable` drops the ones Tab skips. */
const CANDIDATES =
  "a[href], input, textarea, select, button, [tabindex], [contenteditable=''], [contenteditable='true']";

/** The parts of an `HTMLElement` the decision reads. */
interface TabbableProbe {
  readonly tabIndex: number;
  readonly offsetParent: Element | null;
  matches(selector: string): boolean;
  closest(selector: string): Element | null;
}

/**
 * Tab reaches the element: not `tabindex="-1"` (the title bar's close cross, a
 * tablist's inactive tabs), not disabled (itself or by a fieldset), rendered, and
 * not inside an inert subtree.
 */
export function isTabbable(el: TabbableProbe): boolean {
  return el.tabIndex >= 0 && !el.matches(":disabled") && el.offsetParent !== null && !el.closest("[inert]");
}

/** The elements Tab visits inside `root`, in document order. */
export function tabbables(root: ParentNode): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(CANDIDATES)].filter(isTabbable);
}

/**
 * Where Tab must be redirected to keep focus inside, as an index into the tabbable
 * list; null lets the browser move focus itself. `at` is the focused element's index,
 * -1 when focus is on something Tab skips (or outside the list).
 */
export function trapTarget(count: number, at: number, backward: boolean): number | null {
  if (count === 0) return null;
  if (backward) return at <= 0 ? count - 1 : null;
  return at < 0 || at === count - 1 ? 0 : null;
}
