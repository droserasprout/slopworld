//! Search drafts, immutable submissions, and checkout-grouped results.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { SearchMatch } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { checkoutPath } from "./files";
import type { BrowseScope, ProjectsService } from "./projects";

export interface SearchDraft {
  q: string;
  case: boolean;
  word: boolean;
  regex: boolean;
  hidden: boolean;
  ignored: boolean;
  useInclude: boolean;
  include: string;
  useExclude: boolean;
  exclude: string;
}

export interface SearchGroup {
  scope: BrowseScope;
  files: { path: string; matches: SearchMatch[] }[];
  truncated?: boolean;
  error?: string;
}

export class SearchService {
  readonly draft = new Value<SearchDraft>({
    q: "", case: false, word: false, regex: false, hidden: false, ignored: false,
    useInclude: false, include: "", useExclude: false, exclude: "",
  });
  readonly submitted = new Value<SearchDraft | null>(null);
  readonly results: Resource<SearchGroup[]>;

  constructor(hub: Hub, readonly projects: ProjectsService) {
    this.results = new Resource(hub, { load: (hub) => this.#search(hub) });
    // A reconnect refreshes projects first so old root descriptors cannot launch a request.
    this.projects.selected.subscribe(() => {
      if (this.submitted.get()) this.refresh();
    });
  }

  update(patch: Partial<SearchDraft>): void {
    this.draft.set({ ...this.draft.get(), ...patch });
  }

  submit(): void {
    const draft = this.draft.get();
    this.submitted.set(draft.q.trim() ? { ...draft } : null);
    this.refresh();
  }

  refresh(): void {
    this.results.publish([]);
    if (this.submitted.get() && this.projects.acceptedGeneration.get() === this.projects.hub.generation) {
      void this.results.refresh();
    }
  }

  async #search(hub: Hub): Promise<SearchGroup[]> {
    const draft = this.submitted.get();
    if (!draft) return [];
    return Promise.all(this.projects.selected.get().map(async (scope) => {
      try {
        const path = checkoutPath(scope.root, "");
        const result = await hub.call("search", "GET", {
          query: {
            path, q: draft.q, regex: draft.regex, case: draft.case, word: draft.word,
            hidden: draft.hidden, gitignore: !draft.ignored,
            include: draft.useInclude ? draft.include.trim() : undefined,
            exclude: draft.useExclude ? draft.exclude.trim() : undefined,
          },
        });
        if (result.path !== path) throw new Error("The daemon searched a different directory.");
        const groups = new Map<string, SearchMatch[]>();
        for (const hit of result.matches) {
          if (!checkoutPath(scope.root, hit.path)) continue;
          const matches = groups.get(hit.path);
          if (matches) matches.push(hit);
          else groups.set(hit.path, [hit]);
        }
        return {
          scope, truncated: result.truncated,
          files: [...groups].map(([path, matches]) => ({ path, matches })),
        };
      } catch (error) {
        return { scope, files: [], error: describeError(error) };
      }
    }));
  }
}
