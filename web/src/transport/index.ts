//! Transport selection: the Tauri shell when its IPC bridge is present, otherwise the browser.

import { BrowserTransport } from "./browser";
import { TauriTransport } from "./tauri";
import type { Transport } from "./types";

export function selectTransport(): Transport {
  return "__TAURI_INTERNALS__" in globalThis ? new TauriTransport() : new BrowserTransport();
}

export * from "./types";
