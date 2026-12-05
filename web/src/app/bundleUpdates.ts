//! Notice a newer client build served by the daemon (a worktree rebuilt by
//! `vite build --watch` behind `SLOPD_WEB_DIR`, or a redeploy); the status bar offers
//! a reload. The entry script's content hash names the build; index.html is never cached.

import { Value } from "../hub/value";

/** Set once a newer build is served; the status bar shows its reload button. */
export const clientUpdate = new Value(false);

const INTERVAL_MS = 10_000;
const ENTRY = /\/assets\/index-[\w-]+\.js/;

export function currentEntry(doc: Pick<Document, "querySelectorAll"> = document): string | undefined {
  for (const script of doc.querySelectorAll<HTMLScriptElement>("script[type=module][src]")) {
    const entry = ENTRY.exec(new URL(script.src, location.href).pathname)?.[0];
    if (entry) return entry;
  }
  return undefined;
}

export function servedEntry(html: string): string | undefined {
  return ENTRY.exec(html)?.[0];
}

export function watchBundleUpdates(offer: () => void): () => void {
  const running = currentEntry();
  // The Vite dev server and the desktop shell have no hashed entry to compare.
  if (!running) return () => {};
  let offered = false;
  let checking = false;
  const check = async () => {
    if (offered || checking || document.hidden) return;
    checking = true;
    try {
      const response = await fetch("./", { cache: "no-store", credentials: "same-origin", redirect: "error" });
      const served = response.ok ? servedEntry(await response.text()) : undefined;
      if (served && served !== running) {
        offered = true;
        offer();
      }
    } catch {
      // Offline or mid-rebuild: the next check retries.
    } finally {
      checking = false;
    }
  };
  const timer = setInterval(() => void check(), INTERVAL_MS);
  const visible = () => void check();
  document.addEventListener("visibilitychange", visible);
  return () => {
    clearInterval(timer);
    document.removeEventListener("visibilitychange", visible);
  };
}
