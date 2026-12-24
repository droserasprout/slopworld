//! Accepted project and checkout catalog, shared browse selection, and project mutations.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type {
  CheckLog,
  CheckRun,
  LandReply,
  Project,
  ProjectsReply,
  StartChecksReply,
  Worktree,
} from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import type { PreferencesService } from "./preferences";

// The filter lists project IDs. Null includes future projects; an empty array hides every
// project. Loose sessions and temporary Library projects always show.
const projectFilterKey = "sidebarProjects";

function readProjectFilter(value: unknown): readonly string[] | null {
  if (!Array.isArray(value) || !value.every((id) => typeof id === "string")) return null;
  // Filters saved before loose sessions were always shown carry "" for them.
  return value.filter((id) => id);
}

export interface BrowseScope {
  readonly key: string;
  readonly project: string;
  readonly projectId: string;
  readonly worktree: string;
  readonly label: string;
  readonly root: string;
  /** The worktree's own name ("Main checkout" for main). */
  readonly name: string;
  /** The branch the daemon last reported for this checkout; empty when detached or unknown. */
  readonly branch: string;
}

/** A land request's flags; overrides beyond `stopSessions` are root-only in the daemon. */
export interface LandOptions {
  readonly dryRun: boolean;
  readonly keepWorktree?: boolean;
  readonly stopSessions?: boolean;
  readonly forceChecklist?: boolean;
  readonly forceReview?: boolean;
  /** Root only: land without passed checks, saying why; the reason goes on the cards. */
  readonly skipChecksReason?: string;
}

interface ProjectEntry {
  project: Project;
  worktrees: Worktree[];
}

/** The entries of one catalog build, with the daemon's build order (`ProjectsReply.revision`). */
type CatalogEntries = ProjectEntry[] & { readonly revision: bigint };

/** Pair each project with its inspected checkouts; the daemon lists them by project name. */
function catalogEntries({ projects, checkouts, revision }: ProjectsReply): CatalogEntries {
  const byProject = new Map(checkouts.map(({ project, worktrees }) => [project, worktrees]));
  const entries = projects.map((project) => ({ project, worktrees: byProject.get(project.name ?? "") ?? [] }));
  return Object.assign(entries, { revision });
}

/** A checkout's identity: project ID and worktree ID. */
function scopeKey(projectId: string, worktree: string): string {
  return JSON.stringify([projectId, worktree]);
}

/** The previous scope object when nothing about the checkout changed, else `next`. */
function reuse(previous: ReadonlyMap<string, BrowseScope>, next: BrowseScope): BrowseScope {
  const old = previous.get(next.key);
  if (!old) return next;
  for (const field of Object.keys(next) as (keyof BrowseScope)[]) if (old[field] !== next[field]) return next;
  return old;
}

function sameItems<T>(a: readonly T[], b: readonly T[]): boolean {
  return a.length === b.length && a.every((item, index) => item === b[index]);
}

export class ProjectsService {
  readonly catalog: Resource<CatalogEntries, "projects">;
  readonly acceptedGeneration = new Value(-1);
  readonly scopes = new Value<readonly BrowseScope[]>([]);
  readonly selected = new Value<readonly BrowseScope[]>([]);
  /**
   * A storage folder Files shows in place of the checkouts.
   * It is a scope without a project, so file reads and listings resolve against its path.
   */
  readonly storageFocus = new Value<BrowseScope | null>(null);
  /** Every scope a pane may name: the checkouts and a focused storage folder. Look panes up here. */
  readonly knownScopes = new Value<readonly BrowseScope[]>([]);

  readonly projectFilter: Value<readonly string[] | null>;

  constructor(
    readonly hub: Hub,
    private readonly preferences: Pick<PreferencesService, "layers" | "set">,
  ) {
    const filter = () => readProjectFilter(preferences.layers.get().device[projectFilterKey]);
    this.projectFilter = new Value(filter());
    preferences.layers.subscribe(() => {
      const next = filter();
      if (JSON.stringify(next) === JSON.stringify(this.projectFilter.get())) return;
      this.projectFilter.set(next);
      this.#selectScopes();
    });
    // The daemon pushes the whole catalog, checkouts included, on connect and after every
    // project or worktree change, so a push is applied as is and no poll is needed. A read
    // (Refresh, a mutation's reload, a missing snapshot) asks for the same catalog. Pushes,
    // snapshots and reads arrive by different paths, so the build order picks the newest.
    this.catalog = new Resource<CatalogEntries, "projects">(hub, {
      refreshOn: ["projects"],
      snapshot: true,
      applyPush: (_kind, reply) => catalogEntries(reply),
      stale: (next, current) => next.revision < current.revision,
      load: async (hub) => catalogEntries(await hub.call("projects", "GET", { query: { checkouts: true } })),
    });
    this.catalog.value.subscribe((catalog) => {
      // A read with the same checkouts keeps the same scope objects and publishes nothing,
      // so every catalog push does not look like a checkout change to Files, Search and readers.
      const previous = new Map(this.scopes.get().map((scope) => [scope.key, scope]));
      const scopes =
        catalog?.flatMap(({ project, worktrees }) => {
          if (!project.id || !project.name) return [];
          const ready = worktrees.filter(
            (tree) => tree.phase === "ready" && tree.path.startsWith("/") && tree.projectId === project.id,
          );
          return ready.map((tree) =>
            reuse(previous, {
              key: scopeKey(project.id!, tree.id),
              project: project.name!,
              projectId: project.id!,
              worktree: tree.id,
              label: tree.id === "main" ? project.name! : `${project.name} / ${tree.name}`,
              root: tree.path,
              name: tree.id === "main" ? "Main checkout" : tree.name,
              branch: tree.branch,
            }),
          );
        }) ?? [];
      if (!sameItems(scopes, this.scopes.get())) this.scopes.set(scopes);
      this.#selectScopes();
      // Published last: a listener of the accepted generation sees scopes that describe it.
      // Reads that depend on the connection refresh on it, since an unchanged catalog
      // republishes no scope after a reconnect.
      this.acceptedGeneration.set(catalog ? this.hub.generation : -1);
    });
    this.catalog.retain();
    const known = () => {
      const storage = this.storageFocus.get();
      this.knownScopes.set(storage ? [...this.scopes.get(), storage] : this.scopes.get());
    };
    this.scopes.subscribe(known);
    this.storageFocus.subscribe(known);
  }

  setProjectFilter(ids: readonly string[] | null): void {
    this.preferences.set("device", projectFilterKey, ids === null ? undefined : [...ids].sort());
  }

  hasCurrentCatalog(): boolean {
    return this.hub.connected && this.acceptedGeneration.get() === this.hub.generation;
  }

  toggleProject(id: string): void {
    if (!this.hasCurrentCatalog()) return;
    const visible = new Set(
      this.projectFilter.get() ??
        (this.catalog.value.get() ?? []).flatMap(({ project }) => (project.id ? [project.id] : [])),
    );
    if (!visible.delete(id)) visible.add(id);
    this.setProjectFilter([...visible]);
  }

  projectVisibility(): (name: string, ephemeral?: boolean) => boolean {
    const filter = this.projectFilter.get();
    if (filter === null) return () => true;
    const catalog = this.catalog.value.get();
    const ids = new Map(catalog?.map(({ project }) => [project.name, project.id]));
    const visible = new Set(filter);
    return (name, ephemeral = false) => {
      if (!name) return true;
      const id = ids.get(name);
      // Temporary Library projects have a display name but no configured project ID.
      return id ? visible.has(id) : ephemeral && catalog !== null;
    };
  }

  /** Whether a project passes the project filter, by ID. */
  passes(projectId: string): boolean {
    const filter = this.projectFilter.get();
    return filter === null || filter.includes(projectId);
  }

  /** Show the project of a checkout just created or opened elsewhere. */
  showProject(project: string): void {
    const id =
      this.catalog.value.get()?.find((entry) => entry.project.name === project)?.project.id ??
      this.scopes.get().find((entry) => entry.project === project)?.projectId;
    if (!id) return;
    const filter = this.projectFilter.get();
    if (filter && !filter.includes(id)) this.setProjectFilter([...filter, id]);
  }

  #selectScopes(): void {
    const selected = this.scopes.get().filter(({ projectId }) => this.passes(projectId));
    if (!sameItems(selected, this.selected.get())) this.selected.set(selected);
  }

  /** Why Files, Git and Search show no checkout. */
  emptyReason(): string {
    const status = this.hub.status.get();
    if (status.kind !== "connected") return `daemon ${status.kind}`;
    const catalog = this.catalog.value.get();
    if (!catalog) return "Loading checkouts…";
    if (!catalog.length) return "No projects are available.";
    const filter = this.projectFilter.get();
    const visible = catalog.filter(({ project }) => filter === null || (!!project.id && filter.includes(project.id)));
    if (!visible.length) return "No projects match the sidebar filter.";
    // A persisted `relocating` record is an interrupted move waiting for the user, not a load.
    if (visible.some((entry) => entry.worktrees.some((tree) => tree.phase === "allocating")))
      return "Loading checkouts…";
    if (visible.every(({ project }) => !project.dir)) return "No project has a directory yet.";
    return "No ready checkouts are available.";
  }

  /** Show one storage folder in Files instead of the checkouts. */
  focusStorage(path: string, label: string): void {
    const name = label || path;
    this.storageFocus.set({
      key: `storage:${path}`,
      project: "",
      projectId: "",
      worktree: "",
      label: name,
      root: path,
      name,
      branch: "",
    });
  }

  current(scope: BrowseScope): BrowseScope {
    if (scope.key.startsWith("storage:")) {
      const storage = this.storageFocus.get();
      if (!this.hub.connected || storage?.key !== scope.key || storage.root !== scope.root) {
        throw new Error("The storage folder is no longer shown in Files. Explore it again from Settings › Storage.");
      }
      return storage;
    }
    if (!this.hub.connected || this.acceptedGeneration.get() !== this.hub.generation) {
      throw new Error("Waiting for the current checkout catalog.");
    }
    const current = this.scopes.get().find(({ key }) => key === scope.key);
    if (!current || current.root !== scope.root)
      throw new Error("The checkout moved or is unavailable. Reopen it from Files.");
    return current;
  }

  async save(previous: Project | undefined, body: RequestOf<"projects", "POST">): Promise<void> {
    const name = previous ? this.currentProjectName(previous) : undefined;
    await this.#mutate(() =>
      name ? this.hub.call("project", "PUT", { params: { name }, body }) : this.hub.call("projects", "POST", { body }),
    );
  }

  async remove(project: Project): Promise<void> {
    const name = this.currentProjectName(project);
    await this.#mutate(() => this.hub.call("project", "DELETE", { params: { name } }));
  }

  currentProjectName(project: Project): string {
    const current = this.catalog.value.get()?.find((entry) => entry.project.id === project.id);
    if (
      this.acceptedGeneration.get() !== this.hub.generation ||
      !current?.project.name ||
      current.project.name !== project.name
    )
      throw new Error("The project changed. Open it again from Projects.");
    return current.project.name;
  }

  async preview(name: string): Promise<string> {
    const generation = this.hub.generation;
    const result = await this.hub.call("projectPreview", "POST", { body: { name, temp: true } });
    this.#checkGeneration(generation);
    return result.dir;
  }

  /** Create or register a worktree, or rename the one with `id`; resolves to its record. */
  async saveWorktree(body: RequestOf<"worktrees", "POST">, id?: string): Promise<Worktree> {
    const saved = await this.#mutate(() =>
      id
        ? this.hub.call("worktree", "PUT", { params: { id }, query: { project: body.project }, body })
        : this.hub.call("worktrees", "POST", { body }),
    );
    if (!id && body.project) this.showProject(body.project);
    return saved;
  }

  async removeWorktree(project: string, id: string): Promise<void> {
    await this.#mutate(() => this.hub.call("worktree", "DELETE", { params: { id }, query: { project } }));
  }

  /**
   * Land a worktree. A dry run changes nothing, so it skips the catalog refresh; a land
   * refreshes it, since the worktree may be gone.
   */
  async land(project: string, id: string, options: LandOptions): Promise<LandReply> {
    const call = () => this.hub.call("worktreeLand", "POST", { params: { id }, body: { project, ...options } });
    if (!options.dryRun) return this.#mutate(call);
    if (!this.hub.connected) throw new Error("Waiting for the daemon connection.");
    const generation = this.hub.generation;
    const reply = await call();
    this.#checkGeneration(generation);
    return reply;
  }

  /** Queues the needed checks of a worktree; the runs end later, read them with `checkRuns`. */
  async startChecks(project: string, worktree: string): Promise<StartChecksReply> {
    if (!this.hub.connected) throw new Error("Waiting for the daemon connection.");
    return this.hub.call("checks", "POST", { body: { project, worktree } });
  }

  /** A worktree's check runs, newest first. */
  async checkRuns(project: string, worktree: string): Promise<CheckRun[]> {
    if (!this.hub.connected) throw new Error("Waiting for the daemon connection.");
    return (await this.hub.call("checks", "GET", { query: { project, worktree } })).runs;
  }

  /** The end of a run's log. */
  async checkLog(id: string): Promise<CheckLog> {
    if (!this.hub.connected) throw new Error("Waiting for the daemon connection.");
    return this.hub.call("checkLog", "GET", { params: { id } });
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
    if (this.hub.generation !== generation)
      throw new Error("The connection changed. Check the refreshed project list.");
  }
}
