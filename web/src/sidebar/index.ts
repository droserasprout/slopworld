//! Every lower-pane sidebar tab. Add one import and one array entry per tab.
//! F1 selects the dedicated Agents tree in the upper pane.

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
