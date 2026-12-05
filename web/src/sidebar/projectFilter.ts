//! The sidebar's project and checkout filter: one tick per project, a submenu of worktrees for
//! projects that have them, and "No project" for loose sessions. Ticks keep the menu
//! open so several can be set in a row.

import { NO_PROJECT, type ProjectsService } from "../app/services/projects";
import { MAIN } from "../app/services/scopeChoices";
import { type MenuItem, openMenuUnder } from "../ui/kit/overlay";

export function openProjectFilter(projects: ProjectsService, anchor: Element): void {
  openMenuUnder(anchor, () => projectFilterItems(projects));
}

export function projectFilterItems(projects: ProjectsService): MenuItem[] {
  const filter = projects.projectFilter.get();
  const entries = (projects.catalog.value.get() ?? [])
    .filter(({ project }) => project.id && project.name)
    .sort((a, b) => a.project.name!.localeCompare(b.project.name!));
  const items: MenuItem[] = [
    {
      label: "All projects",
      checked: filter === null,
      keepOpen: true,
      run: () => projects.setProjectFilter(filter === null ? [] : null),
    },
  ];
  for (const { project, error } of entries) {
    const id = project.id!;
    const label = error ? `${project.name} (unavailable)` : project.name!;
    if (projects.hasWorktrees(id)) {
      const selection = projects.selection(id);
      items.push({
        label,
        tip: error || undefined,
        checked: selection === "all",
        mixed: selection === "some",
        keepOpen: true,
        toggle: () => tick(projects, id),
        children: () => worktreeItems(projects, id),
      });
    } else {
      items.push({
        label,
        tip: error || undefined,
        checked: projects.passes(id),
        keepOpen: true,
        run: () => tick(projects, id),
      });
    }
  }
  items.push({
    label: "No project",
    tip: "Loose sessions and temporary Library projects",
    checked: projects.passes(NO_PROJECT),
    keepOpen: true,
    run: () => projects.toggleProject(NO_PROJECT),
  });
  return items;
}

/**
 * A project's tick. An empty parent (nothing chosen, or hidden) turns on All
 * worktrees rather than hiding an empty project; showing a project without
 * worktrees also chooses its Main checkout.
 */
function tick(projects: ProjectsService, id: string): void {
  if (projects.hasWorktrees(id) && projects.selection(id) === "none") projects.selectAllWorktrees(id);
  else projects.toggleProject(id);
  if (projects.passes(id) && !projects.hasWorktrees(id)) {
    const main = projects.worktrees(id).find((tree) => tree.id === MAIN);
    if (main?.phase === "ready" && !projects.chosen(id, MAIN)) projects.toggleCheckout(id, MAIN);
  }
}

function worktreeItems(projects: ProjectsService, id: string): MenuItem[] {
  const shown = projects.passes(id);
  const items: MenuItem[] = [
    {
      label: "All worktrees",
      checked: shown && projects.allChosen(id),
      keepOpen: true,
      run: () => projects.toggleAllWorktrees(id),
    },
  ];
  for (const tree of projects.worktrees(id)) {
    const ready = tree.phase === "ready" && !!tree.path;
    const name = tree.id === MAIN ? "main" : tree.name;
    const state = tree.error.includes("missing") ? "missing" : tree.phase;
    items.push({
      label: ready ? name : `${name} (${state})`,
      tip: [tree.path, tree.branch, tree.error].filter(Boolean).join("\n"),
      checked: shown && projects.chosen(id, tree.id),
      disabled: !ready,
      keepOpen: true,
      run: () => projects.toggleCheckout(id, tree.id),
    });
  }
  return items;
}
