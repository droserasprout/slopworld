//! Browser fullscreen (mod `LinuxGameWindow` in a browser: "Use browser fullscreen").
//! Where the Keyboard Lock API exists (Chromium), fullscreen also captures Escape so
//! it reaches terminals and dialogs; holding Escape still leaves fullscreen. Elsewhere
//! the browser keeps Escape for itself.

import { Value } from "../hub/value";

interface KeyboardLock {
  lock(codes?: string[]): Promise<void>;
  unlock(): void;
}

const keyboard = (): KeyboardLock | undefined =>
  (globalThis.navigator as Navigator & { keyboard?: Partial<KeyboardLock> } | undefined)?.keyboard?.lock
    ? (navigator as unknown as { keyboard: KeyboardLock }).keyboard
    : undefined;

/** Whether Escape stays with the page in fullscreen (a long press leaves). */
export const escapeCaptured = (): boolean => keyboard() !== undefined;

/** The document is fullscreen; follows the browser's own exits too. */
export const browserFullscreen = new Value(false);

/** Must run from a key or click: the Fullscreen API needs that user gesture. */
export function setBrowserFullscreen(on: boolean): void {
  if (on && !document.fullscreenElement) void document.documentElement.requestFullscreen?.().catch(() => undefined);
  else if (!on && document.fullscreenElement) void document.exitFullscreen().catch(() => undefined);
}

export function bindBrowserFullscreen(): void {
  const sync = () => {
    const on = !!document.fullscreenElement;
    browserFullscreen.set(on);
    const lock = keyboard();
    if (!lock) return;
    if (on) void lock.lock(["Escape"]).catch(() => undefined);
    else lock.unlock();
  };
  document.addEventListener("fullscreenchange", sync);
  sync();
}
