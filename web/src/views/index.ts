//! Every workspace view. Add one import and one array entry per view.

import { boardView } from "./board/BoardView";
import { browseView, codeScreen } from "./browse/CodeColumn";
import { flowsView } from "./flows/FlowsView";
import { flowView } from "./flows/FlowView";
import { runView } from "./flows/RunView";
import { helpView } from "./help/ShortcutHelpView";
import { inboxView } from "./inbox/InboxView";
import { jukeboxView } from "./jukebox/JukeboxView";
import { libraryScreen, libraryView } from "./library/LibraryView";
import { projectsView } from "./projects/ProjectsView";
import { codeView } from "./readers/CodeView";
import { readerView } from "./readers/ReaderView";
import { registerViews } from "./registry";
import { registerScreens } from "./screens";
import { settingsView } from "./settings/SettingsView";
import { taskView } from "./tasks/TaskDetailView";
import { tasksScreen, tasksView } from "./tasks/TasksView";
import { terminalView } from "./terminal/TerminalView";

registerViews([
  terminalView,
  settingsView,
  boardView,
  helpView,
  jukeboxView,
  projectsView,
  codeView,
  readerView,
  taskView,
  flowsView,
  flowView,
  runView,
  inboxView,
  tasksView,
  libraryView,
  browseView,
]);
registerScreens([codeScreen, tasksScreen, libraryScreen]);
