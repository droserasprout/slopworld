//! Notice a newer client build served by the daemon (a daemon upgrade, a redeploy, or a
//! worktree rebuilt by `vite build --watch` behind `SLOPD_WEB_DIR`); the status bar offers
//! a reload. The entry script's content hash names the build; index.html is never cached.
//!
//! A page still running the old build also asks for lazily loaded chunks (the code
//! editor, grammars, fence colouring) that the new bundle no longer holds, so the first
//! `import()` of each fails. When the served build explains such a failure, the page
//! reloads once by itself, unless that would drop something unsaved; then only the
//! status bar offer stays.

import { Value } from "../hub/value";

/** Set once a newer build is served; the status bar shows its reload button. */
export const clientUpdate = new Value(false);

/** Shown in place of a lazily loaded part of the client that failed to load. */
export const FAILED_PART = "Could not load this part of SlopWorld. If SlopWorld was just updated, reload the page.";

const INTERVAL_MS = 10_000;
const ENTRY = /\/assets\/index-[\w-]+\.js/;
/** Chrome, Firefox and Safari word a failed module fetch differently; Vite words a failed CSS preload. */
const FAILED_IMPORT = /dynamically imported module|Importing a module script failed|Unable to preload CSS/i;
/** In `sessionStorage`: when this tab last reloaded by itself. */
const RELOAD_STAMP = "slopworld.staleBundleReload";
/** No second automatic reload this soon: a bundle that is itself broken must not loop. */
const RELOAD_GUARD_MS = 5 * 60_000;

function currentEntry(doc: Pick<Document, "querySelectorAll"> = document): string | undefined {
  for (const script of doc.querySelectorAll<HTMLScriptElement>("script[type=module][src]")) {
    const entry = ENTRY.exec(new URL(script.src, location.href).pathname)?.[0];
    if (entry) return entry;
  }
  return undefined;
}

export function servedEntry(html: string): string | undefined {
  return ENTRY.exec(html)?.[0];
}

/** The entry script index.html names now; undefined when it cannot be read. */
async function fetchServedEntry(): Promise<string | undefined> {
  const response = await fetch("./", { cache: "no-store", credentials: "same-origin", redirect: "error" });
  return response.ok ? servedEntry(await response.text()) : undefined;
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
      const served = await fetchServedEntry();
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

/** A rejected `import()` or Vite chunk preload: the module file could not be fetched. */
export function isFailedImport(error: unknown): boolean {
  return error instanceof Error && FAILED_IMPORT.test(error.message);
}

/**
 * Take this tab's one automatic reload. False when one happened within the guard, or
 * when the tab cannot remember that it did: without the stamp, a reload could loop.
 */
export function claimReload(storage: Pick<Storage, "getItem" | "setItem"> | undefined, now: number): boolean {
  try {
    if (!storage) return false;
    const last = Number(storage.getItem(RELOAD_STAMP));
    if (last && Math.abs(now - last) < RELOAD_GUARD_MS) return false;
    storage.setItem(RELOAD_STAMP, String(now));
    return true;
  } catch {
    return false;
  }
}

export interface StaleBundlePage {
  /** The entry script this page runs; undefined in the dev server and the desktop shell. */
  readonly running: string | undefined;
  /** The entry script index.html names now. */
  served(): Promise<string | undefined>;
  /** A reload would drop something unsaved: an editor's draft or an open dialog. */
  unsaved(): boolean;
  reload(): void;
  readonly storage: Pick<Storage, "getItem" | "setItem"> | undefined;
  now(): number;
}

/**
 * Handle a failed import: when the daemon serves a newer build, offer the reload and,
 * with nothing unsaved and no recent automatic reload, take it. A failure the served
 * build does not explain (offline, a daemon restart) is left to the caller's error.
 */
export function staleBundleRecovery(page: StaleBundlePage): (error: unknown) => Promise<void> {
  let checking = false;
  let reloading = false;
  return async (error) => {
    if (!page.running || checking || reloading || !isFailedImport(error)) return;
    checking = true;
    try {
      const served = await page.served();
      if (!served || served === page.running) return;
      clientUpdate.set(true);
      if (page.unsaved() || !claimReload(page.storage, page.now())) return;
      reloading = true;
      page.reload();
    } catch {
      // The daemon is unreachable: nothing says the build changed.
    } finally {
      checking = false;
    }
  };
}

let recover: ((error: unknown) => Promise<void>) | undefined;

/**
 * Recover from failed imports for the life of the page: Vite reports its own failed
 * chunk loads, and an unhandled rejected `import()` reports itself.
 */
export function watchStaleBundle(unsaved: () => boolean): void {
  let storage: Storage | undefined;
  try {
    storage = sessionStorage;
  } catch {
    // Storage is blocked: `claimReload` then never reloads.
  }
  recover = staleBundleRecovery({
    running: currentEntry(),
    served: fetchServedEntry,
    unsaved,
    reload: () => location.reload(),
    storage,
    now: () => Date.now(),
  });
  // Left not default-prevented: the import still rejects, so its caller shows its error.
  window.addEventListener("vite:preloadError", (event) => void recover?.(event.payload));
  window.addEventListener("unhandledrejection", (event) => {
    if (isFailedImport(event.reason)) void recover?.(event.reason);
  });
}

/** Report a lazily loaded module that failed to import; other errors are ignored. */
export function noteFailedImport(error: unknown): void {
  void recover?.(error);
}
