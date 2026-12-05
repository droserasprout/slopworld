//! Fit the app to the part of the screen the soft keyboard leaves visible.
//!
//! Mobile browsers open the keyboard over the page: the layout viewport keeps its
//! height and only the visual viewport shrinks (iOS Safari pans the page instead).
//! `--viewport-h` follows the visual viewport, so the shell shrinks with it and a
//! terminal refits its rows above the keyboard, keeping the prompt in sight.

/** The height the shell should take: the visible height, unless the user has pinch-zoomed. */
export function shellHeight(view: { height: number; scale: number }, layoutHeight: number): number {
  // Zooming shrinks the visual viewport too; the shell keeps its full height then.
  return Math.abs(view.scale - 1) > 0.01 ? layoutHeight : Math.round(Math.min(view.height, layoutHeight));
}

export function bindVisualViewport(): void {
  const view = window.visualViewport;
  if (!view) return;
  const root = document.documentElement;
  const apply = () => {
    root.style.setProperty("--viewport-h", `${shellHeight(view, window.innerHeight)}px`);
    // The page itself never scrolls; undo the pan that brings a focused input into view.
    if (view.scale <= 1.01 && (window.scrollX || window.scrollY)) window.scrollTo(0, 0);
  };
  view.addEventListener("resize", apply);
  view.addEventListener("scroll", apply);
  apply();
}
