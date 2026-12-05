//! Feature services: one framework-free owner per daemon area.
//!
//! Each service owns its daemon state, refresh rules and mutations, and is built on
//! `hub/resource.ts`. Views read services; they never call routes for state another
//! service owns. Add a service by adding a field here and constructing it below.

import type { Hub } from "../hub/hub";
import { BoardsService } from "./services/boards";
import { GitService } from "./services/git";
import { JukeboxService } from "./services/jukebox";
import { LibraryService } from "./services/library";
import { FilesService } from "./services/files";
import { PreferencesService } from "./services/preferences";
import { ProjectsService } from "./services/projects";
import { ReadersService } from "./services/readers";
import { SearchService } from "./services/search";
import { createLaunchCatalog } from "./services/catalog";
import { Sessions } from "./services/sessions";
import { Tasks } from "./services/tasks";
import { createUsage } from "./services/usage";

export interface Services {
  boards: BoardsService;
  git: GitService;
  jukebox: JukeboxService;
  library: LibraryService;
  preferences: PreferencesService;
  projects: ProjectsService;
  files: FilesService;
  readers: ReadersService;
  search: SearchService;
  sessions: Sessions;
  launchCatalog: ReturnType<typeof createLaunchCatalog>;
  tasks: Tasks;
  usage: ReturnType<typeof createUsage>;
}

export function createServices(hub: Hub): Services {
  const preferences = new PreferencesService(hub);
  const projects = new ProjectsService(hub, preferences);
  const files = new FilesService(hub, projects);
  return {
    boards: new BoardsService(hub),
    git: new GitService(hub, projects),
    jukebox: new JukeboxService(hub),
    library: new LibraryService(hub),
    preferences,
    projects,
    files,
    readers: new ReadersService(hub, preferences),
    search: new SearchService(hub, projects, files),
    sessions: new Sessions(hub),
    launchCatalog: createLaunchCatalog(hub),
    tasks: new Tasks(hub),
    usage: createUsage(hub),
  };
}
