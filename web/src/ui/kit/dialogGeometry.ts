//! Dialog frame geometry: moving by the title and resizing by the corner grip
//! (`UiWindow.draggable`, `Window.resizeable` with `WindowResizer.minWindowSize`).
//!
//! `Dialogs.tsx` owns the pointer gestures; this module only clamps rectangles so a
//! dialog stays reachable inside the viewport.

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

export interface Size {
  readonly width: number;
  readonly height: number;
}

/** `UiWindow.MinimumSize` default. */
export const DEFAULT_MIN_SIZE: Size = { width: 150, height: 150 };

/** How much of a moved dialog must stay on screen so its title can be grabbed again. */
const KEEP_VISIBLE = 48;

/** Move `start` by a pointer delta, keeping part of the title inside the viewport. */
export function moveRect(start: Rect, dx: number, dy: number, viewport: Size, titleHeight: number): Rect {
  const keep = Math.min(KEEP_VISIBLE, start.width);
  const x = clamp(start.x + dx, keep - start.width, viewport.width - keep);
  const y = clamp(start.y + dy, 0, Math.max(0, viewport.height - Math.min(titleHeight, start.height)));
  return { ...start, x, y };
}

/**
 * Grow or shrink `start` from its bottom-right corner. The minimum never exceeds the
 * viewport (as the mod caps `minWindowSize` at the screen), and the corner never leaves it.
 */
export function resizeRect(start: Rect, dx: number, dy: number, min: Size, viewport: Size): Rect {
  const minWidth = Math.min(min.width, viewport.width);
  const minHeight = Math.min(min.height, viewport.height);
  const width = clamp(start.width + dx, minWidth, Math.max(minWidth, viewport.width - start.x));
  const height = clamp(start.height + dy, minHeight, Math.max(minHeight, viewport.height - start.y));
  return { ...start, width, height };
}

function clamp(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), Math.max(low, high));
}
