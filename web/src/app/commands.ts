//! Workspace-level commands and their default chords.
//!
//! Defaults follow the mod where it had one (F1–F6 sidebar tabs, Ctrl+` palette,
//! Alt+Z/X sessions, Alt+1..0 session by position, Shift+Escape close pane). Feature
//! commands live with their features and register through `CommandRegistry`.

import { openSession } from "../sidebar/agents/AgentsTab";
import { visibleAgentState } from "./services/sessions";
import { sidebarTabs } from "../sidebar/registry";
import { terminalCommands } from "../terminal/commands";
import { agentCommands } from "../views/agents/agentCommands";
import { toggleBoard } from "../views/board/BoardView";
import { openSettings } from "../views/settings/SettingsView";
import type { Command } from "../workspace/commands";
import type { AppContext } from "./context";

export function workspaceCommands(app: AppContext): Command[] {
  const { workspace, hub } = app;
  const sessions = () => app.services.sessions.catalog.value.get() ?? [];
  const sessionNames = () => sessions().map((s) => s.name);
  const currentSession = () => {
    const pane = workspace.focusedPane();
    return pane?.view === "terminal" ? pane.props.session : undefined;
  };
  const stepSession = (step: 1 | -1) => {
    const names = sessionNames();
    if (names.length === 0) return;
    const index = names.indexOf(currentSession() ?? "");
    const next = index < 0 ? (step > 0 ? 0 : names.length - 1) : (index + step + names.length) % names.length;
    openSession(names[next]!, false);
  };

  const commands: Command[] = [
    { id: "workspace.settings", title: "Settings", category: "Workspace", run: () => openSettings(app) },
    { id: "board.toggle", title: "Toggle board", category: "Workspace", keys: ["F10"], run: () => toggleBoard(app) },
    { id: "jukebox.open", title: "Open jukebox", category: "Workspace", run: () => workspace.open("jukebox", {}, { reuseBy: [] }) },
    {
      id: "workspace.palette",
      title: "Command palette",
      category: "Workspace",
      keys: ["Ctrl+`", "Ctrl+Shift+P"],
      run: () => app.workspace.paletteOpen.set(!app.workspace.paletteOpen.get()),
    },
    {
      id: "workspace.sidebar.toggle",
      title: "Toggle sidebar",
      category: "Workspace",
      keys: ["Ctrl+B"],
      run: () => workspace.toggleSidebar(),
    },
    {
      id: "pane.close",
      title: "Close pane",
      category: "Pane",
      keys: ["Shift+Escape"],
      enabled: () => workspace.focused.get() !== null,
      run: () => workspace.close(),
    },
    { id: "pane.split.right", title: "Split right", category: "Pane", keys: ["Alt+Shift+\\"], run: () => workspace.splitFocused("right") },
    { id: "pane.split.down", title: "Split down", category: "Pane", keys: ["Alt+Shift+-"], run: () => workspace.splitFocused("down") },
    { id: "pane.focus.left", title: "Focus pane left", category: "Pane", keys: ["Alt+Shift+Left"], run: () => workspace.focusDirection("left") },
    { id: "pane.focus.right", title: "Focus pane right", category: "Pane", keys: ["Alt+Shift+Right"], run: () => workspace.focusDirection("right") },
    { id: "pane.focus.up", title: "Focus pane up", category: "Pane", keys: ["Alt+Shift+Up"], run: () => workspace.focusDirection("up") },
    { id: "pane.focus.down", title: "Focus pane down", category: "Pane", keys: ["Alt+Shift+Down"], run: () => workspace.focusDirection("down") },
    { id: "pane.tab.next", title: "Next tab", category: "Pane", keys: ["Ctrl+PageDown"], run: () => workspace.cycleTab(1) },
    { id: "pane.tab.previous", title: "Previous tab", category: "Pane", keys: ["Ctrl+PageUp"], run: () => workspace.cycleTab(-1) },
    { id: "session.next", title: "Next session", category: "Sessions", keys: ["Alt+X"], run: () => stepSession(1) },
    { id: "session.previous", title: "Previous session", category: "Sessions", keys: ["Alt+Z"], run: () => stepSession(-1) },
    {
      id: "session.next.working",
      title: "Next working session",
      category: "Sessions",
      run: () => {
        const working = sessions().find((s) => visibleAgentState(s) === "working");
        if (working) openSession(working.name, false);
      },
    },
  ];

  for (let i = 1; i <= 10; i++) {
    const digit = String(i % 10);
    commands.push({
      id: `session.position.${i}`,
      title: `Session ${i}`,
      category: "Sessions",
      hidden: true,
      keys: [`Alt+${digit}`],
      run: () => {
        const name = sessionNames()[i - 1];
        if (name) openSession(name, false);
      },
    });
  }

  for (const tab of sidebarTabs()) {
    commands.push({
      id: `sidebar.${tab.id}`,
      title: `Sidebar: ${tab.title}`,
      category: "Sidebar",
      keys: tab.key ? [tab.key] : [],
      run: () => workspace.showSidebarTab(tab.id),
    });
  }

  return [...commands, ...terminalCommands(hub, () => !!currentSession()), ...agentCommands(app)];
}
