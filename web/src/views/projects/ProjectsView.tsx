//! Project catalog and entry points for project and checkout management.

import { For, Show } from "solid-js";
import { currentApp, useApp } from "../../app/context";
import type { Project } from "../../protocol/gen/slopworld_pb";
import { Button, EmptyState, Status } from "../../ui/kit/Fields";
import { confirmSubmission } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition } from "../registry";
import { editProject } from "./ProjectEditor";
import { ProjectWorktrees } from "./ProjectWorktrees";
import "./projects.css";

export { editProject } from "./ProjectEditor";

export const projectsView: ViewDefinition = {
  id: "projects",
  icon: "projects",
  title: () => "Projects",
  component: ProjectsView,
};

function ProjectsView() {
  const {
    services: { projects },
  } = useApp();
  const catalog = useValue(projects.catalog.value);
  const loading = useValue(projects.catalog.loading);
  const error = useValue(projects.catalog.error);

  return (
    <section class="project-view">
      <header class="browse-toolbar">
        <h1>Projects</h1>
        <Button onClick={() => void projects.catalog.refresh()} disabled={loading()}>
          Refresh
        </Button>
        <Button kind="primary" onClick={() => editProject()}>
          New project
        </Button>
      </header>
      <Status busy={loading()} error={error()} />
      <Show when={catalog()?.length === 0}>
        <EmptyState>Add a project to browse its files and worktrees.</EmptyState>
      </Show>
      <For each={catalog()} keyed={(entry) => entry.project.id || entry.project.name}>
        {(entry) => (
          <article class="project-card">
            <header class="browse-toolbar">
              <h2>{entry().project.name}</h2>
              <Button onClick={() => editProject(entry().project)}>Edit</Button>
              <Button onClick={() => editProject(entry().project, undefined, "general", true)}>Copy</Button>
              <Button onClick={() => deleteProjectDialog(entry().project)}>Delete</Button>
            </header>
            <div class="browse-secondary">{entry().project.expandedDir || entry().project.dir}</div>
            <h3>Worktrees</h3>
            <ProjectWorktrees project={entry().project} />
          </article>
        )}
      </For>
    </section>
  );
}

export function deleteProjectDialog(project: Project): void {
  const {
    services: { projects },
  } = currentApp();
  confirmSubmission(
    "Delete project",
    `Remove project '${project.name}'? Its board will be archived with its cards. The working directory is kept.`,
    () => projects.remove(project),
  );
}
