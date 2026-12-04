//! Every workspace view. Add one import and one array entry per view.

import { boardView } from "./board/BoardView";
import { helpView } from "./help/ShortcutHelpView";
import { jukeboxView } from "./jukebox/JukeboxView";
import { libraryView } from "./library/LibraryView";
import { projectsView } from "./projects/ProjectsView";
import { readerView } from "./readers/ReaderView";
import { registerViews } from "./registry";
import { settingsView } from "./settings/SettingsView";
import { taskView } from "./tasks/TaskDetailView";
import { terminalView } from "./terminal/TerminalView";

registerViews([
  terminalView,
  settingsView,
  boardView,
  helpView,
  jukeboxView,
  libraryView,
  projectsView,
  readerView,
  taskView,
]);
