//! Application shell: a full-height sidebar beside the workspace column (top bar,
//! panes), the status bar beneath both, and global key routing.

import { onSettled, Show } from "solid-js";
import { useApp } from "../app/context";
import { sidebarTabs } from "../sidebar/registry";
import { openJukeboxMenu } from "../views/jukebox/jukeboxMenu";
import { toggleSettings } from "../views/settings/SettingsView";
import { chordOf, normalizeChord } from "../workspace/commands";
import { CommandPalette } from "./CommandPalette";
import { Bubble } from "./kit/bubble";
import { Overlays } from "./kit/Dialogs";
import { Icon } from "./kit/Icon";
import { Notices } from "./kit/notice";
import { useValue } from "./reactive";
import { Sidebar, SidebarBookmark } from "./Sidebar";
import { StatusBar } from "./statusbar/StatusBar";
import { TopBarContext } from "./TopBarContext";
import { UsageWidget } from "./topbar/UsageWidget";
import { WorkspaceView } from "./WorkspaceView";

export function App() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const layers = useValue(app.services.preferences.layers);
  const boardKeys = () => {
    const keys = app.commands.keysFor("board.toggle");
    return keys.length ? ` (${keys[0]})` : "";
  };
  const sidebarVisible = useValue(app.workspace.sidebarVisible);

  // Ctrl+sidebar key: with the sidebar view's current
  // binding, jump to that view's latest target instead of toggling the view.
  const focusLastCommand = (chord: string) => {
    if (!chord.startsWith("Ctrl+")) return null;
    const plain = app.commands.resolve(chord.slice("Ctrl+".length));
    if (plain?.id === "focus.agents") return { run: () => app.sidebar.focusLast("agents") };
    const tab = sidebarTabs().find(({ id }) => plain?.id === `sidebar.${id}`)?.id;
    return tab ? { run: () => app.sidebar.focusLast(tab) } : null;
  };

  // Global chords run in the capture phase so they win over focused inputs and
  // terminals. Everything unbound reaches the focused element untouched.
  onSettled(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLElement && e.target.matches("[data-keybinding]")) return;
      const chord = chordOf(e);
      if (!chord) return;
      const normal = normalizeChord(chord);
      if (app.workspace.paletteOpen.get() && !app.commands.keysFor("workspace.palette").includes(normal)) return;
      const command = app.commands.resolve(normal) ?? focusLastCommand(normal);
      if (!command) return;
      e.preventDefault();
      e.stopPropagation();
      command.run();
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  });

  return (
    <div class="app">
      <div class="body">
        <Show when={sidebarVisible()} fallback={<SidebarBookmark open={false} />}>
          <Sidebar />
        </Show>
        {/* The sidebar runs full height; the top bar heads the workspace column only. */}
        <div class="workspace-column">
          <header class="topbar">
            <TopBarContext />
            <UsageWidget />
            <button
              type="button"
              class="topbar-button"
              onClick={() => app.workspace.paletteOpen.set(true)}
              title="Command palette (Ctrl+`)"
              aria-label="Command palette"
            >
              <Icon slot="command" />
            </button>
            <Show when={layers().device.statusbarBoard !== false}>
              <button
                type="button"
                class="topbar-button"
                aria-label="Board"
                title={`Board${boardKeys()}`}
                onClick={() => app.commands.run("board.toggle")}
              >
                <Icon slot="board" />
              </button>
            </Show>
            <button
              type="button"
              class="topbar-button"
              aria-label="Jukebox"
              title="Jukebox"
              aria-haspopup="menu"
              onClick={(event) => openJukeboxMenu(app, event.currentTarget)}
            >
              <Icon slot="music" />
            </button>
            <button
              type="button"
              class="topbar-button"
              aria-label="Settings"
              title="Settings"
              onClick={() => toggleSettings(app)}
            >
              <Icon slot="gear" />
            </button>
          </header>
          <main class={["main", { offline: status().kind !== "connected" }]}>
            <WorkspaceView />
          </main>
        </div>
      </div>
      <StatusBar />
      <CommandPalette />
      <Notices />
      <Bubble />
      <Overlays />
    </div>
  );
}
