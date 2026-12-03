//! Every lower-pane sidebar tab. Add one import and one array entry per tab.
//! The Agents tree is not a tab: it is the always-on pane above them (F1 focuses it).

import { gitTab } from "./git/GitTab";
import { libraryTab } from "./library/LibraryTab";
import { tasksTab } from "./tasks/TasksTab";
import { filesTab } from "./files/FilesTab";
import { searchTab } from "./search/SearchTab";
import { registerSidebarTabs } from "./registry";

registerSidebarTabs([
  gitTab,
  libraryTab,
  filesTab,
  searchTab,
  tasksTab,
]);
