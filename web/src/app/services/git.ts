//! Git status per checkout: snapshots,
//! the Staged/Unstaged trees, a five-second poll, and typed mutations. Folding and
//! drawing belong to the Git tab; diffs open through `views/git/gitDiffs.ts`.

import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import type { GitFile, GitResult } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { FoldState } from "../../sidebar/browse/checkouts";
import { requireConnection } from "./connection";
import { checkoutPath, type FileTarget } from "./files";
import type { BrowseScope, ProjectsService } from "./projects";

export type GitOperation = NonNullable<RequestOf<"git", "POST">["operation"]>;

/** One porcelain pair: actions, presence, labels and conflict styling. */
export class GitStatus {
  readonly staged: string;
  readonly worktree: string;
  constructor(readonly pair = "") {
    this.staged = pair[0] ?? " ";
    this.worktree = pair[1] ?? " ";
  }
  get untracked(): boolean {
    return this.pair === "??";
  }
  get unknown(): boolean {
    return !this.pair;
  }
  get unmerged(): boolean {
    return ["AA", "DD", "AU", "UD", "UA", "DU", "UU"].includes(this.pair);
  }
  get needsStage(): boolean {
    return this.unknown || this.untracked || this.worktree !== " ";
  }
  get isStaged(): boolean {
    return !this.unknown && !this.untracked && !this.unmerged && this.staged !== " ";
  }
  get present(): boolean {
    return this.unknown || this.untracked || (this.worktree !== "D" && !(this.staged === "D" && this.worktree === " "));
  }
  get mark(): string {
    return this.unknown || this.untracked
      ? "?"
      : this.staged !== " " && this.staged !== "?"
        ? this.staged
        : this.worktree;
  }
}

const WORDS: Record<string, string> = {
  M: "modified",
  A: "added",
  D: "deleted",
  R: "renamed",
  C: "copied",
  T: "type changed",
  U: "unmerged",
};

/** The row tooltip's description of a status. */
export function describeStatus(status: GitStatus): string {
  if (status.untracked) return "untracked";
  if (status.unmerged) return "unmerged";
  const parts: string[] = [];
  if (status.staged !== " ") parts.push(`${WORDS[status.staged] ?? status.staged}, staged`);
  if (status.worktree !== " ") parts.push(`${WORDS[status.worktree] ?? status.worktree} since`);
  return parts.length ? parts.join("; ") : status.pair;
}

/** A section, directory or file in a checkout's change tree. */
export interface GitNode {
  readonly name: string;
  /** Relative to the repository root, which is what Git takes back. */
  readonly rel: string;
  readonly staged: boolean;
  readonly section: boolean;
  readonly directory: boolean;
  readonly depth: number;
  readonly status: GitStatus;
  readonly source?: string;
  /** -1 where Git counted nothing (binary, or a capped reply). */
  added: number;
  deleted: number;
  readonly kids: GitNode[];
}

/** Section and directory keys stay apart from file keys in fold state. */
export function nodeKey(node: GitNode): string {
  return node.section ? (node.staged ? "§staged" : "§unstaged") : `${node.staged ? "s" : "u"}:${node.rel}`;
}

export interface GitRepo {
  readonly scope: BrowseScope;
  readonly asked: boolean;
  readonly loading: boolean;
  readonly error?: string;
  readonly isRepo: boolean;
  readonly root: string;
  readonly branch: string;
  readonly changed: number;
  readonly truncated: boolean;
  readonly added: number;
  readonly deleted: number;
  readonly countsComplete: boolean;
  /** Daemon rows by (path, untracked). */
  readonly changes: ReadonlyMap<string, GitFile>;
  /** Staged first, then Unstaged; empty sections are left out. */
  readonly sections: readonly GitNode[];
  readonly nextRefresh: number;
}

const recordKey = (path: string, untracked: boolean) => `${untracked ? "?" : " "}${path}`;
const fileKey = (file: GitFile) => recordKey(file.path, file.status === "??");

/** Build a section tree from sorted paths. */
function section(files: readonly GitFile[], staged: boolean): GitNode {
  const root: GitNode = {
    name: staged ? "Staged" : "Unstaged",
    rel: "",
    staged,
    section: true,
    directory: false,
    depth: -1,
    status: new GitStatus(),
    added: -1,
    deleted: -1,
    kids: [],
  };
  for (const file of files) {
    if (!file.path) continue;
    const status = new GitStatus(file.status);
    if (!(staged ? status.isStaged : status.needsStage)) continue;
    // Git reports an untracked folder it does not descend into (a nested repository or
    // worktree, or a wholly untracked directory) as one `dir/` entry: a folder row with
    // the entry's status and no children, never a file with an empty name.
    const folder = file.path.endsWith("/");
    const parts = file.path.replace(/\/+$/, "").split("/");
    let at = root;
    for (let i = 0; i < parts.length - 1; i++) {
      // Paths are sorted, so only the last child can still grow.
      let last = at.kids[at.kids.length - 1];
      if (!last?.directory || last.name !== parts[i]) {
        last = {
          name: parts[i]!,
          rel: at.rel ? `${at.rel}/${parts[i]}` : parts[i]!,
          staged,
          section: false,
          directory: true,
          depth: at.depth + 1,
          status: new GitStatus(),
          added: -1,
          deleted: -1,
          kids: [],
        };
        at.kids.push(last);
      }
      at = last;
    }
    at.kids.push({
      name: parts[parts.length - 1]!,
      rel: parts.join("/"),
      staged,
      section: false,
      directory: folder,
      depth: at.depth + 1,
      status,
      source: file.source,
      added: folder || file.added === undefined ? -1 : Number(file.added),
      deleted: folder || file.deleted === undefined ? -1 : Number(file.deleted),
      kids: [],
    });
  }
  return root;
}

export function changeTree(files: readonly GitFile[]): GitNode[] {
  const sorted = [...files].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  return [section(sorted, true), section(sorted, false)].filter((node) => node.kids.length > 0);
}

/** A rename needs both sides, including sources outside a selected directory. */
export function diffPaths(repo: GitRepo, relative: string, staged?: boolean): string[] {
  const paths = new Set([relative]);
  const prefix = relative.replace(/\/+$/, "") + "/";
  for (const change of repo.changes.values()) {
    if (change.path !== relative && !change.path.startsWith(prefix)) continue;
    const status = new GitStatus(change.status);
    const renamed = (staged !== false && status.staged === "R") || (staged !== true && status.worktree === "R");
    if (renamed && change.source) paths.add(change.source);
  }
  return [...paths];
}

/** The daemon row for a path; `staged` limits it to one section. */
export function repoFile(repo: GitRepo, path: string, staged?: boolean): GitFile | undefined {
  if (staged !== true) {
    const untracked = repo.changes.get(recordKey(path, true));
    if (untracked) return untracked;
  }
  const tracked = repo.changes.get(recordKey(path, false));
  if (!tracked) return;
  const status = new GitStatus(tracked.status);
  return staged === undefined || (staged ? status.isStaged : status.needsStage) ? tracked : undefined;
}

/** A path relative to the repository root, or undefined outside it. */
function relOf(repo: GitRepo, abs: string): string | undefined {
  const root = repo.root;
  if (!root || !abs) return;
  if (root === "/") return abs.startsWith("/") && abs.length > 1 ? abs.slice(1) : undefined;
  const prefix = root.replace(/\/+$/, "") + "/";
  return abs.startsWith(prefix) ? abs.slice(prefix.length) : undefined;
}

export function hasStaged(repo: GitRepo): boolean {
  return [...repo.changes.values()].some((file) => new GitStatus(file.status).isStaged);
}

function emptyRepo(scope: BrowseScope): GitRepo {
  return {
    scope,
    asked: false,
    loading: false,
    isRepo: false,
    root: "",
    branch: "",
    changed: 0,
    truncated: false,
    added: 0,
    deleted: 0,
    countsComplete: false,
    changes: new Map(),
    sections: [],
    nextRefresh: 0,
  };
}

/** The status poll keeps visible counts when the path/status snapshot is unchanged. */
function sameStatus(repo: GitRepo, result: GitResult): boolean {
  if (!repo.isRepo) return false;
  let paths = 0;
  for (const file of result.files) {
    if (!file.path) continue;
    paths++;
    const current = repo.changes.get(fileKey(file));
    if (!current || current.status !== file.status || current.source !== file.source) return false;
  }
  return paths === repo.changes.size;
}

const POLL_MS = 5000;

export class GitService {
  readonly repos = new Value<ReadonlyMap<string, GitRepo>>(new Map());
  /** Checkout headings, then sections and directories keyed `${scope}\n${nodeKey}`. */
  readonly headings = new FoldState();
  readonly nodes = new FoldState();
  readonly busy = new Value(false);
  readonly #generation = new Map<string, number>();

  constructor(
    readonly hub: Hub,
    readonly projects: ProjectsService,
  ) {
    projects.scopes.subscribe((scopes) => {
      // Forget checkouts that left the catalog or moved; a moved root reads fresh.
      const keep = new Map<string, GitRepo>();
      for (const [key, repo] of this.repos.get()) {
        const scope = scopes.find((entry) => entry.key === key);
        if (scope && scope.root === repo.scope.root) keep.set(key, { ...repo, scope });
      }
      this.repos.set(keep);
    });
  }

  get(scope: BrowseScope): GitRepo {
    return this.repos.get().get(scope.key) ?? emptyRepo(scope);
  }

  /** A readable repository snapshot for this checkout, else undefined. */
  known(scopeKey: string): GitRepo | undefined {
    const repo = this.repos.get().get(scopeKey);
    return repo?.isRepo && !repo.error && repo.root ? repo : undefined;
  }

  branch(scope: BrowseScope): string | undefined {
    return this.known(scope.key)?.branch || undefined;
  }

  /** The cached status of a checkout file, without fetching. */
  changedFile(target: FileTarget): { repo: GitRepo; rel: string; file: GitFile } | undefined {
    const repo = this.known(target.scope.key);
    const abs = checkoutPath(target.scope.root, target.path);
    const rel = repo && abs ? relOf(repo, abs) : undefined;
    const file = repo && rel ? repoFile(repo, rel) : undefined;
    return repo && rel && file ? { repo, rel, file } : undefined;
  }

  #set(scope: BrowseScope, patch: Partial<GitRepo>): GitRepo {
    const next = { ...this.get(scope), ...patch, scope };
    const repos = new Map(this.repos.get());
    repos.set(scope.key, next);
    this.repos.set(repos);
    return next;
  }

  /** The read is the scope's newest, on the connection it started on, for the same root. */
  #current(scope: BrowseScope, generation: number, connection: number): boolean {
    const repo = this.repos.get().get(scope.key);
    return (
      connection === this.hub.generation &&
      this.#generation.get(scope.key) === generation &&
      !!repo &&
      repo.scope.root === scope.root
    );
  }

  /**
   * A read dropped only because the connection changed under it: it stays the scope's
   * newest, so nothing else clears its `loading`, and the poll skips loading repos.
   * Clear it and make the checkout due, so the next poll reads on the new connection.
   */
  #abandon(scope: BrowseScope, generation: number): void {
    const repo = this.repos.get().get(scope.key);
    if (this.#generation.get(scope.key) !== generation || !repo || repo.scope.root !== scope.root) return;
    this.#set(scope, { loading: false, nextRefresh: 0 });
  }

  /** Read status, then line counts when the snapshot is complete. */
  async fetch(scope: BrowseScope): Promise<void> {
    if (!this.hub.connected) return;
    const connection = this.hub.generation;
    const generation = (this.#generation.get(scope.key) ?? 0) + 1;
    this.#generation.set(scope.key, generation);
    this.#set(scope, { loading: true, error: undefined });
    let result: GitResult;
    try {
      result = await this.hub.call("git", "GET", { query: { path: scope.root, counts: false } });
    } catch (error) {
      if (!this.#current(scope, generation, connection)) {
        this.#abandon(scope, generation);
        return;
      }
      // Clear stale status too, so Files cannot offer diffs from a failed read.
      this.#set(scope, {
        ...emptyRepo(scope),
        asked: true,
        error: describeError(error),
        nextRefresh: Date.now() + POLL_MS,
      });
      return;
    }
    if (!this.#current(scope, generation, connection)) {
      this.#abandon(scope, generation);
      return;
    }
    if (!result.repo) {
      this.#set(scope, { ...emptyRepo(scope), asked: true, nextRefresh: Date.now() + POLL_MS });
      return;
    }
    const previous = this.get(scope);
    const sameTree =
      sameStatus(previous, result) &&
      previous.root === result.root &&
      previous.changed === Number(result.changed) &&
      previous.truncated === result.truncated;
    const repo = this.#set(scope, {
      asked: true,
      loading: false,
      isRepo: true,
      root: result.root,
      branch: result.branch,
      changed: Number(result.changed),
      truncated: result.truncated,
      nextRefresh: Date.now() + POLL_MS,
      ...(sameTree
        ? {}
        : {
            changes: new Map(result.files.filter((file) => file.path).map((file) => [fileKey(file), file])),
            sections: changeTree(result.files),
            added: 0,
            deleted: 0,
            countsComplete: false,
          }),
    });
    if (!repo.truncated && repo.changed > 0) void this.#counts(scope, generation, connection);
  }

  /** Keep the usable tree if counting fails or the status moved on. */
  async #counts(scope: BrowseScope, generation: number, connection: number): Promise<void> {
    let result: GitResult;
    try {
      result = await this.hub.call("git", "GET", { query: { path: scope.root } });
    } catch {
      return;
    }
    const repo = this.get(scope);
    if (!this.#current(scope, generation, connection) || !result.countsComplete || !sameStatus(repo, result)) return;
    const files = new Map(result.files.map((file) => [fileKey(file), file]));
    const apply = (node: GitNode) => {
      node.kids.forEach(apply);
      if (node.directory || node.section) return;
      const file = files.get(recordKey(node.rel, node.status.untracked));
      if (!file) return;
      node.added = file.added === undefined ? -1 : Number(file.added);
      node.deleted = file.deleted === undefined ? -1 : Number(file.deleted);
    };
    const sections = repo.sections.map((node) => structuredCloneNode(node));
    sections.forEach(apply);
    this.#set(scope, {
      sections,
      added: Number(result.added ?? 0),
      deleted: Number(result.deleted ?? 0),
      countsComplete: true,
    });
  }

  /** Fetch every shown checkout whose snapshot is due. */
  refreshIfDue(scopes: readonly BrowseScope[]): void {
    const now = Date.now();
    for (const scope of scopes) {
      const repo = this.get(scope);
      // A confirmed non-repository stays cached until an explicit refresh.
      if (repo.asked && !repo.isRepo && !repo.error) continue;
      if (!repo.loading && now >= repo.nextRefresh) void this.fetch(scope);
    }
  }

  /** Read every shown checkout again: file actions and agents change working trees. */
  requestRefresh(): void {
    for (const scope of this.projects.selected.get()) {
      if (this.repos.get().has(scope.key)) void this.fetch(scope);
    }
  }

  /** A typed mutation against the snapshot's repository root. */
  async mutate(scope: BrowseScope, operation: GitOperation): Promise<void> {
    const repo = this.known(scope.key);
    if (!repo) throw new Error("repository is not available");
    const generation = requireConnection(this.hub);
    const current = this.projects.current(scope);
    this.busy.set(true);
    try {
      await this.hub.call("git", "POST", {
        body: { project: current.project, worktree: current.worktree, expectedRoot: repo.root, operation },
      });
      requireConnection(this.hub, generation);
    } finally {
      this.busy.set(false);
      if (this.hub.generation === generation) void this.fetch(scope);
    }
  }
}

function structuredCloneNode(node: GitNode): GitNode {
  return { ...node, kids: node.kids.map(structuredCloneNode) };
}
