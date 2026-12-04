//! Project and host palette commands (mod `CommandPalette.Commands` Project, Host and
//! "Projects: Refresh"). Each picks its target in a palette level.

import type { AppContext } from "../../app/context";
import type { Project } from "../../protocol/gen/slopworld_pb";
import { pickerCommand } from "../../ui/CommandPalette";
import { fail } from "../../ui/kit/failure";
import type { Command } from "../../workspace/commands";
import { openHostShell } from "../agents/SessionDialogs";
import { removeSession } from "../agents/sessionActions";
import { deleteProjectDialog, editProject } from "./ProjectsView";

export function projectCommands(app: AppContext): Command[] {
  const { projects, sessions } = app.services;
  const all = (): Project[] => (projects.catalog.value.get() ?? []).map(({ project }) => project).filter((project) => project.name);
  const label = (project: Project) => `${project.name}  -  ${project.dir ?? ""}`;
  const project = (title: string, id: string, run: (project: Project) => void, items = all, empty = "(no projects)") =>
    pickerCommand(app, { id, category: "Project", title, items, label, empty, run });
  const catalog = () => sessions.catalog.value.get() ?? [];
  // A project with any session, saved or running, is not offered for deletion.
  const deletable = () => all().filter((each) => !catalog().some((session) => session.project === each.name));
  const terminals = () => app.hub.capabilities.get()?.hostTerminalsAreContainer ? "container terminals" : "host terminals";
  return [
    project("Edit", "project.edit", (each) => editProject(each)),
    project("Delete", "project.delete", deleteProjectDialog, deletable, "(no projects without sessions)"),
    project("Duplicate", "project.duplicate", (each) => editProject(each, undefined, "general", true)),
    project("Open Host Terminal", "project.host-terminal", (each) => openHostShell(app, each.name!)),
    pickerCommand(app, {
      id: "host.remove", category: "Host", title: "Remove",
      items: () => catalog().filter((session) => session.host),
      label: (session) => `${session.name}  -  ${session.dir}`,
      // Names the daemon's kind of terminal, read when the level opens.
      empty: () => `(no ${terminals()})`,
      run: (session) => removeSession(app, session),
    }),
    {
      id: "projects.refresh", title: "Refresh", category: "Projects", group: "Refresh",
      run: () => void projects.catalog.refresh().catch((error: unknown) => fail("Refresh projects", error)),
    },
  ];
}
