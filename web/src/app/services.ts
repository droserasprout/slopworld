//! Feature services: one framework-free owner per daemon area.
//!
//! Each service owns its daemon state, refresh rules and mutations, and is built on
//! `hub/resource.ts`. Views read services; they never call routes for state another
//! service owns. Add a service by adding a field here and constructing it below.

import { FileWatches } from "../hub/fileWatches";
import type { Hub } from "../hub/hub";
import type { LocalPlayback } from "../platform/audio";
import { BoardsService } from "./services/boards";
import { createLaunchCatalog, type LaunchCatalog } from "./services/catalog";
import { FilesService } from "./services/files";
import { FlowsService } from "./services/flows";
import { GitService } from "./services/git";
import { HostAvatarService } from "./services/hostAvatar";
import { InboxService } from "./services/inbox";
import { JukeboxService } from "./services/jukebox";
import { LibraryService } from "./services/library";
import { NotificationsService } from "./services/notifications";
import { PreferencesService } from "./services/preferences";
import { ProjectsService } from "./services/projects";
import { RunsService } from "./services/runs";
import { SearchService } from "./services/search";
import { Sessions } from "./services/sessions";
import { Tasks } from "./services/tasks";
import { createUsage } from "./services/usage";

export interface Services {
  boards: BoardsService;
  flows: FlowsService;
  git: GitService;
  hostAvatar: HostAvatarService;
  inbox: InboxService;
  jukebox: JukeboxService;
  library: LibraryService;
  notifications: NotificationsService;
  preferences: PreferencesService;
  projects: ProjectsService;
  runs: RunsService;
  files: FilesService;
  search: SearchService;
  sessions: Sessions;
  launchCatalog: LaunchCatalog;
  tasks: Tasks;
  usage: ReturnType<typeof createUsage>;
}

/** `radio`: the jukebox's local player, for an entry that plays without a daemon relay. */
export function createServices(hub: Hub, radio?: LocalPlayback): Services {
  const preferences = new PreferencesService(hub);
  const projects = new ProjectsService(hub, preferences);
  const watches = new FileWatches(hub);
  const files = new FilesService(hub, projects, watches);
  const notifications = new NotificationsService(hub);
  return {
    boards: new BoardsService(hub),
    flows: new FlowsService(hub),
    git: new GitService(hub, projects, watches),
    hostAvatar: new HostAvatarService(hub),
    inbox: new InboxService(hub, notifications),
    jukebox: new JukeboxService(hub, preferences, radio),
    library: new LibraryService(hub),
    notifications,
    preferences,
    projects,
    runs: new RunsService(hub),
    files,
    search: new SearchService(hub, projects, files),
    sessions: new Sessions(hub),
    launchCatalog: createLaunchCatalog(hub),
    tasks: new Tasks(hub),
    usage: createUsage(hub),
  };
}
