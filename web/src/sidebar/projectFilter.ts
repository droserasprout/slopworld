//! The shared project picker for the sidebar and command palette.

import { NO_PROJECT, type ProjectsService } from "../app/services/projects";
import { openMenuUnder } from "../ui/kit/overlay";

export function openProjectFilter(projects: ProjectsService, anchor: Element): void {
  openMenuUnder(anchor, () => {
    const filter = projects.projectFilter.get();
    const options = (projects.catalog.value.get() ?? [])
      .flatMap(({ project }) => project.id && project.name ? [{ id: project.id, name: project.name }] : [])
      .sort((a, b) => a.name.localeCompare(b.name));
    return [
      { label: "All projects", checked: filter === null, keepOpen: true,
        run: () => projects.setProjectFilter(filter === null ? [] : null) },
      ...[...options, { id: NO_PROJECT, name: "No project" }].map(({ id, name }) => ({
        label: name,
        tip: id === NO_PROJECT ? "Loose sessions and temporary Library projects" : undefined,
        checked: filter === null || filter.includes(id),
        keepOpen: true,
        run: () => projects.toggleProject(id),
      })),
    ];
  });
}
