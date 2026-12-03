import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { requireConnection } from "./connection";
import type { BrowseScope, ProjectsService } from "./projects";
import type { GitFile, GitResult } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

export type GitOperation = NonNullable<RequestOf<"git", "POST">["operation"]>;

export interface GitDiffTarget {
  scope: BrowseScope;
  root: string;
  side: "staged" | "unstaged";
  path?: string;
  status?: string;
  source?: string;
}

const unmerged = new Set(["AA", "DD", "AU", "UD", "UA", "DU", "UU"]);
export const isConflict = (file: GitFile) => unmerged.has(file.status);
export const inStaged = (file: GitFile) =>
  !!file.status && file.status !== "??" && !isConflict(file) && file.status[0] !== " ";
export const inUnstaged = (file: GitFile) =>
  !file.status || file.status === "??" || file.status[1] !== " ";

// The command is prepared client-side, so quote shell arguments and Git pathspecs
// independently. No external diff drivers or text converters should run.
function quote(value: string): string {
  return "'" + value.replaceAll("'", "'\"'\"'") + "'";
}

export function diffCommand(target: GitDiffTarget, color: boolean): string {
  const git = `git --no-pager -C ${quote(target.root)} diff --no-ext-diff --no-textconv --color=${color ? "always" : "never"}`;
  if (target.status === "??" && target.path) {
    return `bash -c ${quote(`${git} --no-index -- /dev/null ${quote("./" + target.path)} || test "$?" -eq 1`)}`;
  }
  const index = target.side === "staged" ? " --cached" : "";
  if (!target.path) return git + index;
  const rename = target.status?.[target.side === "staged" ? 0 : 1] === "R";
  const paths = rename && target.source ? [target.path, target.source] : [target.path];
  return `${git}${index} -- ${paths.map((path) => quote(":(literal)" + path)).join(" ")}`;
}

export class GitService {
  readonly busy = new Value(false);
  readonly requestedDiff = new Value<{ pane: string; generation: number } | null>(null);

  constructor(readonly hub: Hub, readonly projects: ProjectsService) {}

  status(scope: BrowseScope): Resource<GitResult> {
    return new Resource(this.hub, {
      load: () => this.hub.call("git", "GET", { query: { path: scope.root } }),
    });
  }

  async mutate(scope: BrowseScope, status: Resource<GitResult>, expectedRoot: string, operation: GitOperation): Promise<void> {
    if (this.busy.get()) throw new Error("A Git operation is already running.");
    const generation = requireConnection(this.hub);
    const current = this.projects.current(scope);
    if (!expectedRoot || status.value.get()?.root !== expectedRoot || status.error.get()) {
      throw new Error("Git status changed. Refresh and review the checkout before retrying.");
    }
    this.busy.set(true);
    try {
      await this.hub.call("git", "POST", {
        body: { project: current.project, worktree: current.worktree, expectedRoot, operation },
      });
      requireConnection(this.hub, generation);
    } finally {
      try {
        if (generation === this.hub.generation) await status.refresh();
      } finally {
        this.busy.set(false);
      }
    }
    requireConnection(this.hub, generation);
  }

  requestDiff(pane: string): void {
    // A host command is a user action. Restoring a pane or reconnecting does not replay it.
    this.requestedDiff.set({ pane, generation: requireConnection(this.hub) });
  }

  diff(target: GitDiffTarget): Resource<string> {
    return new Resource(this.hub, {
      load: async () => {
        const scope = await this.#diffScope(target);
        const result = await this.hub.call("fileAction", "POST", {
          body: { project: scope.project, worktree: scope.worktree, path: scope.root, command: diffCommand(target, false), host: true },
        });
        return result.output;
      },
    });
  }

  async openFullDiff(target: GitDiffTarget): Promise<string> {
    const generation = requireConnection(this.hub);
    const scope = await this.#diffScope(target);
    const reply = await this.hub.call("run", "POST", {
      body: {
        kind: "shell", project: scope.project, worktree: scope.worktree,
        path: scope.root, command: diffCommand(target, true), host: true, hold: true,
        intent: "diff", label: target.path ? `Diff · ${target.path}` : "Diff",
        reader: { path: target.path ? `${target.root}/${target.path}` : target.root },
      },
    });
    requireConnection(this.hub, generation);
    return reply.session;
  }

  async #diffScope(target: GitDiffTarget): Promise<BrowseScope> {
    const generation = requireConnection(this.hub);
    const scope = this.projects.current(target.scope);
    const repo = await this.hub.call("git", "GET", { query: { path: scope.root, counts: false } });
    requireConnection(this.hub, generation);
    if (!repo.repo || repo.root !== target.root) {
      throw new Error("The Git repository changed. Open the diff from the refreshed Git tab.");
    }
    return this.projects.current(scope);
  }
}

