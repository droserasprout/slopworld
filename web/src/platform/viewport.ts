//! Fit the app to the part of the screen the soft keyboard leaves visible.
//!
//! Mobile browsers open the keyboard over the page: the layout viewport keeps its
//! height and only the visual viewport shrinks (iOS Safari pans the page instead).
//! `--viewport-h` follows the visual viewport, so the shell shrinks with it and a
//! terminal refits its rows above the keyboard, keeping the prompt in sight.
//! The same gap tells whether the keyboard is up (`softKeyboardOpen`).

/** The height the shell should take: the visible height, unless the user has pinch-zoomed. */
export function shellHeight(view: { height: number; scale: number }, layoutHeight: number): number {
  // Zooming shrinks the visual viewport too; the shell keeps its full height then.
  return Math.abs(view.scale - 1) > 0.01 ? layoutHeight : Math.round(Math.min(view.height, layoutHeight));
}

/** Taller than any browser toolbar that slides away, shorter than any soft keyboard. */
const KEYBOARD_MIN_HEIGHT = 120;

/** Whether the visual viewport leaves out a keyboard-sized band of the layout viewport. */
export function keyboardCovers(view: { height: number; scale: number }, layoutHeight: number): boolean {
  return Math.abs(view.scale - 1) <= 0.01 && layoutHeight - view.height >= KEYBOARD_MIN_HEIGHT;
}

/**
 * Whether the soft keyboard is up. The viewport follows the keyboard only once it has
 * moved, so a tap that blurs a text field still reads the state from before the tap.
 */
export function softKeyboardOpen(): boolean {
  const view = globalThis.visualViewport;
  return !!view && keyboardCovers(view, window.innerHeight);
}

export function bindVisualViewport(): void {
  const view = window.visualViewport;
  if (!view) return;
  const root = document.documentElement;
  const apply = () => {
    root.style.setProperty("--viewport-h", `${shellHeight(view, window.innerHeight)}px`);
    root.toggleAttribute("data-soft-keyboard", keyboardCovers(view, window.innerHeight));
    // The page itself never scrolls; undo the pan that brings a focused input into view.
    if (view.scale <= 1.01 && (window.scrollX || window.scrollY)) window.scrollTo(0, 0);
  };
  view.addEventListener("resize", apply);
  view.addEventListener("scroll", apply);
  apply();
}
