//! Git status per checkout: snapshots,
//! the Staged/Unstaged trees, a linked worktree's Committed tree, reads on the daemon's reports (a five-second poll for
//! checkouts it does not watch), and typed mutations. Folding and
//! drawing belong to the Code screen; diffs open through `views/git/gitDiffs.ts`.

import { FileWatches, WATCHED_POLL_MS } from "../../hub/fileWatches";
import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import type { GitFile, GitParent, GitResult } from "../../protocol/gen/slopworld_pb";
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
  /** Committed since the parent's merge base: no index side, nothing to stage or discard. */
  readonly committed: boolean;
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

/**
 * A node's identity across status replies, for folds and for rows. Sections, directories and
 * files stay apart: a deleted file and the folder that replaced it share a path.
 */
export function nodeKey(node: GitNode): string {
  const side = node.committed ? "committed" : node.staged ? "staged" : "unstaged";
  return node.section ? `§${side}` : `${side[0]}:${node.rel}${node.directory ? "/" : ""}`;
}

/** A linked worktree's commits against the main worktree's branch. */
export interface GitParentState {
  /** Branch name, or the short commit of a detached main worktree. */
  readonly name: string;
  readonly mergeBase: string;
  readonly ahead: number;
  readonly behind: number;
  readonly changes: ReadonlyMap<string, GitFile>;
  readonly truncated: boolean;
  readonly added: number;
  readonly deleted: number;
  readonly countsComplete: boolean;
  /** The Committed section; absent when nothing is ahead. */
  readonly section?: GitNode;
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
  /** Absent in a main worktree and outside a linked worktree. */
  readonly parent?: GitParentState;
  readonly nextRefresh: number;
  /** The daemon's stamp for this snapshot; empty from a daemon without stamps. */
  readonly stamp: string;
  /**
   * The stamp whose line counts are settled: counted in full, or given up after
   * `COUNT_PASSES` incomplete passes and shown partial. Behind `stamp`, counting is still due.
   */
  readonly countedStamp: string;
  /** Incomplete count passes on `stamp`. */
  readonly countPasses: number;
}

const recordKey = (path: string, untracked: boolean) => `${untracked ? "?" : " "}${path}`;
const fileKey = (file: GitFile) => recordKey(file.path, file.status === "??");

type Side = "staged" | "unstaged" | "committed";

/** Build a section tree from sorted paths. */
function section(files: readonly GitFile[], side: Side, name: string): GitNode {
  const staged = side === "staged";
  const committed = side === "committed";
  const root: GitNode = {
    name,
    rel: "",
    staged,
    committed,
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
    if (!committed && !(staged ? status.isStaged : status.needsStage)) continue;
    // An untracked folder Git does not descend into is one `dir/` entry: a childless
    // folder row, never a file with an empty name.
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
          committed,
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
      committed,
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

const byPath = (files: readonly GitFile[]) =>
  [...files].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));

export function changeTree(files: readonly GitFile[]): GitNode[] {
  const sorted = byPath(files);
  return [section(sorted, "staged", "Staged"), section(sorted, "unstaged", "Unstaged")].filter(
    (node) => node.kids.length > 0,
  );
}

/** The Committed section for a parent reply, or undefined when nothing changed. */
export function committedTree(parent: GitParent): GitNode | undefined {
  const node = section(byPath(parent.files), "committed", `Committed · ${parent.name}`);
  return node.kids.length > 0 ? node : undefined;
}

function parentState(parent: GitParent | undefined, previous: GitParentState | undefined): GitParentState | undefined {
  if (!parent) return;
  const same = !!previous && sameParent(previous, parent);
  const section = same ? previous.section : committedTree(parent);
  if (!same && section && previous?.section && !parent.truncated) carryCounts([previous.section], [section]);
  return {
    name: parent.name,
    mergeBase: parent.mergeBase,
    ahead: Number(parent.ahead),
    behind: Number(parent.behind),
    truncated: parent.truncated,
    section,
    ...(same
      ? {
          changes: previous!.changes,
          added: previous!.added,
          deleted: previous!.deleted,
          countsComplete: previous!.countsComplete,
        }
      : {
          changes: new Map(parent.files.filter((file) => file.path).map((file) => [file.path, file])),
          added: 0,
          deleted: 0,
          countsComplete: false,
        }),
  };
}

/** The same range and the same rows: counts read earlier still apply. */
function sameParent(state: GitParentState, parent: GitParent): boolean {
  if (state.mergeBase !== parent.mergeBase || state.name !== parent.name || state.truncated !== parent.truncated)
    return false;
  let paths = 0;
  for (const file of parent.files) {
    if (!file.path) continue;
    paths++;
    const current = state.changes.get(file.path);
    if (!current || current.status !== file.status || current.source !== file.source) return false;
  }
  return paths === state.changes.size;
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

/** A committed range's paths, with rename sources, under a path or the whole range. */
export function committedPaths(parent: GitParentState, relative: string): string[] {
  const paths = new Set([relative]);
  const prefix = relative.replace(/\/+$/, "") + "/";
  for (const change of parent.changes.values()) {
    if (change.path !== relative && !change.path.startsWith(prefix)) continue;
    if (change.source) paths.add(change.source);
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
    stamp: "",
    countedStamp: "",
    countPasses: 0,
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

function needsWorkingCounts(repo: GitRepo): boolean {
  return !repo.truncated && repo.changed > 0;
}

function needsParentCounts(repo: GitRepo): boolean {
  return !!repo.parent?.section && !repo.parent.truncated;
}

/** The shown line counts are older than the status. */
function countsDue(repo: GitRepo): boolean {
  return repo.countedStamp !== repo.stamp && (needsWorkingCounts(repo) || needsParentCounts(repo));
}

const POLL_MS = 5000;
/**
 * Incomplete count passes per stamp before its counts are shown partial and settled.
 * An unreadable untracked file or a pass over the daemon's time budget never completes,
 * and retrying it every poll would bypass the watched cadence for good.
 */
const COUNT_PASSES = 3;

export class GitService {
  readonly repos = new Value<ReadonlyMap<string, GitRepo>>(new Map());
  /** Project and checkout headings of Code; they start folded. */
  readonly headings = new FoldState(true);
  /** Sections and directories of changes, keyed `${scope}\n${nodeKey}`. */
  readonly nodes = new FoldState();
  readonly busy = new Value(false);
  readonly #generation = new Map<string, number>();
  /** Checkouts whose status may have changed since their last read began. */
  readonly #stale = new Set<string>();
  /** Watches of the checkouts being followed, by scope key. */
  readonly #watches = new Map<string, { readonly root: string; readonly release: () => void }>();

  constructor(
    readonly hub: Hub,
    readonly projects: ProjectsService,
    readonly watches = new FileWatches(hub),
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
    const previous = this.get(scope);
    // Keep unchanged rows the same objects: rows are kept by `nodeKey`, but redrawing every
    // row of a large checkout on each poll stalls the page (typing included).
    if (patch.sections) patch = { ...patch, sections: reuseNodes(previous.sections, patch.sections) };
    if (patch.parent?.section && previous.parent?.section) {
      const section = reuseNode(previous.parent.section, patch.parent.section);
      patch = { ...patch, parent: { ...patch.parent, section } };
    }
    const next = { ...previous, ...patch, scope };
    const repos = new Map(this.repos.get());
    repos.set(scope.key, next);
    this.repos.set(repos);
    return next;
  }

  #current(scope: BrowseScope, generation: number, connection: number): boolean {
    const repo = this.repos.get().get(scope.key);
    return (
      connection === this.hub.generation &&
      this.#generation.get(scope.key) === generation &&
      !!repo &&
      repo.scope.root === scope.root
    );
  }

  /** A read dropped by a reconnect stays newest: clear its `loading` and make the checkout due. */
  #abandon(scope: BrowseScope, generation: number): void {
    const repo = this.repos.get().get(scope.key);
    if (this.#generation.get(scope.key) !== generation || !repo || repo.scope.root !== scope.root) return;
    this.#set(scope, { loading: false, nextRefresh: 0 });
  }

  /** Read status, then line counts when the snapshot is complete and they may have moved. */
  async fetch(scope: BrowseScope): Promise<void> {
    if (!this.hub.connected) return;
    const connection = this.hub.generation;
    const generation = (this.#generation.get(scope.key) ?? 0) + 1;
    this.#generation.set(scope.key, generation);
    this.#stale.delete(scope.key);
    this.#set(scope, { loading: true, error: undefined });
    let result: GitResult;
    try {
      const { stamp } = this.get(scope);
      const query = { path: scope.root, counts: false, ...(stamp && { stamp }) };
      result = await this.hub.call("git", "GET", { query });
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
    if (result.unchanged) {
      const repo = this.#set(scope, { loading: false, nextRefresh: Date.now() + POLL_MS });
      if (countsDue(repo)) this.#countIfNeeded(repo, generation, connection);
      return;
    }
    const previous = this.get(scope);
    const sameTree =
      sameStatus(previous, result) &&
      previous.root === result.root &&
      previous.changed === Number(result.changed) &&
      previous.truncated === result.truncated;
    const sections = sameTree ? previous.sections : changeTree(result.files);
    // A truncated status is never counted, so nothing would correct a carried count.
    if (!sameTree && previous.root === result.root && !result.truncated) carryCounts(previous.sections, sections);
    const repo = this.#set(scope, {
      asked: true,
      loading: false,
      isRepo: true,
      root: result.root,
      branch: result.branch,
      changed: Number(result.changed),
      truncated: result.truncated,
      parent: parentState(result.parent, previous.root === result.root ? previous.parent : undefined),
      nextRefresh: Date.now() + POLL_MS,
      stamp: result.stamp,
      ...(result.stamp !== previous.stamp && { countPasses: 0 }),
      ...(sameTree
        ? {}
        : {
            changes: new Map(result.files.filter((file) => file.path).map((file) => [fileKey(file), file])),
            sections,
            added: 0,
            deleted: 0,
            countsComplete: false,
          }),
    });
    // Counts can change under the same rows: an edit to a modified file, a commit to a committed one.
    this.#countIfNeeded(repo, generation, connection);
  }

  #countIfNeeded(repo: GitRepo, generation: number, connection: number): void {
    if (needsWorkingCounts(repo) || needsParentCounts(repo)) void this.#counts(repo.scope, generation, connection);
  }

  /** Keep the usable tree if counting fails or the status moved on. */
  async #counts(scope: BrowseScope, generation: number, connection: number): Promise<void> {
    const stamp = this.get(scope).stamp;
    let result: GitResult;
    try {
      result = await this.hub.call("git", "GET", { query: { path: scope.root } });
    } catch {
      return;
    }
    const repo = this.get(scope);
    if (!this.#current(scope, generation, connection)) return;
    const patch: { -readonly [K in keyof GitRepo]?: GitRepo[K] } = {};
    if (result.countsComplete && sameStatus(repo, result)) {
      const files = new Map(result.files.map((file) => [fileKey(file), file]));
      patch.sections = repo.sections.map((node) =>
        withCounts(node, (rel, untracked) => files.get(recordKey(rel, untracked))),
      );
      patch.added = Number(result.added ?? 0);
      patch.deleted = Number(result.deleted ?? 0);
      patch.countsComplete = true;
    }
    const parent = result.parent;
    if (repo.parent?.section && parent?.countsComplete && sameParent(repo.parent, parent)) {
      const files = new Map(parent.files.map((file) => [file.path, file]));
      patch.parent = {
        ...repo.parent,
        section: withCounts(repo.parent.section, (rel) => files.get(rel)),
        added: Number(parent.added ?? 0),
        deleted: Number(parent.deleted ?? 0),
        countsComplete: true,
      };
    }
    // A partial pass leaves the stamp behind, so the next poll counts again, up to
    // COUNT_PASSES times for one stamp. A pass begun on an older stamp settles nothing.
    const working = !needsWorkingCounts(repo) || !!patch.sections;
    const parentDone = !needsParentCounts(repo) || !!patch.parent;
    if (working && parentDone) patch.countedStamp = repo.stamp;
    else if (repo.stamp === stamp) {
      if (repo.countPasses + 1 >= COUNT_PASSES) patch.countedStamp = stamp;
      else patch.countPasses = repo.countPasses + 1;
    }
    if (Object.keys(patch).length) this.#set(scope, patch);
  }

  /** Fetch every shown checkout whose snapshot is due. */
  refreshIfDue(scopes: readonly BrowseScope[]): void {
    const now = Date.now();
    for (const scope of scopes) {
      const repo = this.get(scope);
      // A confirmed non-repository stays cached until an explicit refresh.
      if (repo.asked && !repo.isRepo && !repo.error) continue;
      const watched = this.#watches.has(scope.key) && this.watches.watched("checkout", scope.root);
      // No report announces that a failed read or an unfinished count would now succeed.
      const settled = !repo.error && !countsDue(repo);
      const due = repo.nextRefresh + (watched && settled ? WATCHED_POLL_MS - POLL_MS : 0);
      if (!repo.loading && (this.#stale.has(scope.key) || now >= due)) void this.fetch(scope);
    }
  }

  /** Keep these checkouts current, and no others; call regularly while they are shown. */
  follow(scopes: readonly BrowseScope[]): void {
    const roots = new Map(scopes.map((scope) => [scope.key, scope.root]));
    for (const [key, { root, release }] of this.#watches) {
      if (roots.get(key) === root) continue;
      release();
      this.#watches.delete(key);
    }
    for (const scope of scopes) {
      const { key, root } = scope;
      if (this.#watches.has(key)) continue;
      const release = this.watches.watch("checkout", root, () => {
        this.#stale.add(key);
        // A read under way may have missed it; the next call here starts another.
        if (this.hub.connected) this.refreshIfDue([scope]);
      });
      this.#watches.set(key, { root, release });
    }
    if (this.hub.connected) this.refreshIfDue(scopes);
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

/** A copy of the tree with each file's line counts from `lookup`. */
function withCounts(node: GitNode, lookup: (rel: string, untracked: boolean) => GitFile | undefined): GitNode {
  const copy = { ...node, kids: node.kids.map((kid) => withCounts(kid, lookup)) };
  if (node.directory || node.section) return copy;
  const file = lookup(node.rel, node.status.untracked);
  if (file) {
    copy.added = file.added === undefined ? -1 : Number(file.added);
    copy.deleted = file.deleted === undefined ? -1 : Number(file.deleted);
  }
  return copy;
}

/**
 * Give fresh, uncounted files the counts their rows show now, until the count pass replies:
 * otherwise one new file blanks and redraws every row's figures.
 */
function carryCounts(previous: readonly GitNode[], next: readonly GitNode[]): void {
  const byKey = new Map(previous.map((node) => [nodeKey(node), node]));
  for (const node of next) {
    const old = byKey.get(nodeKey(node));
    if (!old) continue;
    if (old.status.pair === node.status.pair && old.source === node.source) {
      node.added = old.added;
      node.deleted = old.deleted;
    }
    carryCounts(old.kids, node.kids);
  }
}

/** `next`, sharing every node of `previous` that is equal to its counterpart. */
function reuseNodes(previous: readonly GitNode[], next: readonly GitNode[]): readonly GitNode[] {
  if (previous === next) return previous;
  const byKey = new Map(previous.map((node) => [nodeKey(node), node]));
  const kept = next.map((node) => {
    const old = byKey.get(nodeKey(node));
    return old ? reuseNode(old, node) : node;
  });
  return kept.length === previous.length && kept.every((node, i) => node === previous[i]) ? previous : kept;
}

/** `previous` when `next` shows the same thing; otherwise `next` with equal descendants shared. */
function reuseNode(previous: GitNode, next: GitNode): GitNode {
  if (previous === next) return previous;
  const kids = reuseNodes(previous.kids, next.kids);
  const same =
    kids === previous.kids &&
    previous.name === next.name &&
    previous.rel === next.rel &&
    previous.staged === next.staged &&
    previous.committed === next.committed &&
    previous.section === next.section &&
    previous.directory === next.directory &&
    previous.depth === next.depth &&
    previous.status.pair === next.status.pair &&
    previous.source === next.source &&
    previous.added === next.added &&
    previous.deleted === next.deleted;
  if (same) return previous;
  return kids === next.kids ? next : { ...next, kids: kids as GitNode[] };
}
