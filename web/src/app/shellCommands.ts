//! Palette commands for the workspace shell, under View, Terminal, Window, Daemon,
//! Settings and Configuration. IDs stay stable because saved key bindings refer to them.

import { setBrowserFullscreen } from "../platform/fullscreen";
import { openDevtools } from "../platform/window";
import { sidebarTab } from "../sidebar/registry";
import { foldedIds, setFolded } from "../sidebar/tree/folds";
import { openPaletteAt } from "../ui/CommandPalette";
import { settingsPages } from "../views/settings/pages";
import { openConfigWindow } from "../views/settings/pages/general";
import { focusSettingsSearch, openSettings, settingsFocused } from "../views/settings/SettingsView";
import { searchIndex } from "../views/settings/search";
import { openBesideOrder, openBesideViews, openSessionBeside } from "../views/terminal/terminalMenu";
import type { Command, CommandChoice } from "../workspace/commands";
import type { Side } from "../workspace/layout";
import type { AppContext } from "./context";
import { visibleAgentState } from "./services/sessions";

/** UI zoom in percent: steps snap to the 5% grid, within the Settings page's range. */
const ZOOM_STEP = 5;
const ZOOM_MIN = 75;
const ZOOM_MAX = 175;

export function zoomStep(scale: number, direction: 1 | -1): number {
  // Whole percents, because adding 0.05 repeatedly drifts off the grid.
  const percent = Math.round(scale * 100);
  const next =
    direction > 0
      ? (Math.floor(percent / ZOOM_STEP) + 1) * ZOOM_STEP
      : (Math.ceil(percent / ZOOM_STEP) - 1) * ZOOM_STEP;
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, next)) / 100;
}

export function shellCommands(app: AppContext): Command[] {
  const { workspace, sidebar, services } = app;
  const { preferences } = services;
  const device = () => preferences.layers.get().device;
  /** The sidebar view that has focus: the open tab, else the always-on tree. */
  const openTab = () =>
    workspace.sidebarVisible.get() && workspace.sidebarTabOpen.get()
      ? sidebarTab(workspace.sidebarTab.get())
      : undefined;

  const treeProjects = () => sidebar.agentRows().flatMap(({ node }) => (node.kind === "project" ? [node.id] : []));
  const folds = () => {
    const tab = openTab();
    if (tab) return tab.folds;
    const ids = treeProjects();
    if (!ids.length) return;
    return {
      allFolded: () => ids.every((id) => foldedIds(device()).has(id)),
      setAll: (folded: boolean) => setFolded(preferences, ids, folded),
    };
  };
  const filesTab = () => ["files", "git", "search"].includes(openTab()?.id ?? "");
  const toggle = (key: string) => preferences.set("device", key, device()[key] !== true);
  const zoom = (direction: 1 | -1) => {
    const current = typeof device().uiScale === "number" ? (device().uiScale as number) : 1;
    preferences.set("device", "uiScale", zoomStep(current, direction));
  };

  const focusedTerminal = () => {
    const pane = workspace.focusedPane();
    return pane?.view === "terminal" ? pane.props.session : undefined;
  };
  // Same order and reuse as the terminal menu.
  const besideChoices = (side: Side): CommandChoice[] => {
    const current = focusedTerminal();
    const terminal = workspace.focused.get();
    if (!terminal) return [{ label: "(no other sessions or viewers)", enabled: () => false }];
    const sessions = app.hub.sessions.get();
    const rows: CommandChoice[] = openBesideOrder(app)
      .filter((name) => name !== current)
      .map((name) => {
        const session = sessions.find((item) => item.name === name);
        return {
          label: name,
          detail: session ? visibleAgentState(session) : undefined,
          run: () => openSessionBeside(app, terminal, name, side),
        };
      });
    const choices = [...rows, ...openBesideViews(app, terminal, side)];
    return choices.length ? choices : [{ label: "(no other sessions or viewers)", enabled: () => false }];
  };

  const commands: Command[] = [
    {
      id: "view.back",
      title: "Back",
      category: "View",
      enabled: () => sidebar.history.canBack,
      run: () => sidebar.back(),
    },
    {
      id: "view.forward",
      title: "Forward",
      category: "View",
      enabled: () => sidebar.history.canForward,
      run: () => sidebar.forward(),
    },
    {
      id: "view.refresh-sidebar",
      title: "Refresh Sidebar",
      category: "View",
      run: () => {
        const tab = openTab();
        if (tab?.refresh) tab.refresh(app);
        else if (!tab) app.commands.run("agents.refresh");
      },
    },
    {
      id: "view.fold-all",
      title: "Fold All",
      category: "View",
      enabled: () => {
        const current = folds();
        return !!current && !current.allFolded();
      },
      run: () => folds()?.setAll(true),
    },
    {
      id: "view.unfold-all",
      title: "Unfold All",
      category: "View",
      enabled: () => !!folds()?.allFolded(),
      run: () => folds()?.setAll(false),
    },
    {
      id: "view.dotfiles",
      title: "Toggle Dotfiles",
      category: "View",
      enabled: filesTab,
      run: () => toggle("sidebarHiddenFiles"),
    },
    {
      id: "view.gitignored",
      title: "Toggle Gitignored",
      category: "View",
      enabled: filesTab,
      run: () => toggle("sidebarIgnoredFiles"),
    },
    { id: "view.zoom-in", title: "Zoom In", category: "View", run: () => zoom(1) },
    { id: "view.zoom-out", title: "Zoom Out", category: "View", run: () => zoom(-1) },
    {
      id: "window.fullscreen",
      title: "Toggle Fullscreen",
      category: "Window",
      keys: ["F11"],
      run: () => toggleFullscreen(app),
    },
    // The browser has its own; the desktop webview's inspector profiles WebKit itself.
    ...(app.hub.transport.kind === "tauri"
      ? [{ id: "window.devtools", title: "Open Developer Tools", category: "Window", run: openDevtools }]
      : []),
    {
      id: "terminal.open-beside",
      title: "Open Beside",
      category: "Terminal",
      enabled: () => !!focusedTerminal(),
      children: () => besideChoices("right"),
      run: () => openPaletteAt(app, { title: "Terminal: Open Beside", entries: () => besideChoices("right") }),
    },
    {
      id: "terminal.open-below",
      title: "Open Below",
      category: "Terminal",
      enabled: () => !!focusedTerminal(),
      children: () => besideChoices("down"),
      run: () => openPaletteAt(app, { title: "Terminal: Open Below", entries: () => besideChoices("down") }),
    },
    {
      id: "terminal.close-pane",
      title: "Close Focused Pane",
      category: "Terminal",
      enabled: () => !!focusedTerminal(),
      run: () => workspace.close(),
    },
    {
      id: "daemon.reconnect",
      title: "Reconnect",
      category: "Daemon",
      run: () => app.hub.reconnect("requested from the palette"),
    },
    { id: "config.toml", title: "Edit config.toml", category: "Configuration", run: openConfigWindow },
  ];

  // One command per Settings page ("Settings: Appearance - Terminal").
  for (const page of settingsPages) {
    if (!page.component) continue;
    const parent = page.parent ? (settingsPages.find((entry) => entry.id === page.parent)?.label ?? "") : "";
    commands.push({
      id: `settings.${page.id}`,
      category: "Settings",
      title: parent ? `${parent} - ${page.label}` : page.label,
      run: () => openSettings(app, page.id),
    });
  }
  // A palette level of every searchable setting; choosing one lands on its row.
  const settingChoices = () =>
    searchIndex(settingsPages).flatMap((result) =>
      result.target
        ? [
            {
              label: result.label,
              detail: result.path,
              run: () => openSettings(app, result.page, false, result.target),
            },
          ]
        : [],
    );
  commands.push({
    id: "settings.search",
    title: "Search",
    category: "Settings",
    keys: ["Alt+F"],
    hidden: true,
    enabled: () => settingsFocused(app),
    run: focusSettingsSearch,
  });
  commands.push({
    id: "settings.find",
    title: "Find Setting…",
    category: "Settings",
    children: settingChoices,
    run: () => openPaletteAt(app, { title: "Find Setting", command: "settings.find", entries: settingChoices }),
  });
  return commands;
}

/** Tauri toggles the window preference that `bindWindow` applies; a browser uses the
 * Fullscreen API on the document (it must run from the key or click itself). */
function toggleFullscreen(app: AppContext): void {
  if (app.hub.transport.kind !== "browser") {
    const preferences = app.services.preferences;
    preferences.set("device", "fullscreen", preferences.layers.get().device.fullscreen === false);
    return;
  }
  setBrowserFullscreen(!document.fullscreenElement);
}
