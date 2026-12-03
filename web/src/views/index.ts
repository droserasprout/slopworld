//! Every workspace view. Add one import and one array entry per view.

import { taskConversationView, taskFeedView } from "./agents/TaskViews";
import { boardView } from "./board/BoardView";
import { gitDiffView } from "./git/GitDiffView";
import { helpView } from "./help/ShortcutHelpView";
import { jukeboxView } from "./jukebox/JukeboxView";
import { libraryView } from "./library/LibraryView";
import { projectsView } from "./projects/ProjectsView";
import { readerView } from "./readers/ReaderView";
import { registerViews } from "./registry";
import { settingsView } from "./settings/SettingsView";
import { terminalView } from "./terminal/TerminalView";

registerViews([
  terminalView,
  settingsView,
  boardView,
  gitDiffView,
  helpView,
  jukeboxView,
  libraryView,
  projectsView,
  readerView,
  taskFeedView,
  taskConversationView,
]);
