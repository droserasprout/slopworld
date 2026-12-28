//! Workspace-level commands and their default chords.
//!
//! Defaults (docs/src/reference/keyboard-shortcuts.md): F1 the
//! agent list, F2–F6 the screens in top bar order, F7 tasks, F8 search, F9 the Open list,
//! F11 fullscreen, F12 terminal,
//! ? help, Ctrl+` palette, Alt+N New, Alt+Z/X sessions, Alt+A/S open files, Alt+1..0 session by tree position, Alt+Shift
//! splits and pane focus. Feature commands live with their features and register through
//! `CommandRegistry`.

import { foldedIds, setFolded } from "../sidebar/tree/folds";
import { OPEN_SECTION } from "../sidebar/tree/nodes";
import { terminalCommands } from "../terminal/commands";
import { closePalette, openPaletteAt } from "../ui/CommandPalette";
import { showHint } from "../ui/kit/bubble";
import { focusNotice, noticeShown } from "../ui/kit/notice";
import { agentCommands } from "../views/agents/agentCommands";
import { toggleBoard } from "../views/board/BoardView";
import { showCode } from "../views/browse/codeScreen";
import { newFlowDialog, toggleFlows } from "../views/flows/FlowsView";
import { browseCommands } from "../views/git/gitCommands";
import { toggleHelp } from "../views/help/ShortcutHelpView";
import { toggleInbox } from "../views/inbox/InboxView";
import { jukeboxCommands } from "../views/jukebox/jukeboxCommands";
import { libraryCommands } from "../views/library/libraryCommands";
import { projectCommands } from "../views/projects/projectCommands";
import { registeredScreens } from "../views/screens";
import { openSettings } from "../views/settings/SettingsView";
import { taskCommands } from "../views/tasks/taskCommands";
import type { Command } from "../workspace/commands";
import { inCode } from "../workspace/layout";
import type { AppContext } from "./context";
import { creationEntries, newCommand } from "./creation";
import { visibleAgentState } from "./services/sessions";
import { shellCommands } from "./shellCommands";
import { randomTip } from "./tips";

/** Focus is somewhere keys are text: a field, an editor, or a terminal's input. */
function typingTarget(element: Element | null = document.activeElement): boolean {
  if (!(element instanceof HTMLElement)) return false;
  return element.isContentEditable || element.matches("input, textarea, select");
}

/**
 * F12: leave a focused terminal by closing its pane;
 * otherwise show the sidebar's session, the last visited one, or any live one.
 */
function toggleTerminal(app: AppContext): void {
  const { workspace, sidebar } = app;
  const pane = workspace.focusedPane();
  if (pane?.view === "terminal") {
    workspace.close(pane.id);
    return;
  }
  const sessions = app.hub.sessions.get();
  const live = new Set(sessions.filter((s) => s.runtime?.alive).map((s) => s.name));
  const name = [sidebar.navigation.last(false), ...sidebar.sessionOrder(), ...live].find(
    (candidate) => candidate !== undefined && live.has(candidate),
  );
  if (name) workspace.open("terminal", { session: name }, { reuseBy: ["session"] });
}

/** The SlopWorld mark, or the bottom-left corner while no chip shows it. */
function coreAnchor(): { x: number; y: number } {
  const mark = document.querySelector(".host-mark")?.getBoundingClientRect();
  return mark && mark.width > 0
    ? { x: mark.left + mark.width / 2, y: mark.bottom }
    : { x: 24, y: window.innerHeight - 24 };
}

export function workspaceCommands(app: AppContext): Command[] {
  const { workspace, hub, sidebar, services } = app;
  const sessions = () => hub.sessions.get();
  const currentSession = () => sidebar.focusedSession();

  const commands: Command[] = [
    { id: "workspace.settings", title: "Settings", category: "Workspace", run: () => openSettings(app) },
    { id: "board.toggle", title: "Toggle Board", category: "View", keys: ["F3"], run: () => toggleBoard(app) },
    { id: "flows.toggle", title: "Toggle Flows", category: "View", keys: ["F4"], run: () => toggleFlows(app) },
    { id: "inbox.toggle", title: "Toggle Queue", category: "View", keys: ["F2"], run: () => toggleInbox(app) },
    { id: "flows.new", title: "New flow", category: "Create", run: () => newFlowDialog() },
    {
      id: "jukebox.open",
      title: "Open jukebox",
      category: "Workspace",
      run: () => workspace.open("jukebox", {}, { reuseBy: [] }),
    },
    {
      id: "workspace.palette",
      title: "Command palette",
      category: "Workspace",
      // Not a palette row; still bindable.
      hidden: true,
      keys: ["Ctrl+`"],
      run: () => (workspace.paletteOpen.get() ? closePalette(app) : workspace.paletteOpen.set(true)),
    },
    newCommand(app),
    {
      id: "workspace.add",
      title: "Add…",
      label: "Add…",
      category: "Create",
      children: () => creationEntries(app),
      run: () => openPaletteAt(app, { title: "Add", command: "workspace.add", entries: () => creationEntries(app) }),
    },
    {
      id: "workspace.help",
      title: "Keyboard Shortcuts",
      category: "Help",
      keys: ["Shift+/"],
      // `?` never competes with a terminal or a text field.
      enabled: () => !typingTarget() || workspace.focusedPane()?.view === "help",
      run: () => toggleHelp(app),
    },
    // The palette has no menu anchor, so the bubble rises from the SlopWorld mark.
    { id: "help.hint", title: "Hint", category: "Help", run: () => showHint(coreAnchor(), randomTip) },
    {
      id: "workspace.terminal",
      title: "Toggle Terminal",
      category: "View",
      keys: ["F12"],
      run: () => toggleTerminal(app),
    },
    {
      id: "workspace.sidebar.toggle",
      title: "Toggle Sidebar",
      category: "View",
      run: () => workspace.toggleSidebar(),
    },
    {
      id: "sidebar.projects.filter",
      title: "Filter Projects",
      category: "View",
      enabled: () => services.projects.hasCurrentCatalog(),
      run: () => {
        workspace.revealAgents();
        requestAnimationFrame(() => {
          document.getElementById("sidebar-project-filter")?.click();
        });
      },
    },
    {
      id: "focus.agents",
      title: "Agents",
      category: "Focus",
      keys: ["F1"],
      run: () => workspace.focusTree(),
    },
    {
      id: "notice.focus",
      title: "Focus the newest notice",
      category: "View",
      // Alt+Shift+O types ESC O in a terminal, the start of a function key: nothing binds it.
      keys: ["Alt+Shift+O"],
      enabled: noticeShown,
      run: focusNotice,
    },
    {
      id: "sidebar.files.toggle",
      title: "Toggle Open files",
      category: "View",
      keys: ["F9"],
      run: () => {
        const preferences = services.preferences;
        const folded = foldedIds(preferences.layers.get().device).has(OPEN_SECTION);
        const pane = workspace.focusedPane();
        // From elsewhere the key shows the list; in Code it folds it.
        setFolded(preferences, [OPEN_SECTION], !folded && !!pane && inCode(pane));
        if (!pane || !inCode(pane)) showCode(app);
      },
    },
    {
      id: "sidebar.search",
      title: "Search",
      category: "Focus",
      keys: ["F8"],
      run: () => showCode(app, { search: true }),
    },
    {
      id: "pane.close",
      title: "Close pane",
      category: "Pane",
      enabled: () => workspace.focused.get() !== null,
      run: () => workspace.close(),
    },
    {
      id: "pane.split.right",
      title: "Split right",
      category: "Pane",
      keys: ["Alt+Shift+\\"],
      enabled: () => workspace.canSplit(),
      run: () => workspace.splitFocused("right"),
    },
    {
      id: "pane.split.down",
      title: "Split down",
      category: "Pane",
      keys: ["Alt+Shift+-"],
      enabled: () => workspace.canSplit(),
      run: () => workspace.splitFocused("down"),
    },
    {
      id: "pane.focus.left",
      title: "Focus pane left",
      category: "Pane",
      keys: ["Alt+Shift+Left"],
      run: () => workspace.focusDirection("left"),
    },
    {
      id: "pane.focus.right",
      title: "Focus pane right",
      category: "Pane",
      keys: ["Alt+Shift+Right"],
      run: () => workspace.focusDirection("right"),
    },
    {
      id: "pane.focus.up",
      title: "Focus pane up",
      category: "Pane",
      keys: ["Alt+Shift+Up"],
      run: () => workspace.focusDirection("up"),
    },
    {
      id: "pane.focus.down",
      title: "Focus pane down",
      category: "Pane",
      keys: ["Alt+Shift+Down"],
      run: () => workspace.focusDirection("down"),
    },
    {
      id: "pane.tab.next",
      title: "Next tab",
      category: "Pane",
      run: () => workspace.cycleTab(1),
    },
    {
      id: "pane.tab.previous",
      title: "Previous tab",
      category: "Pane",
      run: () => workspace.cycleTab(-1),
    },
    {
      id: "session.next",
      title: "Next Session",
      category: "Navigation",
      keys: ["Alt+X"],
      run: () => sidebar.stepSession(1),
    },
    {
      id: "session.previous",
      title: "Previous Session",
      category: "Navigation",
      keys: ["Alt+Z"],
      run: () => sidebar.stepSession(-1),
    },
    {
      id: "file.next",
      title: "Next Open File",
      category: "Navigation",
      keys: ["Alt+S"],
      run: () => sidebar.stepFile(1),
    },
    {
      id: "file.previous",
      title: "Previous Open File",
      category: "Navigation",
      keys: ["Alt+A"],
      run: () => sidebar.stepFile(-1),
    },
    {
      id: "session.next.working",
      title: "Next Working Session",
      category: "Navigation",
      run: () => {
        const working = sessions()
          .filter((s) => visibleAgentState(s) === "working")
          .map(({ name }) => name);
        const next = working[(working.indexOf(currentSession() ?? "") + 1) % working.length];
        if (next) workspace.show("terminal", { session: next });
      },
    },
  ];

  commands.push(...shellCommands(app));

  for (let i = 1; i <= 10; i++) {
    const digit = String(i % 10);
    commands.push({
      id: `session.position.${i}`,
      title: `Session ${i}`,
      category: "Navigation",
      hidden: true,
      keys: [`Alt+${digit}`],
      run: () => sidebar.selectPosition(i),
    });
  }

  for (const screen of registeredScreens()) {
    commands.push({
      id: screen.command,
      title: screen.title,
      category: "Focus",
      keys: screen.keys,
      run: () => screen.toggle(app),
    });
  }

  return [
    ...commands,
    ...terminalCommands(hub, () => !!currentSession()),
    ...agentCommands(app),
    ...projectCommands(app),
    ...taskCommands(app),
    ...libraryCommands(app),
    ...browseCommands(app),
    ...jukeboxCommands(app),
  ];
}
