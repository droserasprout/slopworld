//! Lazy file listings, bounded readers, and file actions over the daemon routes.

import { FileWatches, WATCHED_POLL_MS } from "../../hub/fileWatches";
import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { BrowseResult } from "../../protocol/gen/slopworld_pb";
import { FoldState } from "../../sidebar/browse/checkouts";
import type { BrowseScope, ProjectsService } from "./projects";

export function checkoutPath(root: string, relative: string): string | undefined {
  if (!root.startsWith("/") || relative.split("/").some((part) => part === "." || part === "..")) return;
  if (
    relative &&
    (relative.startsWith("/") || relative.includes("//") || relative.endsWith("/") || relative.includes("\0"))
  )
    return;
  const directory = root.replace(/\/+$/, "") || "/";
  return relative ? `${directory === "/" ? "" : directory}/${relative}` : directory;
}

export function baseName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

export { isImage, isMarkdown } from "../../views/files/fileTypes";

function quote(value: string): string {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

interface TreeListing {
  resource: Resource<BrowseResult>;
  users: number;
  /** The host folder of the last read, and when that was; 0 once a read failed. */
  path?: string;
  readAt: number;
  /** Held while shown, by `${kind} ${path}`. */
  readonly watches: Map<string, () => void>;
}

/** Listings no folder shows any more, kept so reopening one shows it at once. */
const IDLE_LISTINGS = 64;
/** Empty folders of a listing watched for their first entry, which gives them an arrow. */
const WATCHED_EMPTY_DIRS = 32;

export interface FileTarget {
  scope: BrowseScope;
  path: string;
}

export class FilesService {
  readonly listingOptions = new Value({ hidden: false, ignored: false });
  readonly expanded = new Value<ReadonlySet<string>>(new Set());
  /** Folded checkout and project headings. */
  readonly folds = new FoldState();
  /** The row Files should show and highlight. */
  readonly focus = new Value<{ readonly scope: string; readonly path: string } | null>(null);
  readonly #listings = new Map<string, TreeListing>();
  constructor(
    readonly hub: Hub,
    readonly projects: ProjectsService,
    readonly watches = new FileWatches(hub),
  ) {
    this.listingOptions.subscribe(() => this.refresh());
    // A checkout change within a connection, and every newly accepted catalog: listings
    // do not refresh on connect themselves, and must not read before the catalog is current.
    const again = () => {
      if (this.projects.hasCurrentCatalog()) this.refresh();
    };
    this.projects.scopes.subscribe(again);
    this.projects.acceptedGeneration.subscribe(again);
  }

  /** Root Files at a storage folder; a reveal returns to the checkouts. */
  focusStorage(path: string, label: string): void {
    this.focus.set(null);
    this.projects.focusStorage(path, label);
  }

  #path(target: FileTarget): { current: BrowseScope; path: string } {
    const current = this.projects.current(target.scope);
    const path = checkoutPath(current.root, target.path);
    if (!path) throw new Error("Invalid checkout path.");
    return { current, path };
  }

  /** The target's host path while its checkout is shown. */
  hostPath(target: FileTarget): string | undefined {
    try {
      return this.#path(target).path;
    } catch {
      return undefined;
    }
  }

  directoryKey({ scope, path }: FileTarget): string {
    return JSON.stringify([scope.key, scope.root, path]);
  }

  setExpanded(target: FileTarget, open: boolean): void {
    const expanded = new Set(this.expanded.get());
    const key = this.directoryKey(target);
    if (open) expanded.add(key);
    else expanded.delete(key);
    this.expanded.set(expanded);
  }

  /** Open the folders down to `target` in Files and mark it focused. */
  reveal(target: FileTarget): void {
    const { scope, path } = target;
    // A reveal supersedes a focused storage folder.
    if (!scope.key.startsWith("storage:")) this.projects.storageFocus.set(null);
    this.projects.showProject(scope.project);
    const expanded = new Set(this.expanded.get());
    const parts = path ? path.split("/") : [];
    for (let depth = 0; depth < parts.length; depth++) {
      expanded.add(this.directoryKey({ scope, path: parts.slice(0, depth).join("/") }));
    }
    this.expanded.set(expanded);
    this.focus.set({ scope: scope.key, path });
  }

  listing(target: FileTarget): { resource: Resource<BrowseResult>; retain: () => () => void } {
    const key = this.directoryKey(target);
    let listing = this.#listings.get(key);
    if (!listing) {
      const created: TreeListing = {
        users: 0,
        readAt: 0,
        watches: new Map(),
        resource: new Resource(this.hub, {
          // Listings read through the checkout catalog, which refreshes them once current.
          connectRefresh: false,
          load: async (hub) => {
            const { path } = this.#path(target);
            created.path = path;
            created.readAt = Date.now();
            const { hidden, ignored } = this.listingOptions.get();
            const result = await hub
              .call("browse", "GET", {
                query: { path, files: true, hidden, gitignore: !ignored },
              })
              .catch((error: unknown) => {
                // No report announces that another read would succeed.
                created.readAt = 0;
                throw error;
              });
            if (result.path !== path) throw new Error("The daemon resolved this directory to a different path.");
            this.#path(target);
            if (created.users) this.#watchListing(created, result);
            return result;
          },
        }),
      };
      listing = created;
      this.#listings.set(key, listing);
    }
    const entry = listing;
    return {
      resource: entry.resource,
      retain: () => {
        // An idle listing may have been evicted since `listing()`; a user brings it back.
        if (!this.#listings.has(key)) this.#listings.set(key, entry);
        entry.users++;
        const release = entry.resource.retain();
        let released = false;
        return () => {
          if (released) return;
          released = true;
          release();
          if (--entry.users === 0) {
            for (const unwatch of entry.watches.values()) unwatch();
            entry.watches.clear();
            this.#idle(key, entry);
          }
        };
      },
    };
  }

  /** Follow what a listing shows: its entries, its empty folders, its ignore rules. */
  #watchListing(entry: TreeListing, { path, emptyDirs }: BrowseResult): void {
    const within = (name: string) => `${path === "/" ? "" : path}/${name}`;
    // One report can name several of these paths.
    let queued = false;
    const reread = () => {
      if (queued) return;
      queued = true;
      queueMicrotask(() => {
        queued = false;
        if (entry.users) void entry.resource.refresh();
      });
    };
    const wanted = new Map<string, () => () => void>();
    wanted.set(`directory ${path}`, () => this.watches.watch("directory", path, reread));
    for (const directory of emptyDirs.slice(0, WATCHED_EMPTY_DIRS).map(within))
      wanted.set(`directory ${directory}`, () =>
        // This read showed it empty; only a later entry matters.
        this.watches.watch("directory", directory, (event) => event !== "armed" && reread()),
      );
    const rules = within(".gitignore");
    wanted.set(`file ${rules}`, () =>
      this.watches.watch("file", rules, (event) => {
        // Rules reach every folder below; a new watch alone changes none of them.
        if (event === "changed") this.refresh();
      }),
    );
    for (const [key, unwatch] of entry.watches) {
      if (wanted.has(key)) continue;
      unwatch();
      entry.watches.delete(key);
    }
    for (const [key, watch] of wanted) if (!entry.watches.has(key)) entry.watches.set(key, watch());
  }

  /** Read again the shown folders whose changes the daemon does not report. */
  poll(): void {
    for (const { resource, users, path, readAt } of this.#listings.values()) {
      if (!users) continue;
      if (path && this.watches.watched("directory", path) && Date.now() - readAt < WATCHED_POLL_MS) continue;
      void resource.refresh();
    }
  }

  /** Mark a listing most recently used, then evict the oldest idle ones past the limit. */
  #idle(key: string, entry: TreeListing): void {
    if (this.#listings.get(key) !== entry) return;
    this.#listings.delete(key);
    this.#listings.set(key, entry);
    let idle = 0;
    for (const listing of this.#listings.values()) if (!listing.users) idle++;
    for (const [oldest, listing] of this.#listings) {
      if (idle <= IDLE_LISTINGS) break;
      if (listing.users) continue;
      this.#listings.delete(oldest);
      idle--;
    }
  }

  refresh(): void {
    for (const { resource, users } of this.#listings.values()) {
      if (users) void resource.refresh();
    }
  }

  /** A file's text; past the daemon's read limit, its first whole lines and `truncated`. */
  async text(target: FileTarget): Promise<{ text: string; truncated: boolean }> {
    const { current, path } = this.#path(target);
    const reply = await this.hub.call("read", "GET", { query: { path, root: current.root } });
    return { text: reply.text, truncated: reply.truncated };
  }

  /** Whether the path is still a file, and its change stamp. */
  async stat(target: FileTarget): Promise<{ isFile: boolean; stamp: string }> {
    const { current, path } = this.#path(target);
    return this.hub
      .call("fileStat", "GET", { query: { path, root: current.root } })
      .then(({ isFile, stamp }) => ({ isFile, stamp }));
  }

  async image(target: FileTarget): Promise<Uint8Array> {
    const { current, path } = this.#path(target);
    return this.hub.call("image", "GET", { query: { path, root: current.root } }).then((reply) => reply.data);
  }

  /** Replace a file's text; the daemon refuses when the file no longer holds `original`. */
  async saveText(target: FileTarget, original: string, text: string): Promise<void> {
    const { current, path } = this.#path(target);
    await this.#write(() => this.hub.call("saveText", "PUT", { body: { path, root: current.root, original, text } }));
  }

  async mutate(
    target: FileTarget,
    method: "POST" | "PUT" | "DELETE",
    name?: string,
    kind?: "file" | "folder",
  ): Promise<void> {
    const { path } = this.#path(target);
    if (!target.path && method !== "POST") throw new Error("Choose a file or folder inside the checkout.");
    if (method !== "DELETE" && (!name || name === "." || name === ".." || /[/\0]/.test(name))) {
      throw new Error("Enter a single file or folder name.");
    }
    await this.#write(() => this.hub.call("files", method, { body: { path, name, kind } }));
  }

  /**
   * Run a prepared file-action command and return its output. A project's actions run
   * in its scope; only paths outside any project run on the host.
   */
  async runAction(target: FileTarget, command: string): Promise<string> {
    const { current, path } = this.#path(target);
    if (!command.trim()) throw new Error("This file action has no command.");
    return this.#write(async () => {
      const result = await this.hub.call("fileAction", "POST", {
        body: { project: current.project, worktree: current.worktree, path, host: !current.project, command },
      });
      if (!result.ok) throw new Error(result.output || "File action failed.");
      return result.output;
    });
  }

  /** A file action in a held terminal. */
  async actionTerminal(target: FileTarget, command: string): Promise<string> {
    const { current, path } = this.#path(target);
    const host = !current.project;
    return this.#write(async () => {
      const result = await this.hub.call("run", "POST", {
        body: {
          project: current.project,
          worktree: current.worktree,
          host,
          temp: host,
          kind: "shell",
          path,
          command,
          hold: true,
          label: `fa-${baseName(path)}`,
        },
      });
      if (!result.ok || !result.session) throw new Error("The daemon did not start a terminal.");
      return result.session;
    });
  }

  /** "Shell here": a host shell in the folder, even for a sandboxed project. */
  async terminal(target: FileTarget, directory: boolean): Promise<string> {
    const { current, path } = this.#path(target);
    const cwd = directory ? path : path.slice(0, path.lastIndexOf("/")) || "/";
    // Host errands take argv: quote once for bash and again for the daemon splitter.
    // biome-ignore lint/suspicious/noTemplateCurlyInString: the login shell expands it.
    const command = "bash -lc " + quote("cd -- " + quote(cwd) + ' && exec "${SHELL:-bash}"');
    return this.#write(async () => {
      const result = await this.hub.call("run", "POST", {
        body: {
          project: current.project,
          worktree: current.worktree,
          host: true,
          temp: !current.project,
          kind: "shell",
          path: cwd,
          command,
          label: `shell-${baseName(cwd)}`,
        },
      });
      if (!result.ok || !result.session) throw new Error("The daemon did not start a terminal.");
      return result.session;
    });
  }

  async #write<T>(run: () => Promise<T>): Promise<T> {
    const generation = this.hub.generation;
    try {
      const result = await run();
      if (this.hub.generation !== generation)
        throw new Error("The connection changed. Check the refreshed file listing.");
      return result;
    } finally {
      if (this.hub.generation === generation) this.refresh();
    }
  }
}
