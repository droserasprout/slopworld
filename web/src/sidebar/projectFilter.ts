//! The sidebar's project filter: one tick per project and "No project" for loose sessions.
//! Ticks keep the menu open so several can be set in a row.

import { NO_PROJECT, type ProjectsService } from "../app/services/projects";
import { type MenuItem, openMenuUnder } from "../ui/kit/overlay";

export function openProjectFilter(projects: ProjectsService, anchor: Element): void {
  openMenuUnder(anchor, () => projectFilterItems(projects));
}

function projectFilterItems(projects: ProjectsService): MenuItem[] {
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
    items.push({
      label,
      tip: error || undefined,
      checked: projects.passes(id),
      keepOpen: true,
      run: () => projects.toggleProject(id),
    });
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
