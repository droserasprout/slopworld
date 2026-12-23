//! Search drafts, immutable submissions, and checkout-grouped results.
//! Text edits wait for submission; option toggles rerun the draft.
//! A new run aborts the one in flight, and so does closing the Search tab, so the daemon
//! stops its ripgrep runs instead of scanning to the end for a reply nobody reads.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { SearchMatch } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { FoldState } from "../../sidebar/browse/checkouts";
import { checkoutPath, type FilesService } from "./files";
import type { BrowseScope, ProjectsService } from "./projects";

export interface SearchDraft {
  q: string;
  case: boolean;
  word: boolean;
  regex: boolean;
  /** "gitignd": include files Git ignores. */
  ignored: boolean;
  useInclude: boolean;
  include: string;
  useExclude: boolean;
  exclude: string;
}

/** One submitted checkout, kept even without matches so headings don't shift as replies land. */
export interface SearchGroup {
  scope: BrowseScope;
  /** Sorted by path, then line. */
  matches: SearchMatch[];
  truncated?: boolean;
  error?: string;
}

/** The directories a search covers: checkout keys and roots, in order. */
function searchedRoots(scopes: readonly BrowseScope[]): string {
  return JSON.stringify(scopes.map(({ key, root }) => [key, root]));
}

export class SearchService {
  readonly draft = new Value<SearchDraft>({
    q: "",
    case: false,
    word: false,
    regex: false,
    ignored: false,
    useInclude: false,
    include: "",
    useExclude: false,
    exclude: "",
  });
  readonly submitted = new Value<SearchDraft | null>(null);
  readonly results: Resource<SearchGroup[]>;
  /** Project, checkout and file headings. */
  readonly folds = new FoldState();
  /** The checkouts the last refresh searched, as `searchedRoots` gives them. */
  #roots = "";
  /** The run in flight. */
  #abort: AbortController | undefined;
  #readers = 0;
  /** The submitted search needs a run when both a reader and the current catalog are ready. */
  #stale = false;

  constructor(
    hub: Hub,
    readonly projects: ProjectsService,
    private readonly files: Pick<FilesService, "listingOptions">,
  ) {
    this.results = new Resource(hub, { load: (hub) => this.#search(hub) });
    // A submitted search reruns when a searched directory changes, not on a branch or label
    // change, and after every reconnect once the new catalog is accepted, so old root
    // descriptors cannot launch a request.
    this.projects.selected.subscribe(() => {
      if (this.submitted.get() && this.#roots !== searchedRoots(this.projects.selected.get())) this.refresh();
    });
    this.projects.acceptedGeneration.subscribe(() => {
      if (this.submitted.get()) this.refresh();
    });
  }

  update(patch: Partial<SearchDraft>): void {
    this.draft.set({ ...this.draft.get(), ...patch });
  }

  submit(): void {
    const draft = this.draft.get();
    this.submitted.set(draft.q ? { ...draft } : null);
    this.refresh();
  }

  /** Held while the results are shown. The last release stops a run in flight. */
  retain(): () => void {
    if (++this.#readers === 1 && this.#stale) this.refresh();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (--this.#readers === 0 && this.#abort) this.refresh();
    };
  }

  refresh(): void {
    this.#abort?.abort();
    this.#abort = undefined;
    this.#stale = this.submitted.get() !== null;
    this.#roots = searchedRoots(this.projects.selected.get());
    this.results.publish([]);
    if (this.#readers && this.#stale && this.projects.hasCurrentCatalog()) {
      this.#stale = false;
      void this.results.refresh();
    }
  }

  async #search(hub: Hub): Promise<SearchGroup[]> {
    const draft = this.submitted.get();
    if (!draft) return [];
    const abort = new AbortController();
    this.#abort = abort;
    // Hidden files follow the Code screen's file filter.
    const hidden = this.files.listingOptions.get().hidden;
    const groups = await Promise.all(
      this.projects.selected.get().map(async (scope): Promise<SearchGroup> => {
        try {
          const path = checkoutPath(scope.root, "");
          const result = await hub.call("search", "GET", {
            query: {
              path,
              q: draft.q,
              regex: draft.regex,
              case: draft.case,
              word: draft.word,
              hidden,
              gitignore: !draft.ignored,
              include: draft.useInclude && draft.include.trim() ? draft.include.trim() : undefined,
              exclude: draft.useExclude && draft.exclude.trim() ? draft.exclude.trim() : undefined,
            },
            signal: abort.signal,
          });
          if (result.path !== path) throw new Error("The daemon searched a different directory.");
          const matches = result.matches
            .filter((hit) => checkoutPath(scope.root, hit.path))
            .sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : Number(a.line - b.line)));
          return { scope, truncated: result.truncated, matches };
        } catch (error) {
          return { scope, matches: [], error: describeError(error) };
        }
      }),
    );
    if (this.#abort === abort) this.#abort = undefined;
    return groups;
  }
}
