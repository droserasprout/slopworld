//! Apply desktop window preferences; release browser radio when the page goes away.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { AppContext } from "../app/context";
import { Value } from "../hub/value";
import { describeError } from "../protocol/wire";
import { bindBrowserFullscreen } from "./fullscreen";

export const windowError = new Value("");

/** WebKit's inspector for the desktop window. */
export function openDevtools(): void {
  invoke("window_open_devtools").catch((error) => windowError.set(describeError(error)));
}

export function bindWindow(app: AppContext): void {
  const {
    hub,
    services: { preferences, jukebox },
  } = app;
  if (hub.transport.kind === "browser") {
    bindBrowserFullscreen();
    window.addEventListener("pagehide", () => {
      // Browser radio belongs to this page, whichever status widgets are mounted.
      jukebox.closeLocal();
    });
    return;
  }

  const desktop = getCurrentWindow();
  let last: [boolean, boolean] | undefined;
  let update = Promise.resolve();
  let revision = 0;
  const apply = () => {
    const { fullscreen, inhibitScreensaver } = preferences.layers.get().device;
    const next: [boolean, boolean] = [fullscreen !== false, inhibitScreensaver !== false];
    if (last?.[0] === next[0] && last[1] === next[1]) return;
    last = next;
    const request = ++revision;
    update = update.then(async () => {
      if (request !== revision) return;
      try {
        await desktop.setFullscreen(next[0]);
        if (request !== revision) return;
        await invoke("window_inhibit_idle", { enabled: next[1] });
        if (request === revision) windowError.set("");
      } catch (error) {
        if (request === revision) windowError.set(describeError(error));
      }
    });
  };
  preferences.layers.subscribe(apply);
  apply();
  followDocumentTitle((title) => desktop.setTitle(title));
}

/** The webview does not name its window: copy `document.title` to it on every change. */
function followDocumentTitle(setTitle: (title: string) => Promise<void>): void {
  let shown: string | undefined;
  const sync = () => {
    const title = document.title || "SlopWorld";
    if (title === shown) return;
    shown = title;
    setTitle(title).catch((error) => windowError.set(describeError(error)));
  };
  new MutationObserver(sync).observe(document.head, { subtree: true, childList: true, characterData: true });
  sync();
}
