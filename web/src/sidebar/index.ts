//! Every sidebar tab. Add one import and one array entry per tab.

import { agentsTab } from "./agents/AgentsTab";
import { gitTab } from "./git/GitTab";
import { libraryTab } from "./library/LibraryTab";
import { tasksTab } from "./tasks/TasksTab";
import { filesTab } from "./files/FilesTab";
import { searchTab } from "./search/SearchTab";
import { registerSidebarTabs } from "./registry";

registerSidebarTabs([
  agentsTab,
  gitTab,
  libraryTab,
  filesTab,
  searchTab,
  tasksTab,
]);
