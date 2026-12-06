//! Accepted project and checkout catalog, shared browse selection, and project mutations.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { Project, Worktree } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import type { PreferencesService } from "./preferences";
import { MAIN, ScopeChoices, type ScopeSelection, scopeKey } from "./scopeChoices";

// The empty project ID represents loose sessions. Null includes future projects;
// an empty array deliberately hides every project and loose session.
export const NO_PROJECT = "";
const projectFilterKey = "sidebarProjects";

function readProjectFilter(value: unknown): readonly string[] | null {
  return Array.isArray(value) && value.every((id) => typeof id === "string") ? value : null;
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

interface ProjectEntry {
  project: Project;
  worktrees: Worktree[];
  error?: string;
}

/** Checkout choices are this browser's. */
const choicesStorage = "slopworld.browse-scopes.v2";
function savedChoices(): ScopeChoices {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(choicesStorage) ?? "[]");
    if (Array.isArray(saved) && saved.every((key) => typeof key === "string")) return new ScopeChoices(saved);
  } catch {
    // The client can browse without browser storage.
  }
  return new ScopeChoices();
}

export class ProjectsService {
  readonly catalog: Resource<ProjectEntry[]>;
  readonly acceptedGeneration = new Value(-1);
  readonly scopes = new Value<readonly BrowseScope[]>([]);
  readonly selected = new Value<readonly BrowseScope[]>([]);
  readonly choices = new Value<ScopeChoices>(savedChoices());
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
    // The pushed list has no worktrees: a push still reads them, so the connect
    // snapshot's push is the only read a connect needs. The daemon pushes `projects`
    // after every change to its worktree records (create, remove, rename), so other
    // clients' checkouts follow without a poll.
    this.catalog = new Resource<ProjectEntry[]>(hub, {
      refreshOn: ["projects"],
      snapshot: true,
      load: async (hub) => {
        const { projects } = await hub.call("projects", "GET");
        return Promise.all(
          projects.map(async (project) => {
            try {
              const { worktrees } = await hub.call("worktrees", "GET", { query: { project: project.name } });
              return { project, worktrees };
            } catch (error) {
              return { project, worktrees: [], error: describeError(error) };
            }
          }),
        );
      },
    });
    this.catalog.value.subscribe((catalog) => {
      const scopes =
        catalog?.flatMap(({ project, worktrees }) => {
          if (!project.id || !project.name) return [];
          const ready = worktrees.filter(
            (tree) => tree.phase === "ready" && tree.path.startsWith("/") && tree.projectId === project.id,
          );
          return ready.map((tree) => ({
            key: scopeKey(project.id!, tree.id),
            project: project.name!,
            projectId: project.id!,
            worktree: tree.id,
            label: tree.id === "main" ? project.name! : `${project.name} / ${tree.name}`,
            root: tree.path,
            name: tree.id === "main" ? "Main checkout" : tree.name,
            branch: tree.branch,
          }));
        }) ?? [];
      this.acceptedGeneration.set(catalog ? this.hub.generation : -1);
      this.scopes.set(scopes);
      this.#selectScopes();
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
      this.projectFilter.get() ?? [
        NO_PROJECT,
        ...(this.catalog.value.get() ?? []).flatMap(({ project }) => (project.id ? [project.id] : [])),
      ],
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
      if (!name) return visible.has(NO_PROJECT);
      const id = ids.get(name);
      // Temporary Library projects have a display name but no configured project ID.
      return id ? visible.has(id) : ephemeral && catalog !== null && visible.has(NO_PROJECT);
    };
  }

  /** Whether a project passes the project filter (by ID; "" is loose sessions). */
  passes(projectId: string): boolean {
    const filter = this.projectFilter.get();
    return filter === null || filter.includes(projectId);
  }

  /** Every worktree of a project, ready or not: Main first, then by name. */
  worktrees(projectId: string): Worktree[] {
    const entry = this.catalog.value.get()?.find(({ project }) => project.id === projectId);
    return [...(entry?.worktrees ?? [])].sort(
      (a, b) => Number(b.id === MAIN) - Number(a.id === MAIN) || a.name.localeCompare(b.name),
    );
  }

  hasWorktrees(projectId: string): boolean {
    return this.worktrees(projectId).some((tree) => tree.id !== MAIN);
  }

  chosen(projectId: string, worktree: string): boolean {
    return this.choices.get().chosen(projectId, worktree);
  }

  /** Whether the Agents tree shows a session's checkout. */
  sessionChosen(project: string, worktree: string): boolean {
    const id = this.catalog.value.get()?.find((entry) => entry.project.name === project)?.project.id;
    return !id || this.chosen(id, worktree || MAIN);
  }

  /** None, some or all of a shown project's checkouts are chosen (`BrowseScopeCatalog.Selection`). */
  selection(projectId: string): ScopeSelection {
    const trees = this.worktrees(projectId);
    if (!this.passes(projectId) || !trees.length) return "none";
    const chosen = trees.filter((tree) => this.chosen(projectId, tree.id)).length;
    return chosen === 0 ? "none" : chosen === trees.length ? "all" : "some";
  }

  allChosen(projectId: string): boolean {
    return this.choices.get().allChosen(projectId);
  }

  /** Flip one ready checkout; a hidden project is shown first, keeping its choices. */
  toggleCheckout(projectId: string, worktree: string): void {
    const hidden = !this.passes(projectId);
    if (hidden) this.toggleProject(projectId);
    if (hidden && this.chosen(projectId, worktree)) return;
    const ready = this.worktrees(projectId)
      .filter((tree) => tree.phase === "ready")
      .map((tree) => tree.id);
    this.#setChoices(this.choices.get().toggle(projectId, worktree, ready));
  }

  /** "All worktrees": off when on and shown, else on and the project shown (`SidebarScopes.ToggleAll`). */
  toggleAllWorktrees(projectId: string): void {
    if (this.passes(projectId) && this.allChosen(projectId))
      this.#setChoices(this.choices.get().deselectAll(projectId));
    else this.selectAllWorktrees(projectId);
  }

  selectAllWorktrees(projectId: string): void {
    this.#setChoices(this.choices.get().selectAll(projectId));
    if (!this.passes(projectId)) this.toggleProject(projectId);
  }

  /** Middle-click on the filter: every project, every worktree. */
  resetFilter(): void {
    let choices = this.choices.get();
    for (const { project } of this.catalog.value.get() ?? []) if (project.id) choices = choices.selectAll(project.id);
    this.setProjectFilter(null);
    this.#setChoices(choices);
  }

  /** Show a checkout just created or opened elsewhere: choose it and show its project. */
  includeCheckout(project: string, worktree: string): void {
    const id =
      this.catalog.value.get()?.find((entry) => entry.project.name === project)?.project.id ??
      this.scopes.get().find((entry) => entry.project === project)?.projectId;
    if (!id) return;
    this.#setChoices(this.choices.get().select(id, worktree || MAIN));
    const filter = this.projectFilter.get();
    if (filter && !filter.includes(id)) this.setProjectFilter([...filter, id]);
  }

  #setChoices(next: ScopeChoices): void {
    if (JSON.stringify(next.save()) === JSON.stringify(this.choices.get().save())) return;
    this.choices.set(next);
    this.#selectScopes();
    try {
      localStorage.setItem(choicesStorage, JSON.stringify(next.save()));
    } catch {
      // The in-memory choices remain active.
    }
  }

  #selectScopes(): void {
    const choices = this.choices.get();
    const selected = this.scopes
      .get()
      .filter(({ projectId, worktree }) => choices.chosen(projectId, worktree) && this.passes(projectId));
    const previous = this.selected.get();
    if (selected.length !== previous.length || selected.some((scope, index) => scope !== previous[index])) {
      this.selected.set(selected);
    }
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
    if (visible.some((entry) => entry.error)) return "Unable to load checkouts. Check the project filter for details.";
    // The daemon's transient phases: a checkout being created or moved becomes ready.
    if (
      visible.some((entry) =>
        entry.worktrees.some((tree) => tree.phase === "allocating" || tree.phase === "relocating"),
      )
    )
      return "Loading checkouts…";
    const ids = new Set(visible.map(({ project }) => project.id));
    if (this.scopes.get().some((scope) => ids.has(scope.projectId)) && !this.selected.get().length) {
      return "No checkouts are selected in the sidebar filter.";
    }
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

  async saveWorktree(body: RequestOf<"worktrees", "POST">, id?: string): Promise<void> {
    const tree = await this.#mutate(() =>
      id
        ? this.hub.call("worktree", "PUT", { params: { id }, query: { project: body.project }, body })
        : this.hub.call("worktrees", "POST", { body }),
    );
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
    if (this.hub.generation !== generation)
      throw new Error("The connection changed. Check the refreshed project list.");
  }
}
