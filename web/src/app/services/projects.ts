//! Accepted project and checkout catalog, shared browse selection, and project mutations.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { Project, Worktree } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";

export interface BrowseScope {
  readonly key: string;
  readonly project: string;
  readonly projectId: string;
  readonly worktree: string;
  readonly label: string;
  readonly root: string;
}

interface ProjectEntry {
  project: Project;
  worktrees: Worktree[];
  error?: string;
}

export function scopeKey(projectId: string, worktree: string): string {
  return JSON.stringify([projectId, worktree]);
}

const selectionStorage = "slopworld.browse-scopes.v1";
function savedSelection(): readonly string[] | null {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(selectionStorage) ?? "null");
    if (Array.isArray(saved) && saved.every((key) => typeof key === "string")) return saved;
  } catch {
    // The client can browse without browser storage.
  }
  return null;
}

export class ProjectsService {
  readonly catalog: Resource<ProjectEntry[]>;
  readonly acceptedGeneration = new Value(-1);
  readonly scopes = new Value<readonly BrowseScope[]>([]);
  readonly selected = new Value<readonly BrowseScope[]>([]);
  readonly selection = new Value<readonly string[] | null>(savedSelection());

  constructor(readonly hub: Hub) {
    // The pushed list has no worktrees: a push still reads them, so the connect
    // snapshot's push is the only read a connect needs.
    this.catalog = new Resource<ProjectEntry[]>(hub, {
      refreshOn: ["projects"],
      snapshot: true,
      load: async (hub) => {
        const { projects } = await hub.call("projects", "GET");
        return Promise.all(projects.map(async (project) => {
          try {
            const { worktrees } = await hub.call("worktrees", "GET", { query: { project: project.name } });
            return { project, worktrees };
          } catch (error) {
            return { project, worktrees: [], error: describeError(error) };
          }
        }));
      },
    });
    this.catalog.value.subscribe((catalog) => {
      const scopes = catalog?.flatMap(({ project, worktrees }) => {
        if (!project.id || !project.name) return [];
        const ready = worktrees.filter((tree) => tree.phase === "ready" && tree.path.startsWith("/") && tree.projectId === project.id);
        return ready.map((tree) => ({
          key: scopeKey(project.id!, tree.id),
          project: project.name!,
          projectId: project.id!,
          worktree: tree.id,
          label: tree.id === "main" ? project.name! : `${project.name} / ${tree.name}`,
          root: tree.path,
        }));
      }) ?? [];
      this.acceptedGeneration.set(this.hub.generation);
      this.scopes.set(scopes);
      this.#selectScopes();
    });
    this.catalog.retain();
  }

  setSelection(keys: readonly string[] | null): void {
    this.selection.set(keys);
    this.#selectScopes();
    try {
      localStorage.setItem(selectionStorage, JSON.stringify(keys));
    } catch {
      // The in-memory selection remains active.
    }
  }

  includeCheckout(project: string, worktree: string): void {
    const keys = this.selection.get();
    const scope = this.scopes.get().find((entry) => entry.project === project && entry.worktree === worktree);
    if (keys && scope && !keys.includes(scope.key)) this.setSelection([...keys, scope.key]);
  }

  #selectScopes(): void {
    const keys = this.selection.get();
    this.selected.set(this.scopes.get().filter(({ key }) => keys === null || keys.includes(key)));
  }

  current(scope: BrowseScope): BrowseScope {
    if (!this.hub.connected || this.acceptedGeneration.get() !== this.hub.generation) {
      throw new Error("Waiting for the current checkout catalog.");
    }
    const current = this.scopes.get().find(({ key }) => key === scope.key);
    if (!current || current.root !== scope.root) throw new Error("The checkout moved or is unavailable. Reopen it from Files.");
    return current;
  }

  async save(previous: Project | undefined, body: RequestOf<"projects", "POST">): Promise<void> {
    const name = previous ? this.currentProjectName(previous) : undefined;
    await this.#mutate(() => name
      ? this.hub.call("project", "PUT", { params: { name }, body })
      : this.hub.call("projects", "POST", { body }));
  }

  async remove(project: Project): Promise<void> {
    const name = this.currentProjectName(project);
    await this.#mutate(() => this.hub.call("project", "DELETE", { params: { name } }));
  }

  currentProjectName(project: Project): string {
    const current = this.catalog.value.get()?.find((entry) => entry.project.id === project.id);
    if (this.acceptedGeneration.get() !== this.hub.generation || !current?.project.name ||
      current.project.name !== project.name) throw new Error("The project changed. Open it again from Projects.");
    return current.project.name;
  }

  async preview(name: string): Promise<string> {
    const generation = this.hub.generation;
    const result = await this.hub.call("projectPreview", "POST", { body: { name, temp: true } });
    this.#checkGeneration(generation);
    return result.dir;
  }

  async saveWorktree(body: RequestOf<"worktrees", "POST">, id?: string): Promise<void> {
    const tree = await this.#mutate(() => id
      ? this.hub.call("worktree", "PUT", { params: { id }, query: { project: body.project }, body })
      : this.hub.call("worktrees", "POST", { body }));
    if (!id && body.project) this.includeCheckout(body.project, tree.id);
  }

  async removeWorktree(project: string, id: string): Promise<void> {
    await this.#mutate(() => this.hub.call("worktree", "DELETE", { params: { id }, query: { project } }));
  }

  async #mutate<T>(run: () => Promise<T>): Promise<T> {
    if (!this.hub.connected) throw new Error("Waiting for the daemon connection.");
    const generation = this.hub.generation;
    let result: T;
    try {
      result = await run();
    } finally {
      if (this.hub.generation === generation) await this.catalog.refresh();
    }
    this.#checkGeneration(generation);
    return result;
  }

  #checkGeneration(generation: number): void {
    if (this.hub.generation !== generation) throw new Error("The connection changed. Check the refreshed project list.");
  }
}
