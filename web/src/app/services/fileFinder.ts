//! Finds files by name across the checkouts the Project filter selects, as the user types.
//! The daemon lists and ranks each checkout; this merges the replies and drops stale ones.

import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import { describeError } from "../../protocol/wire";
import { fuzzyMatch } from "../../workspace/fuzzy";
import { checkoutPath, type FileTarget } from "./files";
import type { BrowseScope, ProjectsService } from "./projects";

/** A shorter query matches nearly every file. */
export const MIN_FILE_QUERY = 2;
/** Typing pauses this long before a request; each one lists every checkout. */
const DELAY_MS = 150;
/** Files asked of each checkout. */
const PER_CHECKOUT = 50;
/** Requests at once: a browser allows six per host, and terminals and panes need some. */
const CONCURRENT = 3;

export interface FoundFile extends FileTarget {
  readonly score: number;
}

/** One checkout's last answer. */
interface Answer {
  readonly scope: BrowseScope;
  readonly files: readonly FoundFile[];
  readonly error?: string;
}

export class FileFinder {
  /**
   * Best first. Until a checkout answers the latest query, its files are from an earlier
   * one: filter them with `matchesFile`.
   */
  readonly found = new Value<readonly FoundFile[]>([]);
  /** Checkouts that could not be searched, as "checkout: reason". */
  readonly errors = new Value<readonly string[]>([]);
  readonly busy = new Value(false);
  #query = "";
  #answers = new Map<string, Answer>();
  #timer: ReturnType<typeof setTimeout> | undefined;
  #abort: AbortController | undefined;

  constructor(
    private readonly hub: Pick<Hub, "call" | "capabilities">,
    private readonly projects: Pick<ProjectsService, "selected" | "acceptedGeneration" | "hasCurrentCatalog">,
    /** Whether hidden files count; Git-ignored ones never do. */
    private readonly hidden: () => boolean,
  ) {}

  /** False for a daemon without the route, and until a new connection tells. */
  supported(): boolean {
    return !!this.hub.capabilities.get()?.findFiles;
  }

  /** Ask again when the connection or the shown checkouts change; a release stops everything. */
  retain(): () => void {
    const again = () => this.ask(this.#query);
    const releases = [
      this.hub.capabilities.subscribe(again),
      this.projects.selected.subscribe(again),
      // A reconnect with unchanged checkouts republishes no selection, only the generation.
      this.projects.acceptedGeneration.subscribe(again),
    ];
    return () => {
      for (const release of releases) release();
      this.stop();
    };
  }

  /** Look for `query` once typing pauses, in place of any earlier one. */
  ask(query: string): void {
    this.stop();
    this.#query = query;
    if (query.trim().length < MIN_FILE_QUERY || !this.supported() || !this.projects.hasCurrentCatalog()) {
      this.#answers.clear();
      this.#publish();
      return;
    }
    this.busy.set(true);
    this.#timer = setTimeout(() => void this.#run(query.trim()), DELAY_MS);
  }

  /** Drop the request in flight. */
  stop(): void {
    clearTimeout(this.#timer);
    this.#abort?.abort();
    this.#abort = undefined;
    this.busy.set(false);
  }

  async #run(query: string): Promise<void> {
    const abort = new AbortController();
    this.#abort = abort;
    const scopes = this.projects.selected.get();
    // In the catalog's order, which breaks ties: a project's main checkout comes first.
    this.#answers = new Map(
      scopes.map((scope) => [scope.key, this.#answers.get(scope.key) ?? { scope, files: [] }] as const),
    );
    const waiting = [...scopes];
    const work = async () => {
      for (let scope = waiting.shift(); scope && !abort.signal.aborted; scope = waiting.shift()) {
        const answer = await this.#find(scope, query, abort.signal);
        if (abort.signal.aborted) return;
        this.#answers.set(scope.key, answer);
        this.#publish();
      }
    };
    await Promise.all(Array.from({ length: CONCURRENT }, work));
    if (!abort.signal.aborted) this.busy.set(false);
  }

  async #find(scope: BrowseScope, query: string, signal: AbortSignal): Promise<Answer> {
    try {
      const reply = await this.hub.call("findFiles", "GET", {
        query: { path: scope.root, q: query, hidden: this.hidden(), limit: PER_CHECKOUT },
        signal,
      });
      if (reply.path !== scope.root) throw new Error("The daemon searched a different directory.");
      return {
        scope,
        files: reply.files
          .filter(({ path }) => path && checkoutPath(scope.root, path))
          .map(({ path, score }) => ({ scope, path, score })),
      };
    } catch (error) {
      return { scope, files: [], error: describeError(error) };
    }
  }

  #publish(): void {
    const answers = [...this.#answers.values()];
    const roots = answers.map(({ scope }) => `${scope.root}/`);
    /** A worktree kept inside another checkout lists its own files. */
    const listedBelow = ({ scope, path }: FoundFile) =>
      roots.some((root) => root.length > scope.root.length + 1 && `${scope.root}/${path}`.startsWith(root));
    const found = answers.flatMap(({ files }) => files).filter((file) => !listedBelow(file));
    // A stable sort: equals stay in catalog order.
    this.found.set(found.sort((a, b) => b.score - a.score || a.path.length - b.path.length));
    this.errors.set(answers.flatMap(({ scope, error }) => (error ? [`${scope.label}: ${error}`] : [])));
  }
}

/** Which characters of a file's name match `query`; null when its path does not match at all. */
export function matchesFile(path: string, query: string): readonly number[] | null {
  const whole = fuzzyMatch(path, query);
  if (!whole) return null;
  const name = path.lastIndexOf("/") + 1;
  // The path's best placement may prefer a folder over the same word in the name.
  const alone = fuzzyMatch(path.slice(name), query);
  return alone ? alone.hits : whole.hits.filter((at) => at >= name).map((at) => at - name);
}
