//! Lazy file listings, bounded readers, and file actions over the daemon routes.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { BrowseResult, HighlightThemes } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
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
}

/** Listings no folder shows any more, kept so reopening one shows it at once. */
const IDLE_LISTINGS = 64;

export interface FileTarget {
  scope: BrowseScope;
  path: string;
}

export class FilesService {
  readonly listingOptions = new Value({ hidden: false, ignored: false });
  readonly expanded = new Value<ReadonlySet<string>>(new Set());
  /** Folded checkout and project headings. */
  readonly folds = new FoldState();
  /** The row Files should show and highlight (`FilesView.FocusPath`). */
  readonly focus = new Value<{ readonly scope: string; readonly path: string } | null>(null);
  readonly themes: Resource<HighlightThemes>;
  readonly #listings = new Map<string, TreeListing>();

  constructor(
    readonly hub: Hub,
    readonly projects: ProjectsService,
  ) {
    this.themes = new Resource(hub, { load: (hub) => hub.call("highlightThemes", "GET") });
    this.listingOptions.subscribe(() => this.refresh());
    this.projects.scopes.subscribe(() => this.refresh());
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
    // A reveal supersedes a focused storage folder (`FilesStore.ClearFocus`).
    if (!scope.key.startsWith("storage:")) this.projects.storageFocus.set(null);
    this.projects.includeCheckout(scope.project, scope.worktree);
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
      listing = {
        users: 0,
        resource: new Resource(this.hub, {
          // A listing reads through the checkout catalog, which is current only after
          // its own post-connect read; its new scopes refresh every listing then.
          connectRefresh: false,
          load: async (hub) => {
            const { path } = this.#path(target);
            const { hidden, ignored } = this.listingOptions.get();
            const result = await hub.call("browse", "GET", {
              query: { path, files: true, hidden, gitignore: !ignored },
            });
            if (result.path !== path) throw new Error("The daemon resolved this directory to a different path.");
            this.#path(target);
            return result;
          },
        }),
      };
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
          if (--entry.users === 0) this.#idle(key, entry);
        };
      },
    };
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

  async text(target: FileTarget): Promise<string> {
    const { current, path } = this.#path(target);
    return this.hub.call("read", "GET", { query: { path, root: current.root } }).then((reply) => reply.text);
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

  highlightThemes(command: string): Promise<HighlightThemes> {
    return this.hub.call("highlightThemes", "GET", { query: { command } });
  }

  highlight(body: RequestOf<"highlight", "POST">): Promise<string> {
    return this.hub.call("highlight", "POST", { body }).then((reply) => reply.text);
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
   * in its scope; only paths outside any project run on the host (`FilesActions.ScopeAction`).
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

  /** A file action in a held terminal (`FilesActions.OpenFileActionTerminal`). */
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

  /** "Shell here": a host shell in the folder, even for a sandboxed project (`ShellHere`). */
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
