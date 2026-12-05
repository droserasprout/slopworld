//! The sidebar's project filter button, which counts the projects the filter shows.

import { useApp } from "../app/context";
import { Icon } from "../ui/kit/Icon";
import { useValue } from "../ui/reactive";
import { openProjectFilter } from "./projectFilter";

export function ProjectFilterButton() {
  const app = useApp();
  const projects = app.services.projects;
  const filter = useValue(projects.projectFilter);
  const catalog = useValue(projects.catalog.value);
  const generation = useValue(projects.acceptedGeneration);
  const status = useValue(app.hub.status);
  const ready = () => status().kind === "connected" && generation() === app.hub.generation;
  const label = () => {
    const ids = new Set((catalog() ?? []).flatMap(({ project }) => (project.id ? [project.id] : [])));
    const shown = filter()?.filter((id) => ids.has(id)).length ?? ids.size;
    return `${shown}/${ids.size} projects`;
  };
  return (
    <button
      type="button"
      class={["project-filter", { active: filter() !== null }]}
      aria-label="Filter projects"
      aria-haspopup="menu"
      id="sidebar-project-filter"
      disabled={!ready()}
      title={
        !ready()
          ? "Waiting for the project catalog"
          : filter() === null
            ? "Every project. Click to show only some of them, or choose worktrees. Middle-click to reset this filter."
            : "Showing some projects. Click to tick another, or all of them. Middle-click to reset this filter."
      }
      onClick={(event) => openProjectFilter(projects, event.currentTarget)}
      onMouseDown={(event) => {
        if (event.button === 1) event.preventDefault();
      }}
      onAuxClick={(event) => {
        if (event.button !== 1 || !ready()) return;
        event.preventDefault();
        projects.resetFilter();
      }}
    >
      <span class="project-filter-label">{catalog() ? label() : "Projects"}</span>
      <Icon slot="chevron_down" />
    </button>
  );
}
