//! Host folders, files and Git checkouts the daemon watches for this client.
//!
//! Holders name a path and get a callback when it may have changed; they read it again
//! themselves. The daemon confirms each path it can watch, so `watched` is false (and the
//! holder keeps polling) for paths it cannot, for a hidden page and for older daemons.

import type { Hub } from "./hub";

/** "armed" starts a watch: whatever changed just before it went unseen. */
type WatchEvent = "armed" | "changed" | "lost";
type Kind = "directory" | "file" | "checkout";
type Listener = (event: WatchEvent) => void;

/**
 * Holders still read a watched path this often, for changes the daemon's kernel did not
 * see. Repeating the request as often picks up folders that were missing or replaced.
 */
export const WATCHED_POLL_MS = 60_000;

interface Entry {
  readonly kind: Kind;
  readonly path: string;
  readonly listeners: Set<Listener>;
}

export class FileWatches {
  readonly #entries = new Map<string, Entry>();
  /** Entry keys; a folder and the checkout rooted at it are confirmed apart. */
  readonly #armed = new Set<string>();
  #enabled = true;
  #requested = false;
  #scheduled = false;
  #repeat: ReturnType<typeof setInterval> | undefined;

  constructor(readonly hub: Hub) {
    hub.onConnected(() => {
      this.#armed.clear();
      this.#requested = false;
      this.#schedule();
    });
    hub.page.subscribe(() => this.#send());
    hub.on("filesChanged", (report) => {
      this.#apply(["directory", "file"], report);
      this.#apply(["checkout"], {
        armed: report.armedCheckouts,
        changed: report.changedCheckouts,
        lost: report.lostCheckouts,
      });
    });
  }

  #apply(
    kinds: readonly Kind[],
    { armed, changed, lost }: Record<"armed" | "changed" | "lost", readonly string[]>,
  ): void {
    if (!this.#enabled) return;
    // One call per path, however many ways it was reported.
    const events = new Map<string, WatchEvent>();
    for (const path of armed) events.set(path, "armed");
    for (const path of changed) events.set(path, "changed");
    for (const path of lost) events.set(path, "lost");
    const held = [...events].flatMap(([path, event]) =>
      kinds.flatMap((kind) => {
        const key = entryKey(kind, path);
        const entry = this.#entries.get(key);
        if (!entry) return [];
        if (event === "lost") this.#armed.delete(key);
        else if (armed.includes(path)) this.#armed.add(key);
        return [{ entry, event }];
      }),
    );
    for (const { entry, event } of held) for (const listener of [...entry.listeners]) listener(event);
  }

  /** Off, everything polls as if the daemon could watch nothing. */
  setEnabled(enabled: boolean): void {
    if (enabled === this.#enabled) return;
    this.#enabled = enabled;
    this.#send();
  }

  /** Whether the daemon reports this path's changes now. */
  watched(kind: Kind, path: string): boolean {
    return this.hub.connected && !this.hub.page.hidden() && this.#armed.has(entryKey(kind, path));
  }

  /** A folder reports added, removed and renamed entries; a file, any write; a checkout, its status. */
  watch(kind: Kind, path: string, listener: Listener): () => void {
    const key = entryKey(kind, path);
    let entry = this.#entries.get(key);
    if (!entry) {
      entry = { kind, path, listeners: new Set() };
      this.#entries.set(key, entry);
      this.#schedule();
    }
    const held = entry;
    // Two holders may pass the same function.
    const own: Listener = (event) => listener(event);
    held.listeners.add(own);
    return () => {
      if (!held.listeners.delete(own) || held.listeners.size) return;
      this.#entries.delete(key);
      this.#schedule();
    };
  }

  /** Gather one render's changes into one request. */
  #schedule(): void {
    if (this.#scheduled) return;
    this.#scheduled = true;
    queueMicrotask(() => {
      this.#scheduled = false;
      this.#send();
    });
  }

  #send(): void {
    // A hidden page reads nothing, so it watches nothing; showing it arms everything again.
    const idle = !this.#enabled || this.hub.page.hidden();
    const entries = idle ? [] : [...this.#entries.values()];
    for (const key of this.#armed) if (idle || !this.#entries.has(key)) this.#armed.delete(key);
    this.#syncRepeat(entries.length > 0);
    if (!this.hub.connected || (!entries.length && !this.#requested)) return;
    const of = (kind: Kind) => entries.filter((entry) => entry.kind === kind).map(({ path }) => path);
    this.#requested =
      this.hub.send({
        case: "watch",
        value: { directories: of("directory"), files: of("file"), checkouts: of("checkout") },
      }) && entries.length > 0;
  }

  #syncRepeat(wanted: boolean): void {
    if (wanted && this.#repeat === undefined) this.#repeat = setInterval(() => this.#send(), WATCHED_POLL_MS);
    else if (!wanted && this.#repeat !== undefined) {
      clearInterval(this.#repeat);
      this.#repeat = undefined;
    }
  }
}

const entryKey = (kind: Kind, path: string) => `${kind} ${path}`;
